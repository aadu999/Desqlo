//! RFC 6238 six-digit TOTP, in addition to the signed browser handshake.
//! Only the host creates the seed. Keep the replay ledger across restarts.
use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use std::io::{Read, Seek, Write};
use std::path::Path;
use subtle::ConstantTimeEq;

fn code(seed: &[u8; 20], step: u64) -> [u8; 6] {
    let mut mac = Hmac::<Sha1>::new_from_slice(seed).expect("20 byte HMAC key");
    mac.update(&step.to_be_bytes());
    let hash = mac.finalize().into_bytes();
    let offset = (hash[19] & 15) as usize;
    let n = u32::from_be_bytes(hash[offset..offset + 4].try_into().unwrap()) & 0x7fff_ffff;
    let mut out = [0; 6];
    out.copy_from_slice(format!("{:06}", n % 1_000_000).as_bytes());
    out
}

#[cfg(unix)]
pub(super) fn verify(path: &Path, seed: &[u8; 20], digits: &[u8], now: u64) -> Option<()> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    if digits.len() != 6 || !digits.iter().all(u8::is_ascii_digit) || now < 30 {
        return None;
    }
    let mut name = path.as_os_str().to_owned();
    name.push(".attempts");
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(name)
        .ok()?;
    let meta = file.metadata().ok()?;
    // SAFETY: geteuid takes no arguments and has no preconditions.
    if !meta.is_file()
        || meta.uid() != unsafe { libc::geteuid() }
        || meta.mode() & 0o077 != 0
        || meta.nlink() != 1
    {
        return None;
    }
    file.try_lock().ok()?;
    let mut record = [0u8; 16];
    match file.metadata().ok()?.len() {
        0 => {}
        16 => file.read_exact(&mut record).ok()?,
        _ => return None,
    }
    let last = u64::from_be_bytes(record[..8].try_into().ok()?);
    let next_attempt = u64::from_be_bytes(record[8..].try_into().ok()?);
    if now < next_attempt {
        return None;
    }
    // Permit the previous interval for codes entered close to a boundary.
    let step = now / 30;
    let mut accepted = None;
    for counter in [step - 1, step] {
        if bool::from(code(seed, counter).ct_eq(digits)) && counter > last {
            accepted = Some(counter);
        }
    }
    // Only signed attempts reach here. Rate limit across reconnects and restarts.
    record[..8].copy_from_slice(&accepted.unwrap_or(last).to_be_bytes());
    record[8..].copy_from_slice(&now.checked_add(10)?.to_be_bytes());
    file.rewind().ok()?;
    file.write_all(&record).ok()?;
    file.sync_data().ok()?;
    accepted.map(|_| ())
}

#[cfg(not(unix))]
pub(super) fn verify(_: &Path, _: &[u8; 20], _: &[u8], _: u64) -> Option<()> {
    None
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn rfc_vectors_and_persistent_replay_limit() {
        let seed = b"12345678901234567890";
        assert_eq!(code(seed, 1), *b"287082");
        assert_eq!(code(seed, 1111111109 / 30), *b"081804");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("browser");
        assert!(verify(&path, seed, b"000000", 45).is_none());
        assert!(verify(&path, seed, b"287082", 50).is_none());
        assert!(verify(&path, seed, b"287082", 59).is_some());
        assert!(verify(&path, seed, b"287082", 70).is_none());
        assert!(verify(&path, seed, b"287082", 59).is_none());
        assert!(verify(&path, seed, &code(seed, 3), 95).is_some());
    }
}
