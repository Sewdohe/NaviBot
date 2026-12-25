//! Password login and sessions. Sessions live in memory, so restarting the panel
//! or changing any of its settings signs everyone out.

use argon2::password_hash::{phc::PasswordHash, PasswordHasher, PasswordVerifier};
use argon2::Argon2;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const SESSION_LIFETIME: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const MAX_SESSIONS: usize = 100;
/// Wrong guesses allowed in a row before logins are paused.
const FREE_ATTEMPTS: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(30);

pub struct Auth {
    hash: String,
    sessions: Mutex<HashMap<String, Instant>>,
    failures: Mutex<Failures>,
    /// Hashing is slow on purpose, so only one login is checked at a time.
    checking: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct Failures {
    count: u32,
    last: Option<Instant>,
}

pub enum Login {
    Ok(String),
    WrongPassword,
    /// Too many wrong guesses; try again in this many seconds
    Locked(u64),
}

pub fn hash_password(password: &str) -> Result<String, String> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| e.to_string())
}

fn verify(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash)
        .is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
}

fn new_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the OS has no randomness source");
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

impl Auth {
    pub fn new(hash: String) -> Self {
        Self { hash, sessions: Default::default(), failures: Default::default(), checking: Default::default() }
    }

    fn locked_for(&self) -> Option<u64> {
        let failures = self.failures.lock().unwrap();
        let waited = failures.last?.elapsed();
        (failures.count >= FREE_ATTEMPTS && waited < LOCKOUT).then(|| (LOCKOUT - waited).as_secs() + 1)
    }

    // The limit is shared by everyone rather than per IP: behind a reverse proxy
    // all visitors have the same address, and forwarded headers can be faked.
    pub async fn login(&self, password: String) -> Login {
        let _one_at_a_time = self.checking.lock().await;
        if let Some(secs) = self.locked_for() {
            return Login::Locked(secs);
        }
        let hash = self.hash.clone();
        let ok = tokio::task::spawn_blocking(move || verify(&password, &hash)).await.unwrap_or(false);

        let mut failures = self.failures.lock().unwrap();
        if !ok {
            failures.count += 1;
            failures.last = Some(Instant::now());
            return Login::WrongPassword;
        }
        *failures = Failures::default();

        let token = new_token();
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|_, started| started.elapsed() < SESSION_LIFETIME);
        if sessions.len() >= MAX_SESSIONS {
            sessions.clear();
        }
        sessions.insert(token.clone(), Instant::now());
        Login::Ok(token)
    }

    pub fn check(&self, token: &str) -> bool {
        self.sessions.lock().unwrap().get(token).is_some_and(|t| t.elapsed() < SESSION_LIFETIME)
    }

    pub fn logout(&self, token: &str) {
        self.sessions.lock().unwrap().remove(token);
    }
}
