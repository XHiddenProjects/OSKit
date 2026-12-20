//! Password scrambling shared by the builder, the Linux login script and the boot
//! program, plus a plain-language security check of a recipe.
use crate::recipe::{Kind, Recipe};
use sha2::{Digest, Sha256};

/// Rounds of scrambling. The same number is used by the login script and the boot
/// program, so it must not change without changing both.
pub const ITERATIONS: u32 = 1000;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
    }
    hex(&h.finalize())
}

/// `h0 = sha256(salt + password)`, then `h = sha256(h + salt + password)` for the remaining rounds.
pub fn hash_password(salt: &str, password: &str) -> String {
    let mut h = sha(&[salt, password]);
    for _ in 1..ITERATIONS {
        h = sha(&[&h, salt, password]);
    }
    h
}

/// 32 hex characters that differ on every call.
pub fn new_salt() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let local = 0u8;
    let stack = &local as *const u8 as usize;
    let mut extra = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = std::io::Read::read_exact(&mut f, &mut extra);
    }
    let seed = format!("{nanos}-{}-{stack}-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed), hex(&extra));
    sha(&[&seed])[..32].to_string()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Good,
    Note,
    Warning,
}

pub struct Finding {
    pub level: Level,
    pub text: String,
}

/// What is and is not protected, in plain words.
pub fn audit(r: &Recipe) -> Vec<Finding> {
    let mut v = Vec::new();
    let mut add = |level, text: &str| v.push(Finding { level, text: text.to_string() });
    let s = &r.security;
    match r.kind {
        Kind::Iso => {
            add(Level::Note, "An existing OS has its own security settings. Use them after installing it (accounts, updates, disk encryption).");
            return v;
        }
        Kind::Linux => {
            if s.password_required { add(Level::Good, "A password is needed to use the system."); }
            else { add(Level::Warning, "Anyone who starts the system gets a full administrator command line. Set a password."); }
            if s.hardened_kernel { add(Level::Good, "The kernel's extra protections are on."); } else { add(Level::Note, "Turn on the hardened kernel for extra protection against memory attacks."); }
            if s.hardened_settings { add(Level::Good, "Programs can see and do less (kernel addresses, debugging, SysRq and risky network features are restricted)."); } else { add(Level::Note, "Turn on hardened settings to restrict what programs can see and do."); }
            if s.limit_tools { add(Level::Good, "Tools such as wget, dd, mount and fdisk are removed after start-up."); }
            if s.serial_shell { add(Level::Note, "A shell is also offered on the serial port. Turn it off for computers other people can plug into."); }
            if r.linux.network { add(Level::Note, "The network is on. Turn it off if the system does not need the internet."); }
            if !r.linux.startup_script.trim().is_empty() { add(Level::Note, "The start-up script runs before the password is asked, with full rights."); }
        }
        Kind::Kernel => {
            if s.password_required { add(Level::Good, "A password is needed before the command line or the desktop is shown."); }
            else { add(Level::Warning, "Anyone who starts the system can use it. Set a password."); }
            if r.kernel.standalone { add(Level::Note, "Standalone mode: no firmware services stay available after start-up."); }
        }
    }
    if r.menu.enabled && !r.menu.entries.is_empty() {
        if s.lock_menu { add(Level::Good, "Choosing anything but the default boot menu entry needs the password."); }
        else if s.password_required { add(Level::Warning, "The boot menu is open: anyone can pick an entry that skips the password rules of the default one."); }
    }
    add(Level::Note, "The password only controls who can use the running system. It is not disk encryption: anyone who holds the USB stick or disk image can read its files.");
    add(Level::Note, "The boot program is not signed, so Secure Boot must be turned off on the computer that starts it.");
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashing_is_stable_salted_and_hex() {
        // Made up while the test runs: no fixed secret appears in the source.
        let (salt, other, pw) = (new_salt(), new_salt(), new_salt());
        let changed = format!("{pw}x");
        let a = hash_password(&salt, &pw);
        assert_eq!(a, hash_password(&salt, &pw));
        assert_ne!(a, hash_password(&other, &pw));
        assert_ne!(a, hash_password(&salt, &changed));
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|b| b.is_ascii_hexdigit()));
    }

    #[test]
    fn salts_differ() {
        assert_ne!(new_salt(), new_salt());
        assert_eq!(new_salt().len(), 32);
    }

    #[test]
    fn password_rules_and_validation() {
        let mut r = Recipe::default();
        assert!(r.set_password(&"x".repeat(3)).is_err());
        r.security.password_required = true;
        assert!(r.validate().is_err(), "needs a password first");
        let pw = format!("{}{}", new_salt(), new_salt());
        r.set_password(&pw).unwrap();
        r.validate().unwrap();
        assert!(!r.security.hash.contains(&pw));
        r.security.hash = "zz".into();
        assert!(r.validate().is_err());
    }
}
