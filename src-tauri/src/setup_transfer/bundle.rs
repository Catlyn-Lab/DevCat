//! The `.devcat` file: a zip of JSON and files, encrypted with a passphrase.
//!
//! ```text
//! magic   "DEVCATX1"                      8 bytes
//! kdf     m_cost (KiB), t_cost, p_cost    3 × u32 LE (Argon2id)
//! salt    16 bytes
//! nonce   24 bytes
//! body    XChaCha20-Poly1305(zip), the 48 header bytes as associated data
//! ```
//!
//! Everything is built and read in memory: no plaintext ever touches the disk.
use crate::error::{AppError, AppResult};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use std::collections::BTreeMap;
use std::io::{Read, Write};

const MAGIC: &[u8; 8] = b"DEVCATX1";
const HEADER: usize = 8 + 12 + 16 + 24;
/// Argon2id costs for new files: 64 MiB, 3 passes, 1 lane (about half a second).
const M_COST: u32 = 64 * 1024;
const T_COST: u32 = 3;
const P_COST: u32 = 1;
/// A file never asks for more than this to open (a damaged or hostile header can't make DevCat
/// allocate gigabytes).
const MAX_M_COST: u32 = 1024 * 1024;
const MAX_T_COST: u32 = 20;
/// The whole file, and everything in it once unpacked.
pub const MAX_FILE: u64 = 512 * 1024 * 1024;
pub const MIN_PASSPHRASE: usize = 8;

pub const WRONG: &str = "Wrong passphrase or damaged file";

fn key(passphrase: &str, salt: &[u8], m: u32, t: u32, p: u32) -> AppResult<[u8; 32]> {
    let params = argon2::Params::new(m, t, p, Some(32)).map_err(|e| AppError::msg(format!("Bad key settings in the file: {e}")))?;
    let mut out = [0u8; 32];
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
        .hash_password_into(passphrase.as_bytes(), salt, &mut out)
        .map_err(|e| AppError::msg(format!("Can't derive the key: {e}")))?;
    Ok(out)
}

/// Encrypt `plain` (the zip) with `passphrase`.
pub fn seal(passphrase: &str, plain: &[u8]) -> AppResult<Vec<u8>> {
    // tests check the format, not Argon2's cost (64 MiB × 3 is slow in a debug build)
    if cfg!(test) { seal_with(passphrase, plain, 64, 1) } else { seal_with(passphrase, plain, M_COST, T_COST) }
}

fn seal_with(passphrase: &str, plain: &[u8], m: u32, t: u32) -> AppResult<Vec<u8>> {
    if passphrase.chars().count() < MIN_PASSPHRASE {
        return Err(AppError::msg(format!("The passphrase needs at least {MIN_PASSPHRASE} characters")));
    }
    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 24];
    getrandom::fill(&mut salt).map_err(|e| AppError::msg(format!("No randomness: {e}")))?;
    getrandom::fill(&mut nonce).map_err(|e| AppError::msg(format!("No randomness: {e}")))?;
    let mut out = Vec::with_capacity(HEADER + plain.len() + 16);
    out.extend_from_slice(MAGIC);
    for v in [m, t, P_COST] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce);
    let k = key(passphrase, &salt, m, t, P_COST)?;
    let cipher = XChaCha20Poly1305::new((&k).into());
    let body = cipher
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: plain, aad: &out[..HEADER] })
        .map_err(|_| AppError::msg("Encryption failed"))?;
    out.extend_from_slice(&body);
    Ok(out)
}

/// Whether `bytes` look like a DevCat setup file at all (before asking for the passphrase).
pub fn looks_like(bytes: &[u8]) -> bool {
    bytes.len() > HEADER && &bytes[..8] == MAGIC
}

/// Decrypt a file made by [`seal`].
pub fn open(passphrase: &str, bytes: &[u8]) -> AppResult<Vec<u8>> {
    if !looks_like(bytes) {
        return Err(AppError::msg("This isn't a DevCat setup file"));
    }
    let u = |i: usize| u32::from_le_bytes(bytes[8 + i * 4..12 + i * 4].try_into().unwrap());
    let (m, t, p) = (u(0), u(1), u(2));
    if m > MAX_M_COST || t > MAX_T_COST || p != P_COST {
        return Err(AppError::msg(WRONG));
    }
    let salt = &bytes[20..36];
    let nonce = &bytes[36..60];
    let k = key(passphrase, salt, m, t, p).map_err(|_| AppError::msg(WRONG))?;
    XChaCha20Poly1305::new((&k).into())
        .decrypt(XNonce::from_slice(nonce), Payload { msg: &bytes[HEADER..], aad: &bytes[..HEADER] })
        .map_err(|_| AppError::msg(WRONG))
}

/// Zip `entries` (name → bytes).
pub fn zip(entries: &BTreeMap<String, Vec<u8>>) -> AppResult<Vec<u8>> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).large_file(true);
    for (name, data) in entries {
        w.start_file(name.as_str(), opts).map_err(|e| AppError::msg(format!("zip: {e}")))?;
        w.write_all(data)?;
    }
    Ok(w.finish().map_err(|e| AppError::msg(format!("zip: {e}")))?.into_inner())
}

/// Unzip, refusing more than [`MAX_FILE`] in all (a small file can unpack to a huge one).
pub fn unzip(bytes: &[u8]) -> AppResult<BTreeMap<String, Vec<u8>>> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| AppError::msg(WRONG))?;
    let mut out = BTreeMap::new();
    let mut total = 0u64;
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|_| AppError::msg(WRONG))?;
        if !f.is_file() {
            continue;
        }
        let name = f.name().map_err(|_| AppError::msg(WRONG))?.to_string();
        let mut data = Vec::new();
        (&mut f).take(MAX_FILE - total + 1).read_to_end(&mut data)?;
        total += data.len() as u64;
        if total > MAX_FILE {
            return Err(AppError::msg("The setup file unpacks to more than 512 MB"));
        }
        out.insert(name, data);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    // cheap costs: the format is what's tested, not Argon2
    fn seal_fast(p: &str, b: &[u8]) -> Vec<u8> {
        seal_with(p, b, 64, 1).unwrap()
    }

    #[test]
    fn round_trip_and_wrong_passphrase() {
        let sealed = seal_fast("correct horse", b"hello");
        assert!(looks_like(&sealed));
        assert_eq!(open("correct horse", &sealed).unwrap(), b"hello");
        assert_eq!(open("wrong horse!", &sealed).unwrap_err().to_string(), WRONG);
    }

    #[test]
    fn a_changed_byte_anywhere_is_refused() {
        let sealed = seal_fast("correct horse", b"hello world");
        for i in [9, 25, 40, HEADER + 2] {
            let mut bad = sealed.clone();
            bad[i] ^= 1;
            assert!(open("correct horse", &bad).is_err(), "byte {i}");
        }
        assert!(open("correct horse", b"not a devcat file at all, no no no no no no no no no").is_err());
    }

    #[test]
    fn short_passphrases_and_huge_costs_are_refused() {
        assert!(seal_with("short", b"x", 64, 1).is_err());
        let mut sealed = seal_fast("correct horse", b"x");
        sealed[8..12].copy_from_slice(&(MAX_M_COST + 1).to_le_bytes());
        assert_eq!(open("correct horse", &sealed).unwrap_err().to_string(), WRONG);
    }

    #[test]
    fn zip_round_trip() {
        let mut m = BTreeMap::new();
        m.insert("a.json".to_string(), b"{}".to_vec());
        m.insert("files/x".to_string(), vec![0u8; 5000]);
        assert_eq!(unzip(&zip(&m).unwrap()).unwrap(), m);
    }
}
