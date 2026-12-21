//! Codex sign-in from the Admin app: the server runs its own `codex app-server` and starts the
//! official device-code login (`account/login/start`, `chatgptDeviceCode`). The verification
//! link, the one-time code, the login id, the passphrase and all App Server output stay out of
//! logs and error values; only coarse state names and failure codes are logged. The server
//! never writes or deletes credentials: the App Server writes `auth.json` only on success.
use crate::{
    passphrase::PassphraseGuard,
    providers::codex::{AppServer, CodexGate},
    scheduler::Control,
    settings::ServerSettings,
    sign_in::Refusal,
};
use quota_core::Provider;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{oneshot, watch},
    task::JoinHandle,
    time::{Instant, timeout},
};

/// JSON-RPC `invalid_request`: the App Server refuses device-code login for this account.
const INVALID_REQUEST: i64 = -32600;
/// Best effort time for `account/login/cancel` to be answered before the App Server is killed.
const CANCEL_WAIT: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub struct Timings {
    /// How long an unapproved session lives. Slightly under the App Server's own 15-minute
    /// device-code timeout, so that an unapproved code ends as `expired`, not as a failed login.
    pub session: Duration,
    /// How long a start waits for the App Server to hand out a link and code.
    pub start_wait: Duration,
    /// How long a start waits for a collector poll that is still running.
    pub writer_wait: Duration,
}
impl Default for Timings {
    fn default() -> Self {
        Self {
            session: Duration::from_secs(15 * 60 - 20),
            start_wait: Duration::from_secs(20),
            writer_wait: Duration::from_secs(5),
        }
    }
}

pub struct CodexSignInConfig {
    pub binary: PathBuf,
    pub home: PathBuf,
    pub timings: Timings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Failure {
    NotEnabled,
    Expired,
    Failed,
}
impl Failure {
    pub fn code(self) -> &'static str {
        match self {
            Self::NotEnabled => "not_enabled",
            Self::Expired => "expired",
            Self::Failed => "failed",
        }
    }
}

/// What start hands to the operator, once.
pub struct Started {
    pub url: String,
    pub code: String,
}

/// The running login: the driver task owns the App Server and the gate hold.
struct Live {
    cancel: oneshot::Sender<()>,
    driver: JoinHandle<()>,
}

enum Phase {
    Idle,
    Starting,
    AwaitingApproval(Live),
    Succeeded,
    Failed(Failure),
}
impl Phase {
    fn name(&self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Starting => "starting",
            Self::AwaitingApproval(_) => "awaiting_approval",
            Self::Succeeded => "succeeded",
            Self::Failed(_) => "failed",
        }
    }
    fn active(&self) -> bool {
        matches!(self, Self::Starting | Self::AwaitingApproval(_))
    }
}

struct Inner {
    phase: Phase,
    generation: u64,
}

pub struct View {
    pub available: bool,
    pub state: &'static str,
    pub failure: Option<Failure>,
}

pub struct CodexSignIn {
    config: CodexSignInConfig,
    guard: Arc<PassphraseGuard>,
    gate: Arc<CodexGate>,
    codex: Arc<Control>,
    settings: watch::Receiver<ServerSettings>,
    inner: Mutex<Inner>,
}

enum End {
    Approved,
    Failed,
    FailedAfterApproval,
    Expired,
    Cancelled,
}

impl CodexSignIn {
    pub fn new(
        config: CodexSignInConfig,
        guard: Arc<PassphraseGuard>,
        gate: Arc<CodexGate>,
        codex: Arc<Control>,
        settings: watch::Receiver<ServerSettings>,
    ) -> Arc<Self> {
        Arc::new(Self {
            config,
            guard,
            gate,
            codex,
            settings,
            inner: Mutex::new(Inner {
                phase: Phase::Idle,
                generation: 0,
            }),
        })
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub async fn view(&self) -> View {
        let available = self.guard.available().await;
        let inner = self.inner();
        View {
            available,
            state: inner.phase.name(),
            failure: match inner.phase {
                Phase::Failed(failure) => Some(failure),
                _ => None,
            },
        }
    }

    fn set(&self, generation: u64, phase: Phase) {
        let mut inner = self.inner();
        if inner.generation == generation {
            tracing::info!(state = phase.name(), "Codex sign-in state");
            inner.phase = phase;
        }
    }
    fn fail(&self, generation: u64, failure: Failure) {
        tracing::warn!(code = failure.code(), "Codex sign-in failed");
        self.set(generation, Phase::Failed(failure));
    }

    /// Moves an awaiting session to its end state; `false` when a cancel already took it.
    fn finish(&self, generation: u64, phase: Phase) -> bool {
        let mut inner = self.inner();
        if inner.generation != generation || !matches!(inner.phase, Phase::AwaitingApproval(_)) {
            return false;
        }
        tracing::info!(state = phase.name(), "Codex sign-in state");
        if let Phase::Failed(failure) = &phase {
            tracing::warn!(code = failure.code(), "Codex sign-in failed");
        }
        inner.phase = phase;
        true
    }

    /// Starts a session and returns the verification link and code.
    pub async fn start(self: &Arc<Self>, passphrase: &str) -> Result<Started, Refusal> {
        self.guard.authenticate(passphrase).await?;
        let generation = {
            let mut inner = self.inner();
            if inner.phase.active() {
                return Err(Refusal::Busy);
            }
            inner.generation += 1;
            inner.phase = Phase::Starting;
            inner.generation
        };
        tracing::info!(state = "starting", "Codex sign-in state");
        // Detached so a dropped request cannot leave the session half-started.
        let this = self.clone();
        match tokio::spawn(async move { this.run_start(generation).await }).await {
            Ok(result) => result,
            Err(_) => {
                self.fail(generation, Failure::Failed);
                Err(Refusal::StartFailed)
            }
        }
    }

    async fn run_start(self: Arc<Self>, generation: u64) -> Result<Started, Refusal> {
        let timings = self.config.timings.clone();
        let Some(hold) = self.gate.hold(timings.writer_wait).await else {
            self.set(generation, Phase::Idle);
            return Err(Refusal::Busy);
        };
        let Ok(mut server) = AppServer::spawn(&self.config.binary, &self.config.home) else {
            drop(hold);
            self.fail(generation, Failure::Failed);
            return Err(Refusal::StartFailed);
        };
        let begun = timeout(timings.start_wait, async {
            server.initialize().await?;
            server
                .request("account/login/start", json!({"type": "chatgptDeviceCode"}))
                .await
        })
        .await;
        let started = match begun {
            Ok(Ok(Ok(result))) => {
                parse_started(&result).map(|(login, url, code)| (login, Started { url, code }))
            }
            Ok(Ok(Err(error))) => Err(
                if error.get("code").and_then(Value::as_i64) == Some(INVALID_REQUEST) {
                    Failure::NotEnabled
                } else {
                    Failure::Failed
                },
            ),
            _ => Err(Failure::Failed),
        };
        let (login_id, started) = match started {
            Ok(parts) => parts,
            Err(failure) => {
                server.kill().await;
                drop(server);
                drop(hold);
                self.fail(generation, failure);
                return Err(match failure {
                    Failure::NotEnabled => Refusal::NotEnabled,
                    _ => Refusal::StartFailed,
                });
            }
        };
        let deadline = Instant::now() + timings.session;
        let (cancel, cancelled) = oneshot::channel();
        let this = self.clone();
        // The driver's `finish` needs the lock held here, so it cannot run before the phase is set.
        let mut inner = self.inner();
        let driver = tokio::spawn(async move {
            this.drive(generation, server, login_id, hold, deadline, cancelled)
                .await;
        });
        inner.phase = Phase::AwaitingApproval(Live { cancel, driver });
        drop(inner);
        tracing::info!(state = "awaiting_approval", "Codex sign-in state");
        Ok(started)
    }

    /// Owns the App Server until the session ends, then stops it and releases the gate.
    async fn drive(
        self: Arc<Self>,
        generation: u64,
        mut server: AppServer,
        login_id: String,
        hold: crate::providers::codex::CodexHold,
        deadline: Instant,
        cancelled: oneshot::Receiver<()>,
    ) {
        let approved = tokio::select! {
            outcome = await_login(&mut server, &login_id) => Ok(outcome),
            _ = tokio::time::sleep_until(deadline) => Err(End::Expired),
            _ = cancelled => Err(End::Cancelled),
        };
        // Cancel or expiry won the race, but the approval may have landed first. The App Server
        // answers the cancel and then reports this login's outcome; a successful completion means
        // it already replaced auth.json, so that outcome stands. Bounded, best effort.
        let approved = match approved {
            Err(lost) => {
                let sent = server
                    .send_request("account/login/cancel", json!({"loginId": login_id}))
                    .await
                    .is_ok();
                let won = sent
                    && matches!(
                        timeout(CANCEL_WAIT, await_login(&mut server, &login_id)).await,
                        Ok(Ok(()))
                    );
                if won { Ok(Ok(())) } else { Err(lost) }
            }
            done => done,
        };
        // Once the App Server reports success it has replaced auth.json, so the outcome can no
        // longer be cancelled or expired: the account check runs un-raced, bounded on its own.
        let end = match approved {
            Ok(Ok(())) => {
                match timeout(self.config.timings.start_wait, verify_account(&mut server)).await {
                    Ok(Ok(())) => End::Approved,
                    _ => End::FailedAfterApproval,
                }
            }
            Ok(Err(_)) => End::Failed,
            Err(end) => end,
        };
        // Every ending stops the App Server before the collector may start its own.
        server.kill().await;
        drop(server);
        drop(hold);
        match end {
            End::Approved => self.approved(generation),
            End::Failed => {
                self.finish(generation, Phase::Failed(Failure::Failed));
            }
            End::FailedAfterApproval => self.failed_after_approval(generation),
            End::Expired => {
                self.finish(generation, Phase::Failed(Failure::Expired));
            }
            End::Cancelled => {}
        }
        // Every ending may have changed auth.json (approval, or a failure after the App Server
        // wrote it) and leaves the collector without its App Server. Collection stays the
        // operator's choice: no poll while it is disabled.
        if self.settings.borrow().provider(Provider::Codex).enabled {
            self.codex.credentials_changed();
        }
    }

    /// Records a failed account check even when a racing cancel already moved the phase to
    /// idle: the App Server replaced the credentials either way.
    fn failed_after_approval(&self, generation: u64) {
        let mut inner = self.inner();
        if inner.generation == generation
            && matches!(inner.phase, Phase::AwaitingApproval(_) | Phase::Idle)
        {
            tracing::warn!(code = Failure::Failed.code(), "Codex sign-in failed");
            tracing::info!(state = "failed", "Codex sign-in state");
            inner.phase = Phase::Failed(Failure::Failed);
        }
    }

    /// Records success even when a racing cancel already moved the phase to idle: the App
    /// Server wrote the credentials either way. A newer generation is never touched.
    fn approved(&self, generation: u64) {
        let mut inner = self.inner();
        if inner.generation == generation
            && matches!(inner.phase, Phase::AwaitingApproval(_) | Phase::Idle)
        {
            tracing::info!(state = "succeeded", "Codex sign-in state");
            inner.phase = Phase::Succeeded;
        }
    }

    /// Cancels the login while it awaits approval and returns once the App Server is gone.
    pub async fn cancel(
        &self,
        passphrase: &str,
    ) -> Result<(&'static str, Option<Failure>), Refusal> {
        self.guard.authenticate(passphrase).await?;
        let live = {
            let mut inner = self.inner();
            if !matches!(inner.phase, Phase::AwaitingApproval(_)) {
                return Err(Refusal::NoSession);
            }
            match std::mem::replace(&mut inner.phase, Phase::Idle) {
                Phase::AwaitingApproval(live) => live,
                _ => return Err(Refusal::NoSession),
            }
        };
        let generation = {
            let inner = self.inner();
            tracing::info!(state = "idle", "Codex sign-in state");
            inner.generation
        };
        let _ = live.cancel.send(());
        let _ = live.driver.await;
        // The driver may have found the approval had won the race; report what the session ended
        // as. A newer session started meanwhile is not this one's outcome.
        let inner = self.inner();
        Ok(match inner.phase {
            Phase::Succeeded if inner.generation == generation => ("succeeded", None),
            Phase::Failed(failure) if inner.generation == generation => ("failed", Some(failure)),
            _ => ("idle", None),
        })
    }
}

/// `(loginId, verificationUrl, userCode)` from the `account/login/start` result.
fn parse_started(result: &Value) -> Result<(String, String, String), Failure> {
    let text = |key: &str| {
        result
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    match (text("loginId"), text("verificationUrl"), text("userCode")) {
        (Some(login), Some(url), Some(code)) => Ok((login, url, code)),
        _ => Err(Failure::Failed),
    }
}

/// Waits for a successful `account/login/completed` for this login. A server-to-client request
/// is never answered and counts as failure.
async fn await_login(server: &mut AppServer, login_id: &str) -> Result<(), Failure> {
    loop {
        let frame = server.read_frame().await.map_err(|_| Failure::Failed)?;
        let Some(object) = frame.as_object() else {
            return Err(Failure::Failed);
        };
        let Some(method) = object.get("method").and_then(Value::as_str) else {
            continue;
        };
        if object.contains_key("id") {
            return Err(Failure::Failed);
        }
        if method != "account/login/completed" {
            continue;
        }
        let params = &object["params"];
        if params.get("loginId").and_then(Value::as_str) != Some(login_id) {
            continue;
        }
        if params.get("success").and_then(Value::as_bool) != Some(true) {
            return Err(Failure::Failed);
        }
        return Ok(());
    }
}

/// Checks the account type on the same App Server after approval.
async fn verify_account(server: &mut AppServer) -> Result<(), Failure> {
    let account = match server
        .request("account/read", json!({"refreshToken": false}))
        .await
    {
        Ok(Ok(result)) => result,
        _ => return Err(Failure::Failed),
    };
    match account
        .get("account")
        .and_then(|account| account.get("type"))
        .and_then(Value::as_str)
    {
        Some("chatgpt") => Ok(()),
        _ => Err(Failure::Failed),
    }
}
