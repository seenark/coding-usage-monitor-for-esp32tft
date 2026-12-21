//! Claude sign-in through the Admin API over real HTTP. `claude` is a scripted shell program
//! chosen through the same configuration field production uses; its behaviour is a `mode` file.
use quota_core::{DataSource, Provider};
use quota_server::{
    cache::Cache,
    config::MqttConfig,
    http::{self, AppState},
    mock::MockCollector,
    mqtt::Runtime,
    passphrase::PassphraseGuard,
    providers::claude::ClaudeCollector,
    scheduler::{Control, Scheduler},
    settings::{DeviceSettings, ProviderMap, ProviderSettings, ServerSettings, Store},
    sign_in::{SignIn, SignInConfig, Timings},
};
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use std::{
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{io::AsyncReadExt, io::AsyncWriteExt, net::TcpListener, sync::watch};

const PASSPHRASE: &str = "correct-horse-7f3a91";
const LINK_SECRET: &str = "SECRETLINK-31c4d0";
const CODE: &str = "CODE-9f3ab7e1c2";
const USAGE: &str = include_str!("../../../fixtures/claude-usage.json");

/// The CLI, the shared writer lock and the sign-in flag are process-wide.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const FAKE_CLAUDE: &str = r#"#!/bin/sh
dir=$(dirname "$0")
mode=$(cat "$dir/mode")
case "$1 $2" in
"auth status")
  echo status >> "$dir/status-calls"
  [ -f "$dir/status.json" ] || exit 1
  cat "$dir/status.json"
  exit 0;;
"auth login")
  echo $$ > "$dir/login.pid"
  echo "BROWSER=$BROWSER CONFIG=$CLAUDE_CONFIG_DIR TELEMETRY=$DISABLE_TELEMETRY KEY=${ANTHROPIC_API_KEY-unset} ARGS=$*" > "$dir/login.env"
  [ "$mode" = nolink ] && exec sleep 600
  [ "$mode" = delay ] && sleep 1
  echo "Opening browser to sign in..."
  echo "If the browser did not open, visit: https://claude.ai/oauth/authorize?client_id=x&state=LINK_SECRET"
  printf 'Paste code here if prompted > '
  IFS= read -r code
  printf '%s' "$code" > "$dir/received-code"
  [ "$mode" = reject ] && { echo "Invalid code" >&2; exit 1; }
  [ "$mode" = hang ] && exec sleep 600
  scopes='"user:profile","user:inference"'
  [ "$mode" = noscope ] && scopes='"user:inference"'
  umask 077
  printf '{"claudeAiOauth":{"accessToken":"sk-new-access","refreshToken":"sk-new-refresh","expiresAt":4102444800000,"scopes":[%s]}}' "$scopes" > "$CLAUDE_CONFIG_DIR/.credentials.json"
  [ "$mode" = writefail ] && exit 1
  echo "Login successful"
  exit 0;;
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

fn logs() -> &'static Arc<Mutex<Vec<u8>>> {
    &LOGS
}

fn assert_logs_clean() {
    let text = String::from_utf8_lossy(&logs().lock().unwrap()).into_owned();
    for secret in [
        LINK_SECRET,
        CODE,
        PASSPHRASE,
        "sk-new-access",
        "Login successful",
    ] {
        assert!(!text.contains(secret), "log leaked {secret}: {text}");
    }
}

struct Options {
    mode: &'static str,
    timings: Timings,
    passphrase: Option<&'static str>,
    claude_enabled: bool,
    old_credentials: bool,
    /// The usage endpoint answers its first request with a server error, putting Claude in backoff.
    fail_first_hit: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            mode: "success",
            timings: Timings {
                link_wait: Duration::from_secs(3),
                code_wait: Duration::from_secs(5),
                status_wait: Duration::from_secs(5),
                ..Timings::default()
            },
            passphrase: Some(PASSPHRASE),
            claude_enabled: false,
            old_credentials: true,
            fail_first_hit: false,
        }
    }
}

struct Harness {
    base: String,
    client: Client,
    _root: tempfile::TempDir,
    fake: PathBuf,
    config_dir: PathBuf,
    usage_hits: Arc<AtomicU32>,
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

const OLD_CREDENTIALS: &str = r#"{"claudeAiOauth":{"accessToken":"sk-old-access","refreshToken":"sk-old-refresh","expiresAt":4102444800000,"scopes":["user:profile"]}}"#;

/// Answers every request with the usage fixture.
async fn upstream(hits: Arc<AtomicU32>, fail_first_hit: bool) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let hits = hits.clone();
            tokio::spawn(async move {
                let mut seen = Vec::new();
                let mut buffer = [0u8; 2048];
                while !seen.windows(4).any(|window| window == b"\r\n\r\n") {
                    match stream.read(&mut buffer).await {
                        Ok(0) | Err(_) => return,
                        Ok(read) => seen.extend_from_slice(&buffer[..read]),
                    }
                }
                let first = hits.fetch_add(1, Ordering::SeqCst) == 0;
                let response = if first && fail_first_hit {
                    "HTTP/1.1 500 Internal Server Error\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_owned()
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{USAGE}",
                        USAGE.len()
                    )
                };
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });
    base
}

async fn start(options: Options) -> Harness {
    logs();
    let serial = SERIAL.lock().await;
    let root = tempfile::tempdir().unwrap();
    let path = root.path();
    let fake = path.join("fake");
    let config_dir = path.join("claude");
    for directory in [&fake, &config_dir] {
        std::fs::create_dir_all(directory).unwrap();
    }
    std::fs::set_permissions(&config_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    write_private(
        &fake.join("claude"),
        &FAKE_CLAUDE.replace("LINK_SECRET", LINK_SECRET),
        0o755,
    );
    write_private(&fake.join("mode"), options.mode, 0o600);
    write_private(
        &fake.join("status.json"),
        &json!({"authMethod": "claude.ai", "configDirectory": config_dir}).to_string(),
        0o600,
    );
    if options.old_credentials {
        write_private(
            &config_dir.join(".credentials.json"),
            OLD_CREDENTIALS,
            0o600,
        );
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
        client_id: "quota-sign-in-test".into(),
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
            claude: provider(options.claude_enabled),
            codex: provider(false),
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
        scheduler(Provider::Codex, &codex).run(|_| Ok(MockCollector::new(Provider::Codex))),
    );
    let usage_hits = Arc::new(AtomicU32::new(0));
    let upstream = upstream(usage_hits.clone(), options.fail_first_hit).await;
    let directory = config_dir.clone();
    tokio::spawn(scheduler(Provider::Claude, &claude).run(move |timeout| {
        ClaudeCollector::new(directory.clone(), timeout).map(|collector| {
            collector.with_endpoints(format!("{upstream}/usage"), format!("{upstream}/token"))
        })
    }));
    let guard = PassphraseGuard::new(
        passphrase_file,
        Duration::from_secs(1),
        Duration::from_secs(3600),
    );
    let sign_in = SignIn::new(
        SignInConfig {
            binary: fake.join("claude"),
            config_dir: config_dir.clone(),
            timings: options.timings,
        },
        claude.clone(),
        guard,
    );
    let state = Arc::new(AppState {
        mock: false,
        store,
        settings: settings_tx,
        device: Mutex::new(DeviceSettings::default()),
        write_lock: tokio::sync::Mutex::new(()),
        claude,
        codex,
        publisher: mqtt.publisher.clone(),
        device_setup: None,
        sign_in: Some(sign_in),
        codex_sign_in: None,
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
        fake,
        config_dir,
        usage_hits,
        _shutdown: shutdown,
        _serial: serial,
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
    async fn get(&self) -> Value {
        let reply = self.send(Method::GET, "/api/claude-sign-in", None).await;
        assert_eq!(reply.status, StatusCode::OK);
        reply.json()
    }
    async fn post(&self, action: &str, body: Value) -> Reply {
        self.send(
            Method::POST,
            &format!("/api/claude-sign-in/{action}"),
            Some(body),
        )
        .await
    }
    async fn start(&self) -> Reply {
        self.post("start", json!({"passphrase": PASSPHRASE})).await
    }
    async fn submit(&self) -> Reply {
        self.post("code", json!({"passphrase": PASSPHRASE, "code": CODE}))
            .await
    }
    async fn cancel(&self) -> Reply {
        self.post("cancel", json!({"passphrase": PASSPHRASE})).await
    }
    fn set_mode(&self, mode: &str) {
        std::fs::write(self.fake.join("mode"), mode).unwrap();
    }
    fn set_status(&self, status: Value) {
        let mut status = status;
        status["authMethod"] = status
            .get("authMethod")
            .cloned()
            .unwrap_or(json!("claude.ai"));
        status["configDirectory"] = status
            .get("configDirectory")
            .cloned()
            .unwrap_or(json!(self.config_dir));
        std::fs::write(self.fake.join("status.json"), status.to_string()).unwrap();
    }
    fn login_pid(&self) -> String {
        std::fs::read_to_string(self.fake.join("login.pid"))
            .unwrap()
            .trim()
            .to_owned()
    }
    fn credentials(&self) -> Option<String> {
        std::fs::read_to_string(self.config_dir.join(".credentials.json")).ok()
    }
    fn status_calls(&self) -> usize {
        std::fs::read_to_string(self.fake.join("status-calls"))
            .map(|text| text.lines().count())
            .unwrap_or(0)
    }
    async fn claude_snapshot_until(&self, predicate: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            let reply = self.send(Method::GET, "/api/status", None).await.json();
            let snapshot = reply["providers"]["claude"]["snapshot"].clone();
            if predicate(&snapshot) {
                return snapshot;
            }
            assert!(
                Instant::now() < deadline,
                "snapshot never matched: {snapshot}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    /// Full sign-in through the API; returns the code-step reply.
    async fn sign_in(&self) -> Reply {
        let start = self.start().await;
        assert_eq!(start.status, StatusCode::OK, "{}", start.text);
        self.submit().await
    }
}

fn process_alive(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

async fn gone(pid: &str) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while process_alive(pid) {
        assert!(Instant::now() < deadline, "process {pid} still running");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn refuses_everything_without_a_passphrase_file() {
    let h = start(Options {
        passphrase: None,
        ..Options::default()
    })
    .await;
    let status = h.get().await;
    assert_eq!(status["available"], false);
    assert_eq!(status["state"], "idle");
    for (action, body) in [
        ("start", json!({"passphrase": "x"})),
        ("code", json!({"passphrase": "x", "code": "y"})),
        ("cancel", json!({"passphrase": "x"})),
    ] {
        let reply = h.post(action, body).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{action}");
        assert_eq!(reply.json(), json!({"error": "unavailable"}));
    }
    // A file holding only a newline is no passphrase either.
    std::fs::write(h._root.path().join("passphrase"), "\n").unwrap();
    assert_eq!(h.get().await["available"], false);
    assert_eq!(h.start().await.status, StatusCode::NOT_FOUND);
    assert!(!h.fake.join("login.pid").exists());
}

#[tokio::test]
async fn passphrase_is_checked_and_bodies_are_validated() {
    let h = start(Options::default()).await;
    assert_eq!(h.get().await["available"], true);
    let wrong = h.post("start", json!({"passphrase": "nope"})).await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert_eq!(wrong.json(), json!({"error": "bad_passphrase"}));
    assert!(
        !h.fake.join("login.pid").exists(),
        "CLI ran for a wrong passphrase"
    );
    let prefix = h
        .post("start", json!({"passphrase": &PASSPHRASE[..5]}))
        .await;
    assert_eq!(prefix.status, StatusCode::UNAUTHORIZED);
    let missing = h.post("start", json!({})).await;
    assert_eq!(
        (missing.status, missing.json()["error"].clone()),
        (StatusCode::BAD_REQUEST, json!("invalid"))
    );
    let garbage = h
        .client
        .post(format!("{}/api/claude-sign-in/start", h.base))
        .header("content-type", "application/json")
        .body("{nope")
        .send()
        .await
        .unwrap();
    assert_eq!(garbage.status(), StatusCode::BAD_REQUEST);
    let start = h.start().await;
    assert_eq!(start.status, StatusCode::OK);
    // Code validation happens after authentication and does not consume the session.
    let bad_code = h
        .post("code", json!({"passphrase": PASSPHRASE, "code": "a\nb"}))
        .await;
    assert_eq!(bad_code.json(), json!({"error": "invalid"}));
    let long_code = h
        .post(
            "code",
            json!({"passphrase": PASSPHRASE, "code": "x".repeat(513)}),
        )
        .await;
    assert_eq!(long_code.json(), json!({"error": "invalid"}));
    let empty = h
        .post("code", json!({"passphrase": PASSPHRASE, "code": "  "}))
        .await;
    assert_eq!(empty.json(), json!({"error": "invalid"}));
    assert_eq!(h.get().await["state"], "awaiting_code");
    let unauthorized = h
        .post("code", json!({"passphrase": "nope", "code": CODE}))
        .await;
    assert_eq!(unauthorized.status, StatusCode::UNAUTHORIZED);
    assert_eq!(h.cancel().await.status, StatusCode::OK);
    assert_logs_clean();
}

#[tokio::test]
async fn repeated_wrong_passphrases_lock_everything_and_the_lockout_doubles() {
    let h = start(Options::default()).await;
    // A right passphrase resets the count.
    for _ in 0..2 {
        for _ in 0..4 {
            let reply = h.post("cancel", json!({"passphrase": "nope"})).await;
            assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
        }
        let reply = h.cancel().await;
        assert_eq!(reply.json(), json!({"error": "no_session"}));
    }
    for _ in 0..5 {
        let reply = h.post("cancel", json!({"passphrase": "nope"})).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    }
    let locked = h.cancel().await;
    assert_eq!(locked.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(locked.json()["error"], "rate_limited");
    assert_eq!(locked.json()["retry_after_seconds"], 1);
    assert_eq!(locked.headers["retry-after"], "1");
    // The status endpoint carries no secret and stays readable.
    assert_eq!(h.get().await["available"], true);
    tokio::time::sleep(Duration::from_millis(1100)).await;
    // No right passphrase since the last lockout, so the next one is twice as long.
    for _ in 0..5 {
        h.post("cancel", json!({"passphrase": "nope"})).await;
    }
    let reply = h.cancel().await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(reply.json()["retry_after_seconds"], 2);
}

#[tokio::test]
async fn right_passphrase_before_the_fifth_miss_never_locks() {
    let h = start(Options::default()).await;
    for _ in 0..4 {
        h.post("cancel", json!({"passphrase": "nope"})).await;
    }
    h.cancel().await;
    for _ in 0..4 {
        let reply = h.post("cancel", json!({"passphrase": "nope"})).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn successful_sign_in_replaces_credentials_and_claude_recovers() {
    let h = start(Options {
        claude_enabled: true,
        old_credentials: false,
        ..Options::default()
    })
    .await;
    // No credentials yet: the card needs a sign-in.
    let before = h
        .claude_snapshot_until(|snapshot| snapshot["error_code"] == "unauthenticated")
        .await;
    assert_eq!(before["state"], "reauth_required");
    h.set_status(json!({"loginExpiresAt": "2031-05-06T07:08:09Z"}));
    let start = h.start().await;
    assert_eq!(start.status, StatusCode::OK);
    let url = start.json()["url"].as_str().unwrap().to_owned();
    assert!(
        url.starts_with("https://claude.ai/oauth/authorize?") && url.contains(LINK_SECRET),
        "{url}"
    );
    assert!(!start.text.contains(CODE));
    let during = h.get().await;
    assert_eq!(during["state"], "awaiting_code");
    let during_text = during.to_string();
    for secret in [LINK_SECRET, CODE, PASSPHRASE, "claude.ai"] {
        assert!(!during_text.contains(secret), "status leaked {secret}");
    }
    let env = std::fs::read_to_string(h.fake.join("login.env")).unwrap();
    assert!(env.contains("BROWSER=true"), "{env}");
    assert!(env.contains("TELEMETRY=1"), "{env}");
    assert!(env.contains("KEY=unset"), "{env}");
    assert!(env.trim_end().ends_with("ARGS=auth login"), "{env}");
    assert!(
        env.contains(&format!("CONFIG={}", h.config_dir.display())),
        "{env}"
    );

    let done = h.submit().await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.text);
    assert_eq!(
        done.json(),
        json!({"state": "succeeded", "login_ends_at": "2031-05-06T07:08:09Z"})
    );
    assert!(!done.text.contains(LINK_SECRET) && !done.text.contains(CODE));
    assert_eq!(
        std::fs::read_to_string(h.fake.join("received-code")).unwrap(),
        CODE
    );
    assert!(h.credentials().unwrap().contains("sk-new-access"));
    let after = h.get().await;
    assert_eq!(after["state"], "succeeded");
    assert_eq!(after["login_ends_at"], "2031-05-06T07:08:09Z");
    assert_eq!(after["failure"], Value::Null);
    // The immediate poll picks the new credentials up without a restart.
    let ok = h
        .claude_snapshot_until(|snapshot| snapshot["state"] == "ok")
        .await;
    assert_eq!(ok["error_code"], Value::Null);
    assert!(h.usage_hits.load(Ordering::SeqCst) >= 1);
    let text = logs().lock().unwrap().clone();
    assert!(String::from_utf8_lossy(&text).contains("Claude sign-in state"));
    assert_logs_clean();
}

#[tokio::test]
async fn sign_in_during_error_backoff_polls_at_once() {
    let h = start(Options {
        claude_enabled: true,
        fail_first_hit: true,
        ..Options::default()
    })
    .await;
    let failed = h
        .claude_snapshot_until(|snapshot| snapshot["error_code"] == "upstream")
        .await;
    assert_eq!(failed["state"], "unavailable");
    // The failure put Claude in a backoff of twenty minutes: a manual refresh is refused.
    let refused = h.send(Method::POST, "/api/refresh/claude", None).await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
    let hits = h.usage_hits.load(Ordering::SeqCst);
    let done = h.sign_in().await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.text);
    let ok = h
        .claude_snapshot_until(|snapshot| snapshot["state"] == "ok")
        .await;
    assert_eq!(ok["error_code"], Value::Null);
    assert!(h.usage_hits.load(Ordering::SeqCst) > hits);
    assert_logs_clean();
}

#[tokio::test]
async fn wrong_code_fails_plainly_and_a_new_start_works() {
    let h = start(Options::default()).await;
    h.set_mode("reject");
    let rejected = h.sign_in().await;
    assert_eq!(rejected.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(rejected.json(), json!({"error": "code_rejected"}));
    assert!(!rejected.text.contains("Invalid code"));
    assert_eq!(
        h.credentials().as_deref(),
        Some(OLD_CREDENTIALS),
        "a rejected code leaves the earlier login usable"
    );
    let status = h.get().await;
    assert_eq!(
        (status["state"].clone(), status["failure"].clone()),
        (json!("failed"), json!("code_rejected"))
    );
    assert_eq!(h.submit().await.json(), json!({"error": "no_session"}));
    gone(&h.login_pid()).await;
    h.set_mode("success");
    let retry = h.sign_in().await;
    assert_eq!(retry.status, StatusCode::OK, "{}", retry.text);
    assert!(h.credentials().unwrap().contains("sk-new-access"));
    assert_logs_clean();
}

#[tokio::test]
async fn missing_link_reports_link_timeout_and_kills_the_cli() {
    let h = start(Options {
        timings: Timings {
            link_wait: Duration::from_millis(600),
            ..Options::default().timings
        },
        mode: "nolink",
        ..Options::default()
    })
    .await;
    let started = Instant::now();
    let reply = h.start().await;
    assert_eq!(reply.status, StatusCode::BAD_GATEWAY);
    assert_eq!(reply.json(), json!({"error": "link_timeout"}));
    assert!(started.elapsed() >= Duration::from_millis(500));
    gone(&h.login_pid()).await;
    let status = h.get().await;
    assert_eq!(
        (status["state"].clone(), status["failure"].clone()),
        (json!("failed"), json!("link_timeout"))
    );
    assert!(
        h.credentials().is_some(),
        "a timeout before any code leaves credentials alone"
    );
    h.set_mode("success");
    assert_eq!(h.sign_in().await.status, StatusCode::OK);
}

#[tokio::test]
async fn a_late_link_is_still_returned() {
    let h = start(Options {
        mode: "delay",
        ..Options::default()
    })
    .await;
    let started = Instant::now();
    let reply = h.start().await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    assert!(started.elapsed() >= Duration::from_millis(900));
    assert_eq!(h.get().await["state"], "awaiting_code");
    h.cancel().await;
}

#[tokio::test]
async fn cancel_kills_the_cli_and_frees_the_slot() {
    let h = start(Options::default()).await;
    assert_eq!(h.start().await.status, StatusCode::OK);
    let pid = h.login_pid();
    assert!(process_alive(&pid));
    let cancelled = h.cancel().await;
    assert_eq!(cancelled.status, StatusCode::OK);
    assert_eq!(cancelled.json(), json!({"state": "idle"}));
    assert!(!process_alive(&pid));
    assert_eq!(h.get().await["state"], "idle");
    assert_eq!(h.cancel().await.json(), json!({"error": "no_session"}));
    assert_eq!(h.submit().await.json(), json!({"error": "no_session"}));
    assert_eq!(h.start().await.status, StatusCode::OK);
    h.cancel().await;
}

#[tokio::test]
async fn abandoned_session_expires_and_kills_the_cli() {
    let h = start(Options {
        timings: Timings {
            session: Duration::from_millis(800),
            ..Options::default().timings
        },
        ..Options::default()
    })
    .await;
    assert_eq!(h.start().await.status, StatusCode::OK);
    let pid = h.login_pid();
    tokio::time::sleep(Duration::from_millis(1300)).await;
    let status = h.get().await;
    assert_eq!(
        (status["state"].clone(), status["failure"].clone()),
        (json!("failed"), json!("expired"))
    );
    gone(&pid).await;
    assert_eq!(h.submit().await.json(), json!({"error": "no_session"}));
    assert_eq!(h.start().await.status, StatusCode::OK);
    h.cancel().await;
}

#[tokio::test]
async fn only_one_session_at_a_time() {
    let h = start(Options::default()).await;
    assert_eq!(h.start().await.status, StatusCode::OK);
    let pid = h.login_pid();
    let second = h.start().await;
    assert_eq!(second.status, StatusCode::CONFLICT);
    assert_eq!(second.json(), json!({"error": "busy"}));
    assert_eq!(
        h.login_pid(),
        pid,
        "the second start must not spawn the CLI"
    );
    assert!(process_alive(&pid));
    h.cancel().await;
}

#[tokio::test]
async fn cli_that_writes_credentials_and_then_fails_leaves_none_behind() {
    let h = start(Options {
        mode: "writefail",
        ..Options::default()
    })
    .await;
    let reply = h.sign_in().await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.json(), json!({"error": "code_rejected"}));
    assert_eq!(h.credentials(), None);
    assert_logs_clean();
}

#[tokio::test]
async fn cli_that_never_finishes_after_the_code_fails_and_is_killed() {
    let h = start(Options {
        mode: "hang",
        timings: Timings {
            code_wait: Duration::from_millis(700),
            ..Options::default().timings
        },
        ..Options::default()
    })
    .await;
    let reply = h.sign_in().await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.json(), json!({"error": "failed"}));
    gone(&h.login_pid()).await;
    assert_eq!(
        h.credentials().as_deref(),
        Some(OLD_CREDENTIALS),
        "a timeout without new credentials keeps the earlier login"
    );
    assert_eq!(h.get().await["failure"], "failed");
}

#[tokio::test]
async fn credentials_without_the_usage_scope_are_rejected_and_deleted() {
    let h = start(Options {
        mode: "noscope",
        ..Options::default()
    })
    .await;
    let reply = h.sign_in().await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.json(), json!({"error": "missing_scope"}));
    assert_eq!(h.credentials(), None);
    assert_eq!(h.get().await["failure"], "missing_scope");
    assert_logs_clean();
}

#[tokio::test]
async fn only_a_claude_ai_login_in_the_configured_directory_is_kept() {
    let h = start(Options::default()).await;
    for status in [
        json!({"authMethod": "oauth_token"}),
        json!({"authMethod": "claude.ai", "configDirectory": "/somewhere/else"}),
    ] {
        h.set_status(status);
        let reply = h.sign_in().await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(reply.json(), json!({"error": "not_subscription"}));
        assert_eq!(h.credentials(), None);
        assert_eq!(h.get().await["failure"], "not_subscription");
    }
}

#[tokio::test]
async fn collector_neither_errors_nor_hangs_while_a_session_runs() {
    let h = start(Options {
        claude_enabled: true,
        ..Options::default()
    })
    .await;
    h.claude_snapshot_until(|snapshot| snapshot["state"] == "ok")
        .await;
    let hits = h.usage_hits.load(Ordering::SeqCst);
    assert_eq!(h.start().await.status, StatusCode::OK);
    let refresh = h.send(Method::POST, "/api/refresh/claude", None).await;
    assert_eq!(refresh.status, StatusCode::ACCEPTED);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let during = h.claude_snapshot_until(|_| true).await;
    assert_eq!(during["state"], "ok");
    assert_eq!(during["error_code"], Value::Null);
    assert_eq!(
        h.usage_hits.load(Ordering::SeqCst),
        hits,
        "no poll while signing in"
    );
    h.cancel().await;
    // The skipped poll is retried shortly after the session ends.
    let deadline = Instant::now() + Duration::from_secs(10);
    while h.usage_hits.load(Ordering::SeqCst) == hits {
        assert!(Instant::now() < deadline, "poll was never retried");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let after = h.claude_snapshot_until(|_| true).await;
    assert_eq!(
        (after["state"].clone(), after["error_code"].clone()),
        (json!("ok"), Value::Null)
    );
}

#[tokio::test]
async fn login_end_date_accepts_known_shapes_and_flags_renewal_within_ten_days() {
    let now = chrono::Utc::now();
    let in_days = |days: i64| now + chrono::Duration::days(days);
    let cases = [
        (json!({"loginExpiresAt": in_days(5).to_rfc3339()}), true),
        (json!({"loginExpiresAt": in_days(9).timestamp()}), true),
        (
            json!({"loginExpiresAt": in_days(30).timestamp_millis()}),
            false,
        ),
        (json!({"loginExpiresAt": in_days(30).to_rfc3339()}), false),
        (
            json!({"loginExpiresAt": {"earliest": in_days(3).to_rfc3339(), "latest": in_days(40).to_rfc3339()}}),
            false,
        ),
    ];
    for (status, due) in cases {
        let h = start(Options::default()).await;
        h.set_status(status.clone());
        let reply = h.sign_in().await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
        let ends = reply.json()["login_ends_at"].as_str().unwrap().to_owned();
        assert!(ends.ends_with('Z'), "{ends}");
        let view = h.get().await;
        assert_eq!(view["login_ends_at"], json!(ends), "{status}");
        assert_eq!(view["renewal_due"], due, "{status}");
    }
}

#[tokio::test]
async fn absent_or_unreadable_login_end_is_not_an_error() {
    for status in [
        json!({}),
        json!({"loginExpiresAt": null}),
        json!({"loginExpiresAt": "soon"}),
    ] {
        let h = start(Options::default()).await;
        h.set_status(status);
        let reply = h.sign_in().await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
        assert_eq!(
            reply.json(),
            json!({"state": "succeeded", "login_ends_at": null})
        );
        let view = h.get().await;
        assert_eq!(
            (view["login_ends_at"].clone(), view["renewal_due"].clone()),
            (Value::Null, json!(false))
        );
    }
}

#[tokio::test]
async fn status_refreshes_the_end_date_only_when_idle_and_stale() {
    let h = start(Options {
        timings: Timings {
            status_ttl: Duration::from_millis(1),
            ..Options::default().timings
        },
        ..Options::default()
    })
    .await;
    h.set_status(json!({"loginExpiresAt": "2031-01-01T00:00:00Z"}));
    assert_eq!(h.get().await["login_ends_at"], "2031-01-01T00:00:00Z");
    h.set_status(json!({"loginExpiresAt": "2032-02-02T00:00:00Z"}));
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(h.get().await["login_ends_at"], "2032-02-02T00:00:00Z");
    // Never while a session is active: the CLI may be rewriting credentials.
    assert_eq!(h.start().await.status, StatusCode::OK);
    let calls = h.status_calls();
    h.set_status(json!({"loginExpiresAt": "2033-03-03T00:00:00Z"}));
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(h.get().await["login_ends_at"], "2032-02-02T00:00:00Z");
    assert_eq!(h.status_calls(), calls);
    h.cancel().await;
}

#[tokio::test]
async fn end_date_is_cached_between_status_requests() {
    let h = start(Options::default()).await;
    h.set_status(json!({"loginExpiresAt": "2031-01-01T00:00:00Z"}));
    h.get().await;
    let calls = h.status_calls();
    for _ in 0..3 {
        h.get().await;
    }
    assert_eq!(h.status_calls(), calls);
}
