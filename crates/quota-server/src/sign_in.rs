//! Claude sign-in from the Admin app: drives the unmodified `claude auth login` as a child
//! process. The authorize link, the pasted code, the passphrase and all CLI output stay out of
//! logs and error values; only coarse state names and error codes are logged.
use crate::{
    auth::claude_credentials::{CLAUDE_WRITER, Credentials, SignInHold, hold_for_sign_in},
    scheduler::Control,
};
use chrono::{DateTime, Duration as ChronoDuration, SecondsFormat, Utc};
use quota_core::ErrorCode;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdin, Command},
    sync::{mpsc, oneshot},
    task::AbortHandle,
};

const LINK_MARKER: &[u8] = b"https://claude.ai/oauth/authorize";
const WRONG_PASSPHRASES_BEFORE_LOCKOUT: u32 = 5;
const RENEWAL_WINDOW_DAYS: i64 = 10;
const MAX_CODE_CHARS: usize = 512;
const MAX_STATUS_BYTES: usize = 65_536;
const SCAN_LIMIT: usize = 64 * 1024;

#[derive(Clone)]
pub struct Timings {
    pub session: Duration,
    pub link_wait: Duration,
    /// How long a start waits for a collector that holds the Claude credentials.
    pub writer_wait: Duration,
    pub code_wait: Duration,
    pub status_wait: Duration,
    /// Minimum age of the cached login end date before a status request refreshes it.
    pub status_ttl: Duration,
    pub lockout_base: Duration,
    pub lockout_max: Duration,
}
impl Default for Timings {
    fn default() -> Self {
        Self {
            session: Duration::from_secs(600),
            link_wait: Duration::from_secs(20),
            writer_wait: Duration::from_secs(5),
            code_wait: Duration::from_secs(90),
            status_wait: Duration::from_secs(15),
            status_ttl: Duration::from_secs(15 * 60),
            lockout_base: Duration::from_secs(60),
            lockout_max: Duration::from_secs(3600),
        }
    }
}

pub struct SignInConfig {
    pub binary: PathBuf,
    pub config_dir: PathBuf,
    pub passphrase_file: PathBuf,
    pub timings: Timings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Failure {
    LinkTimeout,
    CodeRejected,
    NotSubscription,
    MissingScope,
    Expired,
    Failed,
}
impl Failure {
    pub fn code(self) -> &'static str {
        match self {
            Self::LinkTimeout => "link_timeout",
            Self::CodeRejected => "code_rejected",
            Self::NotSubscription => "not_subscription",
            Self::MissingScope => "missing_scope",
            Self::Expired => "expired",
            Self::Failed => "failed",
        }
    }
}

/// Why a request was turned down. The HTTP layer maps each to a status and error code.
#[derive(Debug)]
pub enum Refusal {
    Unavailable,
    BadPassphrase,
    RateLimited(u64),
    Busy,
    NoSession,
    Invalid,
    /// Start: no authorize link appeared in time.
    LinkTimeout,
    /// Start: the CLI could not be run or ended before printing a link.
    StartFailed,
    /// Code step: the session is over with this failure.
    Rejected(Failure),
}

/// A running `claude auth login`, owned by exactly one phase at a time.
struct Live {
    child: Child,
    stdin: ChildStdin,
    /// Dropped only after the child is gone.
    hold: SignInHold,
    readers: Readers,
    expiry: AbortHandle,
    /// Credentials file identity before the CLI started.
    before: Option<FileId>,
}
struct Readers(Vec<AbortHandle>);

type FileId = (u64, u64, i64, i64, u64);

/// Identity, change time and size of a file, `None` when absent.
async fn fingerprint(path: &Path) -> Option<FileId> {
    use std::os::unix::fs::MetadataExt;
    let meta = tokio::fs::metadata(path).await.ok()?;
    Some((
        meta.dev(),
        meta.ino(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.size(),
    ))
}

impl Drop for Readers {
    fn drop(&mut self) {
        for handle in &self.0 {
            handle.abort();
        }
    }
}
impl Live {
    async fn kill(mut self) {
        self.expiry.abort();
        let _ = self.child.kill().await;
    }
}

enum Phase {
    Idle,
    Starting,
    AwaitingCode(Box<Live>),
    Verifying,
    Succeeded,
    Failed(Failure),
}
impl Phase {
    fn name(&self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Starting => "starting",
            Self::AwaitingCode(_) => "awaiting_code",
            Self::Verifying => "verifying",
            Self::Succeeded => "succeeded",
            Self::Failed(_) => "failed",
        }
    }
    fn active(&self) -> bool {
        matches!(
            self,
            Self::Starting | Self::AwaitingCode(_) | Self::Verifying
        )
    }
}

#[derive(Default)]
struct Limiter {
    wrong: u32,
    lockouts: u32,
    locked_until: Option<Instant>,
}

struct Inner {
    phase: Phase,
    generation: u64,
    limiter: Limiter,
    login_ends_at: Option<DateTime<Utc>>,
    ends_checked: Option<Instant>,
}

pub struct View {
    pub available: bool,
    pub state: &'static str,
    pub failure: Option<Failure>,
    pub login_ends_at: Option<String>,
    pub renewal_due: bool,
}

pub struct SignIn {
    config: SignInConfig,
    claude: Arc<Control>,
    inner: Mutex<Inner>,
}

impl SignIn {
    pub fn new(config: SignInConfig, claude: Arc<Control>) -> Arc<Self> {
        Arc::new(Self {
            config,
            claude,
            inner: Mutex::new(Inner {
                phase: Phase::Idle,
                generation: 0,
                limiter: Limiter::default(),
                login_ends_at: None,
                ends_checked: None,
            }),
        })
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn passphrase(&self) -> Option<String> {
        let text = tokio::fs::read_to_string(&self.config.passphrase_file)
            .await
            .ok()?;
        let text = text.trim_end_matches(['\n', '\r']);
        (!text.is_empty()).then(|| text.to_owned())
    }

    pub async fn view(&self) -> View {
        let available = self.passphrase().await.is_some();
        self.refresh_login_end().await;
        let inner = self.inner();
        let ends = inner.login_ends_at;
        View {
            available,
            state: inner.phase.name(),
            failure: match inner.phase {
                Phase::Failed(failure) => Some(failure),
                _ => None,
            },
            login_ends_at: ends.map(|at| at.to_rfc3339_opts(SecondsFormat::Secs, true)),
            renewal_due: ends
                .is_some_and(|at| at < Utc::now() + ChronoDuration::days(RENEWAL_WINDOW_DAYS)),
        }
    }

    /// Order: unavailable, lockout, constant-time compare.
    async fn authenticate(&self, given: &str) -> Result<(), Refusal> {
        let expected = self.passphrase().await.ok_or(Refusal::Unavailable)?;
        let timings = &self.config.timings;
        let mut inner = self.inner();
        let limiter = &mut inner.limiter;
        if let Some(until) = limiter.locked_until {
            let now = Instant::now();
            if until > now {
                let remaining = until - now;
                return Err(Refusal::RateLimited(
                    remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0),
                ));
            }
            limiter.locked_until = None;
        }
        if constant_time_eq(expected.as_bytes(), given.as_bytes()) {
            *limiter = Limiter::default();
            return Ok(());
        }
        limiter.wrong += 1;
        if limiter.wrong >= WRONG_PASSPHRASES_BEFORE_LOCKOUT {
            let delay = timings
                .lockout_base
                .saturating_mul(1u32 << limiter.lockouts.min(16))
                .min(timings.lockout_max);
            limiter.locked_until = Some(Instant::now() + delay);
            limiter.lockouts += 1;
            limiter.wrong = 0;
            tracing::warn!("Claude sign-in locked after repeated wrong passphrases");
        }
        Err(Refusal::BadPassphrase)
    }

    fn set(&self, generation: u64, phase: Phase) {
        let mut inner = self.inner();
        if inner.generation == generation {
            tracing::info!(state = phase.name(), "Claude sign-in state");
            inner.phase = phase;
        }
    }
    fn fail(&self, generation: u64, failure: Failure) {
        tracing::warn!(code = failure.code(), "Claude sign-in failed");
        self.set(generation, Phase::Failed(failure));
    }

    /// Starts a session and returns the authorize link.
    pub async fn start(self: &Arc<Self>, passphrase: &str) -> Result<String, Refusal> {
        self.authenticate(passphrase).await?;
        let generation = {
            let mut inner = self.inner();
            if inner.phase.active() {
                return Err(Refusal::Busy);
            }
            inner.generation += 1;
            inner.phase = Phase::Starting;
            inner.generation
        };
        tracing::info!(state = "starting", "Claude sign-in state");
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

    async fn run_start(self: Arc<Self>, generation: u64) -> Result<String, Refusal> {
        let timings = self.config.timings.clone();
        let deadline = Instant::now() + timings.session;
        let Some(hold) = hold_for_sign_in(timings.writer_wait).await else {
            self.set(generation, Phase::Idle);
            return Err(Refusal::Busy);
        };
        let before = fingerprint(&self.config.config_dir.join(".credentials.json")).await;
        let mut command = self.command(["auth", "login"]);
        command.stdin(Stdio::piped());
        command.stdout(Stdio::piped());
        command.stderr(Stdio::piped());
        let Ok(mut child) = command.spawn() else {
            self.fail(generation, Failure::Failed);
            return Err(Refusal::StartFailed);
        };
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            let _ = child.kill().await;
            self.fail(generation, Failure::Failed);
            return Err(Refusal::StartFailed);
        };
        let (chunks, received) = mpsc::channel(32);
        let (found, link) = oneshot::channel();
        let readers = Readers(vec![
            forward(stdout, chunks.clone()),
            forward(stderr, chunks),
            tokio::spawn(find_link(received, found)).abort_handle(),
        ]);
        let outcome = tokio::time::timeout(timings.link_wait, link).await;
        let (link, failure) = match outcome {
            Ok(Ok(link)) => (Some(link), Failure::Failed),
            Ok(Err(_)) => (None, Failure::Failed),
            Err(_) => (None, Failure::LinkTimeout),
        };
        let Some(link) = link else {
            let _ = child.kill().await;
            drop(readers);
            self.fail(generation, failure);
            return Err(match failure {
                Failure::LinkTimeout => Refusal::LinkTimeout,
                _ => Refusal::StartFailed,
            });
        };
        let this = self.clone();
        let expiry = tokio::spawn(async move {
            tokio::time::sleep_until(deadline.into()).await;
            this.expire(generation).await;
        })
        .abort_handle();
        let live = Live {
            child,
            stdin,
            hold,
            readers,
            expiry,
            before,
        };
        let mut inner = self.inner();
        inner.phase = Phase::AwaitingCode(Box::new(live));
        drop(inner);
        tracing::info!(state = "awaiting_code", "Claude sign-in state");
        Ok(link)
    }

    async fn expire(&self, generation: u64) {
        let live = {
            let mut inner = self.inner();
            if inner.generation != generation || !matches!(inner.phase, Phase::AwaitingCode(_)) {
                return;
            }
            match std::mem::replace(&mut inner.phase, Phase::Failed(Failure::Expired)) {
                Phase::AwaitingCode(live) => *live,
                _ => return,
            }
        };
        tracing::warn!(code = Failure::Expired.code(), "Claude sign-in failed");
        live.kill().await;
    }

    pub async fn cancel(&self, passphrase: &str) -> Result<(), Refusal> {
        self.authenticate(passphrase).await?;
        let live = {
            let mut inner = self.inner();
            if !matches!(inner.phase, Phase::AwaitingCode(_)) {
                return Err(Refusal::NoSession);
            }
            match std::mem::replace(&mut inner.phase, Phase::Idle) {
                Phase::AwaitingCode(live) => *live,
                _ => return Err(Refusal::NoSession),
            }
        };
        tracing::info!(state = "idle", "Claude sign-in state");
        live.kill().await;
        Ok(())
    }

    /// Hands the code to the CLI and waits for the verified outcome.
    pub async fn submit_code(
        self: &Arc<Self>,
        passphrase: &str,
        code: &str,
    ) -> Result<Option<String>, Refusal> {
        self.authenticate(passphrase).await?;
        let code = code.trim();
        if code.is_empty()
            || code.chars().count() > MAX_CODE_CHARS
            || code.chars().any(char::is_control)
        {
            return Err(Refusal::Invalid);
        }
        let (live, generation) = {
            let mut inner = self.inner();
            if !matches!(inner.phase, Phase::AwaitingCode(_)) {
                return Err(Refusal::NoSession);
            }
            let Phase::AwaitingCode(live) = std::mem::replace(&mut inner.phase, Phase::Verifying)
            else {
                return Err(Refusal::NoSession);
            };
            let live = *live;
            (live, inner.generation)
        };
        tracing::info!(state = "verifying", "Claude sign-in state");
        live.expiry.abort();
        let this = self.clone();
        let code = code.to_owned();
        match tokio::spawn(async move { this.run_code(generation, live, code).await }).await {
            Ok(result) => result,
            Err(_) => {
                self.fail(generation, Failure::Failed);
                Err(Refusal::Rejected(Failure::Failed))
            }
        }
    }

    async fn run_code(
        self: Arc<Self>,
        generation: u64,
        live: Live,
        code: String,
    ) -> Result<Option<String>, Refusal> {
        let Live {
            mut child,
            mut stdin,
            hold,
            readers,
            before,
            ..
        } = live;
        let written = async {
            stdin.write_all(code.as_bytes()).await?;
            stdin.write_all(b"\n").await?;
            stdin.flush().await
        }
        .await;
        drop(code);
        let outcome = match tokio::time::timeout(self.config.timings.code_wait, child.wait()).await
        {
            Err(_) => Err(Failure::Failed),
            Ok(Ok(exit)) if exit.success() && written.is_ok() => self.verify().await,
            Ok(_) => Err(Failure::CodeRejected),
        };
        // Success exits on its own; any other path must not leave the CLI running.
        let _ = child.kill().await;
        drop(readers);
        drop(stdin);
        let credentials_path = self.config.config_dir.join(".credentials.json");
        match outcome {
            Ok(ends) => {
                {
                    let mut inner = self.inner();
                    inner.login_ends_at = ends;
                    inner.ends_checked = Some(Instant::now());
                }
                self.set(generation, Phase::Succeeded);
                drop(hold);
                // Refused only during a Retry-After floor, which the scheduler honours anyway.
                let _ = self.claude.request_refresh();
                Ok(ends.map(|at| at.to_rfc3339_opts(SecondsFormat::Secs, true)))
            }
            Err(failure) => {
                // Only credentials this session's CLI wrote are unusable; an earlier login stays.
                if fingerprint(&credentials_path).await != before {
                    let _ = tokio::fs::remove_file(&credentials_path).await;
                }
                {
                    let mut inner = self.inner();
                    inner.login_ends_at = None;
                }
                self.fail(generation, failure);
                drop(hold);
                Err(Refusal::Rejected(failure))
            }
        }
    }

    /// claude.ai login in the configured directory whose credentials can read usage.
    async fn verify(&self) -> Result<Option<DateTime<Utc>>, Failure> {
        let status = self.status().await.ok_or(Failure::Failed)?;
        let method = status.get("authMethod").and_then(Value::as_str);
        let directory = status.get("configDirectory").and_then(Value::as_str);
        if method != Some("claude.ai") || directory.map(Path::new) != Some(&self.config.config_dir)
        {
            return Err(Failure::NotSubscription);
        }
        let directory = self.config.config_dir.clone();
        match tokio::task::spawn_blocking(move || Credentials::load(&directory)).await {
            Ok(Ok(_)) => Ok(parse_login_end(&status)),
            Ok(Err(error)) if error.code == ErrorCode::AccessDenied => Err(Failure::MissingScope),
            _ => Err(Failure::Failed),
        }
    }

    /// `claude auth status` JSON, `None` on any failure.
    async fn status(&self) -> Option<Value> {
        let mut command = self.command(["auth", "status"]);
        command.stdin(Stdio::null());
        command.stdout(Stdio::piped());
        command.stderr(Stdio::null());
        let output = tokio::time::timeout(self.config.timings.status_wait, command.output())
            .await
            .ok()?
            .ok()?;
        if !output.status.success() || output.stdout.len() > MAX_STATUS_BYTES {
            return None;
        }
        serde_json::from_slice(&output.stdout).ok()
    }

    /// Reads the login end date at most once per `status_ttl`, only while no session is active and
    /// only while owning the credentials, because the CLI may refresh tokens.
    async fn refresh_login_end(&self) {
        let previous = {
            let mut inner = self.inner();
            let stale = inner
                .ends_checked
                .is_none_or(|at| at.elapsed() >= self.config.timings.status_ttl);
            if inner.phase.active() || !stale {
                return;
            }
            inner.ends_checked.replace(Instant::now())
        };
        let Ok(_writer) = CLAUDE_WRITER.try_lock() else {
            self.inner().ends_checked = previous;
            return;
        };
        let ends = self
            .status()
            .await
            .and_then(|status| parse_login_end(&status));
        self.inner().login_ends_at = ends;
    }

    fn command<const N: usize>(&self, args: [&str; N]) -> Command {
        let mut command = Command::new(&self.config.binary);
        command
            .args(args)
            .env("CLAUDE_CONFIG_DIR", &self.config.config_dir)
            .env("BROWSER", "true")
            .env("DISABLE_AUTOUPDATER", "1")
            .env("DISABLE_TELEMETRY", "1")
            .env("DISABLE_ERROR_REPORTING", "1")
            .kill_on_drop(true);
        for key in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "CLAUDE_CODE_OAUTH_REFRESH_TOKEN",
            "OPENAI_API_KEY",
        ] {
            command.env_remove(key);
        }
        command
    }
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let mut difference = left.len() ^ right.len();
    for index in 0..left.len().max(right.len()) {
        difference |= usize::from(
            left.get(index).copied().unwrap_or(0) ^ right.get(index).copied().unwrap_or(0),
        );
    }
    std::hint::black_box(difference) == 0
}

/// Forwards bytes as they arrive: the code prompt has no trailing newline.
fn forward(
    mut reader: impl AsyncRead + Unpin + Send + 'static,
    chunks: mpsc::Sender<Vec<u8>>,
) -> AbortHandle {
    tokio::spawn(async move {
        let mut buffer = [0u8; 4096];
        loop {
            match reader.read(&mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    if chunks.send(buffer[..read].to_vec()).await.is_err() {
                        break;
                    }
                }
            }
        }
    })
    .abort_handle()
}

/// Reports the first authorize link, then keeps draining so the CLI never blocks on a full pipe.
async fn find_link(mut chunks: mpsc::Receiver<Vec<u8>>, found: oneshot::Sender<String>) {
    let mut found = Some(found);
    let mut seen = Vec::new();
    while let Some(chunk) = chunks.recv().await {
        if found.is_none() {
            continue;
        }
        seen.extend_from_slice(&chunk);
        if let Some(link) = extract_link(&seen, false) {
            let _ = found.take().map(|found| found.send(link));
            seen = Vec::new();
        } else if seen.len() > SCAN_LIMIT {
            seen.drain(..seen.len() - LINK_MARKER.len());
        }
    }
    if let (Some(found), Some(link)) = (found, extract_link(&seen, true)) {
        let _ = found.send(link);
    }
}

/// From `https://` to the end of the token. A token touching the buffer end may still grow.
fn extract_link(seen: &[u8], complete: bool) -> Option<String> {
    let start = seen
        .windows(LINK_MARKER.len())
        .position(|window| window == LINK_MARKER)?;
    let length = seen[start..]
        .iter()
        .position(|byte| !(0x21..=0x7e).contains(byte));
    let end = match length {
        Some(length) => start + length,
        None if complete => seen.len(),
        None => return None,
    };
    String::from_utf8(seen[start..end].to_vec()).ok()
}

/// `loginExpiresAt` may be RFC 3339, epoch seconds or milliseconds, or a range of those;
/// a range reports its latest date. Anything else is unknown.
fn parse_login_end(status: &Value) -> Option<DateTime<Utc>> {
    fn parse(value: &Value) -> Option<DateTime<Utc>> {
        match value {
            Value::String(text) => DateTime::parse_from_rfc3339(text)
                .ok()
                .map(|at| at.with_timezone(&Utc))
                .or_else(|| text.trim().parse::<i64>().ok().and_then(epoch)),
            Value::Number(number) => number
                .as_i64()
                .or_else(|| number.as_f64().map(|float| float as i64))
                .and_then(epoch),
            Value::Object(map) => map.values().filter_map(parse).max(),
            Value::Array(items) => items.iter().filter_map(parse).max(),
            _ => None,
        }
    }
    fn epoch(value: i64) -> Option<DateTime<Utc>> {
        match value {
            ..=0 => None,
            100_000_000_000.. => DateTime::from_timestamp_millis(value),
            _ => DateTime::from_timestamp(value, 0),
        }
    }
    parse(status.get("loginExpiresAt")?)
}
