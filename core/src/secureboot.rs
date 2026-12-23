//! Secure Boot signing. OSKit makes your own keys, signs the boot program with them, and puts the
//! public certificate on the disk so you can enrol it in the computer's firmware.
//!
//! Secure Boot only starts programs signed by a key the firmware trusts. OSKit cannot use
//! Microsoft's key, so a signed OSKit disk starts only on computers where you enrolled YOUR
//! certificate (firmware setup: Secure Boot > Key management / Enroll DB key) or where
//! Secure Boot is off. The private key never leaves this computer and is never put on a disk.
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;

static SIGNER: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Turns signing on for every image built from now on (None turns it off).
pub fn set_signing(dir: Option<PathBuf>) {
    *SIGNER.lock().unwrap() = dir;
}

pub fn signing_dir() -> Option<PathBuf> {
    SIGNER.lock().unwrap().clone()
}

pub fn has_keys(dir: &Path) -> bool {
    dir.join("db.key").exists() && dir.join("db.crt").exists()
}

fn run(cmd: &mut std::process::Command) -> Result<()> {
    let o = cmd.stdin(Stdio::null()).output().context("could not run the program")?;
    if !o.status.success() {
        bail!("{}", String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(())
}

/// Makes the signing key and certificate (replaces any old ones).
pub fn make_keys(dir: &Path, owner: &str) -> Result<()> {
    crate::toolchain::refresh_path();
    let ssl = crate::toolchain::on_path("openssl").ok_or_else(|| anyhow::anyhow!("The free OpenSSL program is needed to make keys. Install it with your package manager."))?;
    std::fs::create_dir_all(dir)?;
    let owner: String = owner.chars().filter(|c| c.is_alphanumeric() || *c == ' ').take(40).collect();
    let owner = if owner.trim().is_empty() { "OSKit".to_string() } else { owner };
    let key = dir.join("db.key");
    let crt = dir.join("db.crt");
    run(crate::quiet::command(ssl.to_str().unwrap_or("openssl")).args(["req", "-new", "-x509", "-newkey", "rsa:3072", "-sha256", "-days", "3650", "-nodes", "-subj", &format!("/CN={owner} OSKit Secure Boot key/")]).arg("-keyout").arg(&key).arg("-out").arg(&crt))?;
    run(crate::quiet::command(ssl.to_str().unwrap_or("openssl")).args(["x509", "-in"]).arg(&crt).args(["-outform", "DER", "-out"]).arg(dir.join("db.cer")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn certificate(dir: &Path) -> Result<Vec<u8>> {
    Ok(std::fs::read(dir.join("db.cer"))?)
}

pub fn signer_available() -> Option<&'static str> {
    crate::toolchain::refresh_path();
    if crate::toolchain::on_path("sbsign").is_some() {
        Some("sbsign")
    } else if crate::toolchain::on_path("osslsigncode").is_some() {
        Some("osslsigncode")
    } else {
        None
    }
}

/// Signs a boot program (UEFI .efi file) with the key in `dir`.
pub fn sign(dir: &Path, efi: &[u8]) -> Result<Vec<u8>> {
    let tool = signer_available().ok_or_else(|| anyhow::anyhow!("A signing program is needed: install \"sbsigntool\" or \"osslsigncode\" with your package manager."))?;
    let tmp = std::env::temp_dir().join(format!("oskit-sign-{}", crate::relay::random_token()));
    std::fs::create_dir_all(&tmp)?;
    let (i, o) = (tmp.join("in.efi"), tmp.join("out.efi"));
    std::fs::write(&i, efi)?;
    let (key, crt) = (dir.join("db.key"), dir.join("db.crt"));
    let p = crate::toolchain::on_path(tool).unwrap();
    let r = if tool == "sbsign" {
        run(crate::quiet::command(p.to_str().unwrap_or(tool)).arg("--key").arg(&key).arg("--cert").arg(&crt).arg("--output").arg(&o).arg(&i))
    } else {
        run(crate::quiet::command(p.to_str().unwrap_or(tool)).arg("sign").arg("-certs").arg(&crt).arg("-key").arg(&key).arg("-in").arg(&i).arg("-out").arg(&o))
    };
    let out = r.and_then(|_| Ok(std::fs::read(&o)?));
    let _ = std::fs::remove_dir_all(&tmp);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_are_made_and_the_boot_program_is_signed() {
        if signer_available().is_none() || crate::toolchain::on_path("openssl").is_none() {
            return;
        }
        let d = std::env::temp_dir().join("oskit-sb-test");
        let _ = std::fs::remove_dir_all(&d);
        make_keys(&d, "Test").unwrap();
        assert!(has_keys(&d) && !certificate(&d).unwrap().is_empty());
        let efi = include_bytes!("../../assets/bootx64.efi");
        let s = sign(&d, efi).unwrap();
        assert!(s.len() > efi.len() && &s[..2] == b"MZ");
    }
}
