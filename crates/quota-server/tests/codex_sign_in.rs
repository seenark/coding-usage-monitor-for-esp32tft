//! Codex sign-in through the Admin API over real HTTP. `codex` is the scripted fake App Server
//! (`fake-codex`) chosen through the same binary setting production uses; its behaviour is the
//! `scenario.json` in CODEX_HOME.
use quota_core::{DataSource, Provider};
use quota_server::{
    cache::Cache,
    codex_sign_in::{CodexSignIn, CodexSignInConfig, Timings as CodexTimings},
    config::MqttConfig,
    http::{self, AppState},
    mock::MockCollector,
    mqtt::Runtime,
    passphrase::PassphraseGuard,
    providers::codex::{CodexCollector, CodexGate},
    scheduler::{Control, Scheduler},
    settings::{DeviceSettings, ProviderMap, ProviderSettings, ServerSettings, Store},
    sign_in::{SignIn, SignInConfig, Timings as ClaudeTimings},
};
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use std::{
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};
use tokio::{net::TcpListener, sync::watch};

const PASSPHRASE: &str = "correct-horse-7f3a91";
const LINK: &str = "https://auth.example.test/codex/device-SECRETLINK-31c4d0";
const CODE: &str = "SECRETCODE-9f3ab7e1";
const OLD_AUTH: &str =
    r#"{"auth_mode":"chatgpt","tokens":{"access_token":"synthetic-old-access"}}"#;

/// The tracing subscriber is global; tests also share the wall-clock based lockouts.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const FAKE_CLAUDE: &str = r#"#!/bin/sh
case "$1 $2" in
"auth status") exit 1;;
"auth login")
  echo "visit: https://claude.ai/oauth/authorize?client_id=x&state=y"
  exec sleep 600;;
esac
exit 2
"#;

static LOGS: LazyLock<Arc<Mutex<Vec<u8>>>> = LazyLock::new(|| {
    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let buffer = Arc::new(Mutex::new(Vec::new()));
    let sink = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .with_ansi(false)
        .with_writer(move || Sink(sink.clone()))
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();
    buffer
});

fn assert_logs_clean() {
    let text = String::from_utf8_lossy(&LOGS.lock().unwrap()).into_owned();
    for secret in [
        LINK,
        CODE,
        PASSPHRASE,
        "synthetic-login-id",
        "synthetic-new-access",
        "synthetic-stderr-secret",
        "synthetic-new-account",
    ] {
        assert!(!text.contains(secret), "log leaked {secret}: {text}");
    }
}

struct Options {
    login: Value,
    scenario: Value,
    session: Duration,
    start_wait: Duration,
    passphrase: Option<&'static str>,
    codex_enabled: bool,
    mock: bool,
    old_auth: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            login: json!({"url": LINK, "code": CODE}),
            scenario: json!({}),
            session: Duration::from_secs(30),
            start_wait: Duration::from_secs(5),
            passphrase: Some(PASSPHRASE),
            codex_enabled: true,
            mock: false,
            old_auth: true,
        }
    }
}
fn completing(after_ms: u64, success: bool) -> Value {
    json!({"url": LINK, "code": CODE, "complete": {"afterMs": after_ms, "success": success}})
}

struct Harness {
    base: String,
    client: Client,
    _root: tempfile::TempDir,
    home: PathBuf,
    _shutdown: watch::Sender<bool>,
    _serial: tokio::sync::MutexGuard<'static, ()>,
}

struct Reply {
    status: StatusCode,
    headers: reqwest::header::HeaderMap,
    text: String,
}
impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or_else(|_| panic!("not JSON: {}", self.text))
    }
}

fn write_private(path: &Path, text: &str, mode: u32) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn simple_response() -> Value {
    json!({"rateLimits": {"primary": {"usedPercent": 40, "windowDurationMins": 300, "resetsAt": 1800000000}}, "rateLimitResetCredits": null})
}

async fn start(options: Options) -> Harness {
    LazyLock::force(&LOGS);
    let serial = SERIAL.lock().await;
    let root = tempfile::tempdir().unwrap();
    let path = root.path();
    let fake = path.join("fake");
    let home = path.join("codex");
    for directory in [&fake, &home] {
        std::fs::create_dir_all(directory).unwrap();
    }
    write_private(&fake.join("claude"), FAKE_CLAUDE, 0o755);
    let mut scenario = json!({"responses": [simple_response()], "login": options.login});
    for (key, value) in options.scenario.as_object().unwrap() {
        scenario[key] = value.clone();
    }
    write_private(&home.join("scenario.json"), &scenario.to_string(), 0o600);
    if options.old_auth {
        write_private(&home.join("auth.json"), OLD_AUTH, 0o600);
    }
    let passphrase_file = path.join("passphrase");
    if let Some(passphrase) = options.passphrase {
        write_private(&passphrase_file, &format!("{passphrase}\n"), 0o600);
    }
    write_private(&path.join("mqtt-password"), "unused\n", 0o600);
    let closed_port = {
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        probe.local_addr().unwrap().port()
    };
    let mqtt = Runtime::new(MqttConfig {
        host: "127.0.0.1".into(),
        port: closed_port,
        username: "quota-server".into(),
        password_file: path.join("mqtt-password"),
        client_id: "quota-codex-sign-in-test".into(),
        tls: false,
        ca_file: None,
    })
    .await
    .unwrap();
    let cache_dir = path.join("cache");
    let cache = Cache::new(&cache_dir).await.unwrap();
    let store = Store::new(&cache_dir);
    let provider = |enabled| ProviderSettings {
        enabled,
        refresh_interval_seconds: 600,
    };
    let defaults = ServerSettings {
        providers: ProviderMap {
            claude: provider(false),
            codex: provider(options.codex_enabled),
        },
        stale_after_seconds: 900,
        max_backoff_seconds: 1800,
        request_timeout_seconds: 12,
    };
    let (settings_tx, settings_rx) = watch::channel(store.load_settings(defaults).await);
    let (shutdown, receiver) = watch::channel(false);
    let (claude, codex) = (Control::new(), Control::new());
    let scheduler = |provider, control: &Arc<Control>| Scheduler {
        provider,
        source: DataSource::Provider,
        settings: settings_rx.clone(),
        publisher: mqtt.publisher.clone(),
        cache: cache.clone(),
        control: control.clone(),
        shutdown: receiver.clone(),
    };
    tokio::spawn(
        scheduler(Provider::Claude, &claude).run(|_| Ok(MockCollector::new(Provider::Claude))),
    );
    let binary = PathBuf::from(env!("CARGO_BIN_EXE_fake-codex"));
    let gate = CodexGate::new();
    {
        let (binary, home, gate) = (binary.clone(), home.clone(), gate.clone());
        tokio::spawn(scheduler(Provider::Codex, &codex).run(move |timeout| {
            Ok(CodexCollector::new(binary.clone(), home.clone(), timeout).with_gate(gate.clone()))
        }));
    }
    let guard = PassphraseGuard::new(
        passphrase_file,
        Duration::from_secs(1),
        Duration::from_secs(3600),
    );
    let (sign_in, codex_sign_in) = if options.mock {
        (None, None)
    } else {
        (
            Some(SignIn::new(
                SignInConfig {
                    binary: fake.join("claude"),
                    config_dir: path.join("claude"),
                    timings: ClaudeTimings {
                        link_wait: Duration::from_secs(3),
                        ..ClaudeTimings::default()
                    },
                },
                claude.clone(),
                guard.clone(),
            )),
            Some(CodexSignIn::new(
                CodexSignInConfig {
                    binary,
                    home: home.clone(),
                    timings: CodexTimings {
                        session: options.session,
                        start_wait: options.start_wait,
                        writer_wait: Duration::from_secs(2),
                    },
                },
                guard,
                gate,
                codex.clone(),
                settings_rx.clone(),
            )),
        )
    };
    std::fs::create_dir_all(path.join("claude")).unwrap();
    let state = Arc::new(AppState {
        mock: options.mock,
        store,
        settings: settings_tx,
        device: Mutex::new(DeviceSettings::default()),
        write_lock: tokio::sync::Mutex::new(()),
        claude,
        codex,
        publisher: mqtt.publisher.clone(),
        device_setup: None,
        sign_in,
        codex_sign_in,
        web_dist_dir: path.join("web"),
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(http::serve(listener, state, receiver));
    std::mem::forget(mqtt);
    Harness {
        base,
        client: Client::new(),
        _root: root,
        home,
        _shutdown: shutdown,
        _serial: serial,
    }
}

fn process_alive(pid: u64) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

async fn gone(pid: u64) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while process_alive(pid) {
        assert!(Instant::now() < deadline, "process {pid} still running");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn until<T>(what: &str, seconds: u64, mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        if let Some(value) = probe() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

impl Harness {
    async fn send(&self, method: Method, path: &str, body: Option<Value>) -> Reply {
        let mut request = self.client.request(method, format!("{}{path}", self.base));
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        Reply {
            status: response.status(),
            headers: response.headers().clone(),
            text: response.text().await.unwrap(),
        }
    }
    /// Status endpoint reply; it must never carry a secret.
    async fn get(&self) -> Value {
        let reply = self.send(Method::GET, "/api/codex-sign-in", None).await;
        assert_eq!(reply.status, StatusCode::OK);
        for secret in [
            LINK,
            CODE,
            PASSPHRASE,
            "synthetic-login-id",
            "synthetic-new",
        ] {
            assert!(!reply.text.contains(secret), "status leaked {secret}");
        }
        let value = reply.json();
        let keys: Vec<&String> = value.as_object().unwrap().keys().collect();
        assert_eq!(keys.len(), 3, "unexpected status fields: {value}");
        value
    }
    async fn post(&self, action: &str, body: Value) -> Reply {
        self.send(
            Method::POST,
            &format!("/api/codex-sign-in/{action}"),
            Some(body),
        )
        .await
    }
    async fn start(&self) -> Reply {
        self.post("start", json!({"passphrase": PASSPHRASE})).await
    }
    async fn cancel(&self) -> Reply {
        self.post("cancel", json!({"passphrase": PASSPHRASE})).await
    }
    async fn state_is(&self, expected: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            let status = self.get().await;
            if status["state"] == expected {
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "state never became {expected}: {status}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    async fn codex_snapshot(&self) -> Value {
        let reply = self.send(Method::GET, "/api/status", None).await.json();
        reply["providers"]["codex"]["snapshot"].clone()
    }
    /// Collector recovery after a start that failed before any login began: the next poll, here
    /// requested by hand, runs on a fresh App Server.
    async fn poll_again(&self, polls: usize) {
        let launches = self.launch_pids().len();
        let reply = self.send(Method::POST, "/api/refresh/codex", None).await;
        assert_eq!(reply.status, StatusCode::ACCEPTED);
        until("poll after session", 12, || {
            (self.polls() > polls).then_some(())
        })
        .await;
        assert!(self.launch_pids().len() > launches, "no fresh App Server");
        assert_eq!(self.snapshot_ok().await["error_code"], Value::Null);
    }
    /// Collector recovery after a session that ended after its login began: the ending itself
    /// triggers a poll on a fresh App Server, without a manual refresh.
    async fn polled_by_the_ending(&self, polls: usize) {
        until("poll after session", 12, || {
            (self.polls() > polls).then_some(())
        })
        .await;
        assert!(self.launch_pids().len() >= 3, "no fresh App Server");
        assert_eq!(self.snapshot_ok().await["error_code"], Value::Null);
    }
    async fn snapshot_ok(&self) -> Value {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            let snapshot = self.codex_snapshot().await;
            if snapshot["state"] == "ok" {
                return snapshot;
            }
            assert!(Instant::now() < deadline, "no ok snapshot: {snapshot}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    fn audit(&self) -> Vec<Value> {
        std::fs::read_to_string(self.home.join("audit.jsonl"))
            .unwrap_or_default()
            .lines()
            // A fake App Server may be mid-write on the last line.
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }
    fn launch_pids(&self) -> Vec<u64> {
        self.audit()
            .iter()
            .filter(|record| record["event"] == "launch")
            .map(|record| record["pid"].as_u64().unwrap())
            .collect()
    }
    fn polls(&self) -> usize {
        self.audit()
            .iter()
            .filter(|record| record["method"] == "account/rateLimits/read")
            .count()
    }
    fn sent(&self, method: &str) -> usize {
        self.audit()
            .iter()
            .filter(|record| record["method"] == method)
            .count()
    }
    fn login_pid(&self) -> u64 {
        std::fs::read_to_string(self.home.join("login.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }
    fn auth(&self) -> Option<String> {
        std::fs::read_to_string(self.home.join("auth.json")).ok()
    }
    /// Waits for the collector's first poll, so later launches are attributable.
    async fn first_poll(&self) {
        until("first poll", 12, || (self.polls() >= 1).then_some(())).await;
        self.snapshot_ok().await;
    }
}

#[tokio::test]
async fn refuses_everything_without_a_passphrase_file() {
    let h = start(Options {
        passphrase: None,
        ..Options::default()
    })
    .await;
    assert_eq!(
        h.get().await,
        json!({"available": false, "state": "idle", "failure": null})
    );
    for (action, body) in [
        ("start", json!({"passphrase": PASSPHRASE})),
        ("cancel", json!({"passphrase": PASSPHRASE})),
    ] {
        let reply = h.post(action, body).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{action}");
        assert_eq!(reply.json(), json!({"error": "unavailable"}));
    }
    assert!(!h.home.join("login.pid").exists());
    assert_logs_clean();
}

#[tokio::test]
async fn mock_mode_offers_no_codex_sign_in() {
    let h = start(Options {
        mock: true,
        ..Options::default()
    })
    .await;
    assert_eq!(
        h.get().await,
        json!({"available": false, "state": "idle", "failure": null})
    );
    let reply = h.start().await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(h.cancel().await.status, StatusCode::NOT_FOUND);
    assert!(!h.home.join("login.pid").exists());
}

#[tokio::test]
async fn wrong_passphrase_is_refused_and_right_one_returns_link_and_code_once() {
    let h = start(Options::default()).await;
    assert_eq!(
        h.get().await,
        json!({"available": true, "state": "idle", "failure": null})
    );
    let wrong = h.post("start", json!({"passphrase": "nope"})).await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert_eq!(wrong.json(), json!({"error": "bad_passphrase"}));
    assert!(
        !h.home.join("login.pid").exists(),
        "App Server ran for a wrong passphrase"
    );
    for body in [json!({}), json!({"passphrase": 7})] {
        let reply = h.post("start", body).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
        assert_eq!(reply.json(), json!({"error": "invalid"}));
    }

    let started = h.start().await;
    assert_eq!(started.status, StatusCode::OK, "{}", started.text);
    assert_eq!(started.json(), json!({"url": LINK, "code": CODE}));
    assert_eq!(
        h.get().await,
        json!({"available": true, "state": "awaiting_approval", "failure": null})
    );
    // The sign-in App Server asked for the device-code variant only.
    let request = h
        .audit()
        .into_iter()
        .find(|record| record["method"] == "account/login/start")
        .unwrap();
    assert_eq!(request["params"], json!({"type": "chatgptDeviceCode"}));
    assert_eq!(h.cancel().await.status, StatusCode::OK);
    assert_logs_clean();
}

#[tokio::test]
async fn approval_succeeds_and_a_fresh_collector_app_server_polls_at_once() {
    let h = start(Options {
        login: completing(400, true),
        ..Options::default()
    })
    .await;
    h.first_poll().await;
    let before = h.codex_snapshot().await;
    let collector_pid = h.launch_pids()[0];
    let polls = h.polls();

    let started = h.start().await;
    assert_eq!(started.status, StatusCode::OK, "{}", started.text);
    // The collector's App Server is gone before the sign-in one answers.
    gone(collector_pid).await;
    let sign_in_pid = h.login_pid();
    assert_ne!(sign_in_pid, collector_pid);
    let args = h.audit()[h
        .audit()
        .iter()
        .position(|r| r["pid"] == sign_in_pid)
        .unwrap()]["args"]
        .clone();
    assert!(args.to_string().contains("cli_auth_credentials_store"));

    let done = h.state_is("succeeded").await;
    assert_eq!(done["failure"], Value::Null);
    assert!(h.auth().unwrap().contains("synthetic-new-access"));
    gone(sign_in_pid).await;
    // Immediate poll by a new App Server, not the 600 s interval.
    until("poll after sign-in", 4, || {
        (h.polls() > polls).then_some(())
    })
    .await;
    let pids = h.launch_pids();
    assert_eq!(
        pids.len(),
        3,
        "collector, sign-in, collector again: {pids:?}"
    );
    assert!(pids[2] != collector_pid && pids[2] != sign_in_pid);
    let after = h.snapshot_ok().await;
    assert!(after["published_at"].as_i64() >= before["published_at"].as_i64());
    assert_logs_clean();
}

#[tokio::test]
async fn collector_defers_during_a_session_without_publishing_an_error_and_recovers() {
    let h = start(Options::default()).await;
    h.first_poll().await;
    let polls = h.polls();
    assert_eq!(h.start().await.status, StatusCode::OK);
    let launches = h.launch_pids().len();

    // A manual refresh mid-session is deferred: no App Server, no published failure.
    let reply = h.send(Method::POST, "/api/refresh/codex", None).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED);
    for _ in 0..8 {
        let snapshot = h.codex_snapshot().await;
        assert_eq!(snapshot["state"], "ok", "{snapshot}");
        assert_eq!(snapshot["error_code"], Value::Null);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(h.launch_pids().len(), launches);
    assert_eq!(h.polls(), polls);

    assert_eq!(h.cancel().await.status, StatusCode::OK);
    // The deferred poll is retried shortly after the session ends, by a fresh App Server.
    until("poll after session", 12, || {
        (h.polls() > polls).then_some(())
    })
    .await;
    let snapshot = h.snapshot_ok().await;
    assert_eq!(snapshot["error_code"], Value::Null);
    assert_eq!(h.launch_pids().len(), launches + 1);
    assert_logs_clean();
}

#[tokio::test]
async fn not_enabled_is_reported_and_the_earlier_login_is_untouched() {
    let h = start(Options {
        scenario: json!({
            "errorAt": "account/login/start",
            "error": {"code": -32600, "message": "synthetic-error-secret"}
        }),
        ..Options::default()
    })
    .await;
    h.first_poll().await;
    let polls = h.polls();
    let reply = h.start().await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.json(), json!({"error": "not_enabled"}));
    assert!(!reply.text.contains("synthetic-error-secret"));
    assert_eq!(
        h.get().await,
        json!({"available": true, "state": "failed", "failure": "not_enabled"})
    );
    assert_eq!(h.auth().as_deref(), Some(OLD_AUTH));
    let sign_in_pid = h.launch_pids()[1];
    gone(sign_in_pid).await;
    h.poll_again(polls).await;
    assert_logs_clean();
}

#[tokio::test]
async fn other_start_errors_and_silence_are_plain_failures() {
    let h = start(Options {
        scenario: json!({
            "errorAt": "account/login/start",
            "error": {"code": -32603, "message": "synthetic-error-secret"}
        }),
        ..Options::default()
    })
    .await;
    let reply = h.start().await;
    assert_eq!(reply.status, StatusCode::BAD_GATEWAY);
    assert_eq!(reply.json(), json!({"error": "failed"}));
    assert_eq!(
        h.get().await,
        json!({"available": true, "state": "failed", "failure": "failed"})
    );
    assert_eq!(h.auth().as_deref(), Some(OLD_AUTH));
    drop(h);

    let h = start(Options {
        login: json!({"url": LINK, "code": CODE, "startDelayMs": 5000}),
        start_wait: Duration::from_millis(800),
        ..Options::default()
    })
    .await;
    let reply = h.start().await;
    assert_eq!(reply.status, StatusCode::BAD_GATEWAY);
    assert_eq!(reply.json(), json!({"error": "failed"}));
    let pid = *h.launch_pids().last().unwrap();
    gone(pid).await;
    assert_eq!(h.auth().as_deref(), Some(OLD_AUTH));
    assert_logs_clean();
}

#[tokio::test]
async fn expiry_fails_the_session_cancels_the_login_and_stops_the_app_server() {
    let h = start(Options {
        login: json!({"url": LINK, "code": CODE}),
        session: Duration::from_secs(1),
        ..Options::default()
    })
    .await;
    assert_eq!(h.start().await.status, StatusCode::OK);
    let pid = h.login_pid();
    let status = h.state_is("failed").await;
    assert_eq!(status["failure"], "expired");
    gone(pid).await;
    assert_eq!(h.sent("account/login/cancel"), 1);
    assert_eq!(h.auth().as_deref(), Some(OLD_AUTH));
    // A new attempt is possible afterwards.
    assert_eq!(h.start().await.status, StatusCode::OK);
    assert_eq!(h.cancel().await.status, StatusCode::OK);
    assert_logs_clean();
}

#[tokio::test]
async fn cancel_stops_the_app_server_and_returns_to_idle() {
    let h = start(Options::default()).await;
    let nothing = h.cancel().await;
    assert_eq!(nothing.status, StatusCode::CONFLICT);
    assert_eq!(nothing.json(), json!({"error": "no_session"}));
    assert_eq!(h.start().await.status, StatusCode::OK);
    let pid = h.login_pid();
    let reply = h.cancel().await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json(), json!({"state": "idle"}));
    gone(pid).await;
    assert_eq!(
        h.get().await,
        json!({"available": true, "state": "idle", "failure": null})
    );
    assert_eq!(h.sent("account/login/cancel"), 1);
    assert_eq!(h.auth().as_deref(), Some(OLD_AUTH));
    assert_eq!(h.cancel().await.status, StatusCode::CONFLICT);
    assert_logs_clean();
}

#[tokio::test]
async fn cancel_during_the_account_check_keeps_the_approval() {
    let h = start(Options {
        login: json!({"url": LINK, "code": CODE, "accountReadDelayMs": 1000,
            "complete": {"afterMs": 100, "success": true}}),
        ..Options::default()
    })
    .await;
    // The collector's own startup read is not the sign-in's account check.
    h.first_poll().await;
    let reads = h.sent("account/read");
    assert_eq!(h.start().await.status, StatusCode::OK);
    until("account check began", 12, || {
        (h.sent("account/read") > reads).then_some(())
    })
    .await;
    assert_eq!(h.cancel().await.status, StatusCode::OK);
    assert_eq!(
        h.get().await,
        json!({"available": true, "state": "succeeded", "failure": null})
    );
    assert_eq!(h.sent("account/login/cancel"), 0);
    assert_logs_clean();
}

#[tokio::test]
async fn cancel_racing_an_approval_reports_the_approval() {
    let h = start(Options {
        login: json!({"url": LINK, "code": CODE, "completeOnCancel": true}),
        ..Options::default()
    })
    .await;
    assert_eq!(h.start().await.status, StatusCode::OK);
    let pid = h.login_pid();
    let reply = h.cancel().await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json(), json!({"state": "succeeded"}));
    assert_eq!(
        h.get().await,
        json!({"available": true, "state": "succeeded", "failure": null})
    );
    assert!(h.auth().unwrap().contains("synthetic-new-access"));
    assert_eq!(h.sent("account/login/cancel"), 1);
    gone(pid).await;
    assert_logs_clean();
}

#[tokio::test]
async fn expiry_racing_an_approval_ends_succeeded() {
    let h = start(Options {
        login: json!({"url": LINK, "code": CODE, "completeOnCancel": true}),
        session: Duration::from_secs(1),
        ..Options::default()
    })
    .await;
    assert_eq!(h.start().await.status, StatusCode::OK);
    let status = h.state_is("succeeded").await;
    assert_eq!(status["failure"], Value::Null);
    assert!(h.auth().unwrap().contains("synthetic-new-access"));
    assert_logs_clean();
}

#[tokio::test]
async fn a_second_start_is_busy_and_does_not_disturb_the_first() {
    let h = start(Options::default()).await;
    assert_eq!(h.start().await.status, StatusCode::OK);
    let launches = h.launch_pids().len();
    let second = h.start().await;
    assert_eq!(second.status, StatusCode::CONFLICT);
    assert_eq!(second.json(), json!({"error": "busy"}));
    assert_eq!(h.launch_pids().len(), launches);
    assert_eq!(h.get().await["state"], "awaiting_approval");
    assert_eq!(h.cancel().await.status, StatusCode::OK);
}

#[tokio::test]
async fn codex_and_claude_sessions_run_at_the_same_time() {
    let h = start(Options::default()).await;
    let claude = h
        .send(
            Method::POST,
            "/api/claude-sign-in/start",
            Some(json!({"passphrase": PASSPHRASE})),
        )
        .await;
    assert_eq!(claude.status, StatusCode::OK, "{}", claude.text);
    let codex = h.start().await;
    assert_eq!(codex.status, StatusCode::OK, "{}", codex.text);
    let claude_status = h
        .send(Method::GET, "/api/claude-sign-in", None)
        .await
        .json();
    assert_eq!(claude_status["state"], "awaiting_code");
    assert_eq!(h.get().await["state"], "awaiting_approval");
    assert_eq!(h.cancel().await.status, StatusCode::OK);
    let cancel = h
        .send(
            Method::POST,
            "/api/claude-sign-in/cancel",
            Some(json!({"passphrase": PASSPHRASE})),
        )
        .await;
    assert_eq!(cancel.status, StatusCode::OK);
}

#[tokio::test]
async fn a_failed_login_or_a_non_chatgpt_account_is_a_failure_and_keeps_the_earlier_login() {
    for login in [
        completing(200, false),
        json!({"url": LINK, "code": CODE, "complete": {"afterMs": 200, "success": true},
               "accountAfter": {"type": "apiKey"}}),
    ] {
        let h = start(Options {
            login,
            ..Options::default()
        })
        .await;
        h.first_poll().await;
        let polls = h.polls();
        assert_eq!(h.start().await.status, StatusCode::OK);
        let pid = h.login_pid();
        let status = h.state_is("failed").await;
        assert_eq!(status["failure"], "failed");
        gone(pid).await;
        assert_eq!(h.auth().as_deref(), Some(OLD_AUTH));
        h.polled_by_the_ending(polls).await;
        assert_logs_clean();
    }
}

#[tokio::test]
async fn sign_in_during_error_backoff_polls_at_once() {
    // The collector's first App Server dies mid-poll: Codex backs off for twenty minutes.
    let h = start(Options {
        login: completing(200, true),
        scenario: json!({"failOnce": true, "mode": "exit"}),
        ..Options::default()
    })
    .await;
    until("failed poll", 12, || (h.polls() >= 1).then_some(())).await;
    let refused = h.send(Method::POST, "/api/refresh/codex", None).await;
    assert_eq!(
        refused.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        refused.text
    );
    let polls = h.polls();
    assert_eq!(h.start().await.status, StatusCode::OK);
    h.state_is("succeeded").await;
    until("poll after sign-in", 6, || {
        (h.polls() > polls).then_some(())
    })
    .await;
    assert_eq!(h.snapshot_ok().await["error_code"], Value::Null);
    assert_logs_clean();
}

#[tokio::test]
async fn failure_after_approval_replaces_credentials_and_still_polls_at_once() {
    // The App Server wrote the new login, then the account is not a ChatGPT one.
    let h = start(Options {
        login: json!({"url": LINK, "code": CODE, "complete": {"afterMs": 200, "success": true},
                      "accountAfter": {"type": "apiKey"}, "writeAuth": true}),
        ..Options::default()
    })
    .await;
    h.first_poll().await;
    let polls = h.polls();
    assert_eq!(h.start().await.status, StatusCode::OK);
    assert_eq!(h.state_is("failed").await["failure"], "failed");
    assert!(h.auth().unwrap().contains("synthetic-new-access"));
    until("poll after failure", 6, || {
        (h.polls() > polls).then_some(())
    })
    .await;
    assert_eq!(h.snapshot_ok().await["error_code"], Value::Null);
    assert_logs_clean();
}

#[tokio::test]
async fn an_unreadable_account_after_approval_is_a_failure() {
    // Approval, then the account check cannot be answered: never reported as success.
    let h = start(Options {
        login: completing(100, true),
        scenario: json!({"errorAt": "account/read", "error": {"code": -32603, "message": "x"}}),
        ..Options::default()
    })
    .await;
    assert_eq!(h.start().await.status, StatusCode::OK);
    let status = h.state_is("failed").await;
    assert_eq!(status["failure"], "failed");
}

#[tokio::test]
async fn wrong_passphrases_on_either_provider_share_one_lockout() {
    let h = start(Options::default()).await;
    for index in 0..5 {
        let reply = if index % 2 == 0 {
            h.post("start", json!({"passphrase": "nope"})).await
        } else {
            h.send(
                Method::POST,
                "/api/claude-sign-in/start",
                Some(json!({"passphrase": "nope"})),
            )
            .await
        };
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "attempt {index}");
    }
    // Even the right passphrase is refused on both providers while locked.
    for reply in [
        h.start().await,
        h.send(
            Method::POST,
            "/api/claude-sign-in/cancel",
            Some(json!({"passphrase": PASSPHRASE})),
        )
        .await,
    ] {
        assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(reply.json()["error"], "rate_limited");
        assert!(reply.json()["retry_after_seconds"].as_u64().unwrap() >= 1);
        assert!(reply.headers.contains_key("retry-after"));
    }
    assert!(!h.home.join("login.pid").exists());
    tokio::time::sleep(Duration::from_millis(1100)).await;
    // Lockout over: the right passphrase passes (nothing to cancel).
    assert_eq!(h.cancel().await.status, StatusCode::CONFLICT);
    assert_logs_clean();
}

#[tokio::test]
async fn sign_in_works_with_the_collector_disabled_and_triggers_no_poll() {
    let h = start(Options {
        login: completing(200, true),
        codex_enabled: false,
        ..Options::default()
    })
    .await;
    assert_eq!(h.start().await.status, StatusCode::OK);
    let pid = h.login_pid();
    h.state_is("succeeded").await;
    assert!(h.auth().unwrap().contains("synthetic-new-access"));
    gone(pid).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(h.polls(), 0);
    assert_eq!(
        h.launch_pids(),
        vec![pid],
        "only the sign-in App Server ever ran"
    );
    assert_logs_clean();
}
