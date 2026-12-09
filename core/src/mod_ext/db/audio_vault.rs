//! Lightweight local AEAD encryption (`ChaCha20-Poly1305`) for temporary cached utterance audio.
//!
//! Files stored under `recordings/<conversation_id>/utt_<id>.vrcsa` cannot be opened directly as
//! playable WAV files outside VRCS; only the authenticated local VRCS process decrypts them in
//! memory for short-window playback confirmation and voiceprint re-extraction, and background
//! retention cleanup deletes them permanently after the user-configured retention period.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};

const VAULT_MAGIC: &[u8; 8] = b"VRCSA01\0";
const VAULT_AAD: &[u8] = b"vrcs-local-audio-v1";
const VAULT_KEY_FILENAME: &str = ".vault.key";
const KEY_LEN: usize = 32;

static KEY_CACHE: OnceLock<Mutex<HashMap<PathBuf, [u8; KEY_LEN]>>> = OnceLock::new();

pub(crate) fn is_sealed_audio_blob(bytes: &[u8]) -> bool {
    bytes.len() > VAULT_MAGIC.len() + NONCE_LEN && &bytes[..VAULT_MAGIC.len()] == VAULT_MAGIC
}

fn cache_key_for_dir(recordings_dir: &Path) -> PathBuf {
    std::fs::canonicalize(recordings_dir).unwrap_or_else(|_| recordings_dir.to_path_buf())
}

fn load_or_create_key(recordings_dir: &Path) -> io::Result<[u8; KEY_LEN]> {
    let dir_key = cache_key_for_dir(recordings_dir);
    let cache = KEY_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(cached) = guard.get(&dir_key)
    {
        return Ok(*cached);
    }

    std::fs::create_dir_all(recordings_dir)?;
    let key_path = recordings_dir.join(VAULT_KEY_FILENAME);
    let key = match std::fs::read(&key_path) {
        Ok(raw) if raw.len() == KEY_LEN => {
            let mut arr = [0u8; KEY_LEN];
            arr.copy_from_slice(&raw);
            arr
        }
        Ok(_) | Err(_) => {
            let rng = SystemRandom::new();
            let mut arr = [0u8; KEY_LEN];
            rng.fill(&mut arr)
                .map_err(|_| io::Error::other("Could not generate local audio vault key"))?;
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&key_path)
            {
                Ok(mut file) => {
                    use std::io::Write as _;
                    file.write_all(&arr)?;
                    let _ = file.sync_all();
                    arr
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                    let existing = std::fs::read(&key_path)?;
                    if existing.len() == KEY_LEN {
                        let mut existing_arr = [0u8; KEY_LEN];
                        existing_arr.copy_from_slice(&existing);
                        existing_arr
                    } else {
                        std::fs::write(&key_path, arr)?;
                        arr
                    }
                }
                Err(err) => return Err(err),
            }
        }
    };

    if let Ok(mut guard) = cache.lock() {
        guard.insert(cache_key_for_dir(recordings_dir), key);
        guard.insert(dir_key, key);
    }
    Ok(key)
}

fn load_existing_key(recordings_dir: &Path) -> io::Result<[u8; KEY_LEN]> {
    let dir_key = cache_key_for_dir(recordings_dir);
    let cache = KEY_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(cached) = guard.get(&dir_key)
    {
        return Ok(*cached);
    }
    let key_path = recordings_dir.join(VAULT_KEY_FILENAME);
    let raw = std::fs::read(&key_path)?;
    if raw.len() != KEY_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid local audio vault key length",
        ));
    }
    let mut arr = [0u8; KEY_LEN];
    arr.copy_from_slice(&raw);
    if let Ok(mut guard) = cache.lock() {
        guard.insert(dir_key, arr);
    }
    Ok(arr)
}

/// Encrypts PCM16 WAV bytes with ChaCha20-Poly1305 using the local recordings vault key.
pub(crate) fn seal_audio_bytes(
    recordings_dir: &Path,
    plaintext_wav: &[u8],
) -> io::Result<Vec<u8>> {
    let key_bytes = load_or_create_key(recordings_dir)?;
    let unbound = UnboundKey::new(&CHACHA20_POLY1305, &key_bytes)
        .map_err(|_| io::Error::other("Invalid ChaCha20-Poly1305 key"))?;
    let key = LessSafeKey::new(unbound);

    let rng = SystemRandom::new();
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rng.fill(&mut nonce_bytes)
        .map_err(|_| io::Error::other("Could not generate audio nonce"))?;
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);

    let mut in_out = plaintext_wav.to_vec();
    key.seal_in_place_append_tag(nonce, Aad::from(VAULT_AAD), &mut in_out)
        .map_err(|_| io::Error::other("Audio encryption failed"))?;

    let mut sealed = Vec::with_capacity(VAULT_MAGIC.len() + NONCE_LEN + in_out.len());
    sealed.extend_from_slice(VAULT_MAGIC);
    sealed.extend_from_slice(&nonce_bytes);
    sealed.extend_from_slice(&in_out);
    Ok(sealed)
}

/// Transparently decrypts `.vrcsa` sealed audio blobs back to WAV bytes, while keeping legacy
/// unencrypted `RIFF/WAVE` recordings readable until they expire.
pub(crate) fn open_audio_bytes(recordings_dir: &Path, disk_bytes: &[u8]) -> io::Result<Vec<u8>> {
    if is_sealed_audio_blob(disk_bytes) {
        let key_bytes = load_existing_key(recordings_dir)?;
        let unbound = UnboundKey::new(&CHACHA20_POLY1305, &key_bytes)
            .map_err(|_| io::Error::other("Invalid ChaCha20-Poly1305 key"))?;
        let key = LessSafeKey::new(unbound);

        let nonce_start = VAULT_MAGIC.len();
        let ct_start = nonce_start + NONCE_LEN;
        let mut nonce_bytes = [0u8; NONCE_LEN];
        nonce_bytes.copy_from_slice(&disk_bytes[nonce_start..ct_start]);
        let nonce = Nonce::assume_unique_for_key(nonce_bytes);

        let mut buf = disk_bytes[ct_start..].to_vec();
        let plaintext = key
            .open_in_place(nonce, Aad::from(VAULT_AAD), &mut buf)
            .map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Could not decrypt local audio cache",
                )
            })?;
        return Ok(plaintext.to_vec());
    }

    if disk_bytes.len() >= 12 && &disk_bytes[0..4] == b"RIFF" && &disk_bytes[8..12] == b"WAVE" {
        return Ok(disk_bytes.to_vec());
    }

    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "Unrecognized local audio recording format",
    ))
}

/// Reads an utterance recording from disk, auto-detecting the recordings vault root if not
/// explicitly passed (`recordings/<conv_id>/utt_<id>.vrcsa`).
pub(crate) fn read_decrypted_wav_bytes(
    recordings_dir: Option<&Path>,
    full_path: &Path,
) -> io::Result<Vec<u8>> {
    let raw = std::fs::read(full_path)?;
    let vault_dir = recordings_dir
        .map(Path::to_path_buf)
        .or_else(|| {
            full_path
                .parent()
                .and_then(Path::parent)
                .map(Path::to_path_buf)
        })
        .unwrap_or_else(|| PathBuf::from("."));
    open_audio_bytes(&vault_dir, &raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mod_ext::db::speakers::encode_pcm16_wav_bytes;

    #[test]
    fn seal_and_open_roundtrip_hides_wav_header_and_detects_tampering() {
        let dir = tempfile::tempdir().unwrap();
        let rec_dir = dir.path().join("recordings");
        let wav = encode_pcm16_wav_bytes(&[0.1, -0.2, 0.3, -0.4], 16_000);

        let sealed = seal_audio_bytes(&rec_dir, &wav).unwrap();
        assert!(is_sealed_audio_blob(&sealed));
        assert_ne!(&sealed[0..4], b"RIFF");
        assert!(!sealed.windows(4).any(|w| w == b"WAVE"));

        let opened = open_audio_bytes(&rec_dir, &sealed).unwrap();
        assert_eq!(opened, wav);

        // Legacy unencrypted WAV still opens transparently until retention deletes it
        let legacy = open_audio_bytes(&rec_dir, &wav).unwrap();
        assert_eq!(legacy, wav);

        // Tampered ciphertext is rejected
        let mut tampered = sealed.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0xFF;
        assert!(open_audio_bytes(&rec_dir, &tampered).is_err());
    }
}
