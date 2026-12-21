//! Password check. The scrambling matches `oskit_core::security::hash_password`.
use crate::{config::Config, console::Console};
use core::fmt::Write;
use sha2::{Digest, Sha256};
use uefi::runtime;

fn hex(bytes: &[u8], out: &mut [u8; 64]) {
    const H: &[u8; 16] = b"0123456789abcdef";
    for (i, b) in bytes.iter().enumerate().take(32) {
        out[i * 2] = H[(b >> 4) as usize];
        out[i * 2 + 1] = H[(b & 15) as usize];
    }
}

pub fn hash(salt: &str, password: &str, rounds: u64) -> [u8; 64] {
    let mut h = [0u8; 64];
    let mut s = Sha256::new();
    s.update(salt.as_bytes());
    s.update(password.as_bytes());
    hex(&s.finalize(), &mut h);
    for _ in 1..rounds {
        let mut s = Sha256::new();
        s.update(h);
        s.update(salt.as_bytes());
        s.update(password.as_bytes());
        hex(&s.finalize(), &mut h);
    }
    h
}

/// Waits using the clock (works with and without the firmware's boot services).
pub fn wait(seconds: u64) {
    let mut left = seconds;
    let mut last = runtime::get_time().map(|t| t.second()).ok();
    let mut spins: u64 = 0;
    while left > 0 {
        match runtime::get_time() {
            Ok(t) => {
                if Some(t.second()) != last {
                    last = Some(t.second());
                    left -= 1;
                }
            }
            Err(_) => {
                spins += 1;
                if spins > seconds * 200_000_000 {
                    return;
                }
            }
        }
        core::hint::spin_loop();
    }
}

fn read_password(out: &mut Console, buf: &mut [u8; 128]) -> usize {
    let mut len = 0;
    loop {
        match out.read_key() {
            '\n' => {
                out.put('\n');
                return len;
            }
            '\x08' if len > 0 => {
                len -= 1;
                out.put('\x08');
            }
            c if (' '..='~').contains(&c) && len < buf.len() => {
                buf[len] = c as u8;
                len += 1;
                out.put('*');
            }
            _ => {}
        }
    }
}

/// Asks until the right password is typed. After too many wrong tries people must wait.
pub fn require(out: &mut Console, cfg: &Config) {
    let settings = match (cfg.get("sec_salt"), cfg.get("sec_hash")) {
        (Some(salt), Some(want)) if want.len() == 64 && !salt.is_empty() => Some((salt, want)),
        _ => None,
    };
    let Some((salt, want)) = settings else {
        // A locked system without a usable password would lock everyone out forever;
        // the builder never writes this, so refuse to continue rather than open up.
        let _ = writeln!(out, "The password settings are damaged. Rebuild the system.");
        loop {
            core::hint::spin_loop();
        }
    };
    let rounds = cfg.num("sec_iter", 1000).clamp(1, 100_000);
    let (max, lock) = (cfg.num("sec_attempts", 3).max(1), cfg.num("sec_lock", 10));
    let mut tries = 0;
    loop {
        let _ = out.write_str("Password: ");
        let mut buf = [0u8; 128];
        let n = read_password(out, &mut buf);
        // Only printable characters are accepted while typing, so this is always text;
        // anything else counts as a wrong password.
        let given = core::str::from_utf8(&buf[..n]).ok().map(|typed| hash(salt, typed, rounds));
        buf.fill(0);
        let right = given.is_some_and(|g| g.iter().zip(want.as_bytes()).fold(0u8, |d, (a, b)| d | (a ^ b)) == 0);
        if right {
            out.log("OSKIT_UNLOCKED");
            return;
        }
        out.log("OSKIT_WRONG_PASSWORD");
        tries += 1;
        let _ = writeln!(out, "Wrong password.");
        if tries >= max {
            let _ = writeln!(out, "Too many wrong tries. Please wait {lock} seconds.");
            wait(lock);
            tries = 0;
        }
    }
}
