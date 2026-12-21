//! The Sign-in passphrase guard, owned once by the server and shared by every provider's
//! sign-in: availability (the secret file exists), constant-time compare and one lengthening
//! lockout. The passphrase is never logged.
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const WRONG_PASSPHRASES_BEFORE_LOCKOUT: u32 = 5;

/// Why the guard turned a request down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denied {
    Unavailable,
    BadPassphrase,
    /// Whole seconds until the lockout ends.
    RateLimited(u64),
}

#[derive(Default)]
struct Limiter {
    wrong: u32,
    lockouts: u32,
    locked_until: Option<Instant>,
}

pub struct PassphraseGuard {
    file: PathBuf,
    lockout_base: Duration,
    lockout_max: Duration,
    limiter: Mutex<Limiter>,
}

impl PassphraseGuard {
    pub fn new(file: PathBuf, lockout_base: Duration, lockout_max: Duration) -> Arc<Self> {
        Arc::new(Self {
            file,
            lockout_base,
            lockout_max,
            limiter: Mutex::default(),
        })
    }

    async fn read(&self) -> Option<String> {
        let text = tokio::fs::read_to_string(&self.file).await.ok()?;
        let text = text.trim_end_matches(['\n', '\r']);
        (!text.is_empty()).then(|| text.to_owned())
    }

    /// Whether a passphrase is configured.
    pub async fn available(&self) -> bool {
        self.read().await.is_some()
    }

    /// Order: unavailable, lockout, constant-time compare.
    pub async fn authenticate(&self, given: &str) -> Result<(), Denied> {
        let expected = self.read().await.ok_or(Denied::Unavailable)?;
        let mut limiter = self.limiter.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(until) = limiter.locked_until {
            let now = Instant::now();
            if until > now {
                let remaining = until - now;
                return Err(Denied::RateLimited(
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
            let delay = self
                .lockout_base
                .saturating_mul(1u32 << limiter.lockouts.min(16))
                .min(self.lockout_max);
            limiter.locked_until = Some(Instant::now() + delay);
            limiter.lockouts += 1;
            limiter.wrong = 0;
            tracing::warn!("Sign-in locked after repeated wrong passphrases");
        }
        Err(Denied::BadPassphrase)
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
