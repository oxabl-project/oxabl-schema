//! The secret that a client sends to use the server.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The characters of a token: 32 random bytes in hexadecimal.
pub const TOKEN_CHARS: usize = 64;

const RANDOM_BYTES: usize = TOKEN_CHARS / 2;
const FILE_BYTES_MAX: u64 = 1024;

/// A new token from the randomness of the operating system.
///
/// # Errors
///
/// When the operating system gives no randomness.
pub fn generate() -> std::io::Result<String> {
    let mut bytes = [0_u8; RANDOM_BYTES];
    getrandom::fill(&mut bytes).map_err(|error| std::io::Error::other(error.to_string()))?;
    let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(token.len(), TOKEN_CHARS);
    Ok(token)
}

/// Where the token of this person is kept.
#[must_use]
pub fn default_path() -> Option<PathBuf> {
    let from = |name: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(windows) {
        from("APPDATA")
    } else {
        from("XDG_CONFIG_HOME").or_else(|| from("HOME").map(|home| home.join(".config")))
    };
    base.map(|base| base.join("oxabl-schema").join("mcp-token"))
}

/// The kept token, or a new one that is then kept.
///
/// # Errors
///
/// When the file cannot be read or written.
pub fn load_or_create(path: &Path) -> std::io::Result<String> {
    match std::fs::File::open(path) {
        Ok(file) => {
            let mut text = String::new();
            file.take(FILE_BYTES_MAX).read_to_string(&mut text)?;
            let token = text.trim();
            if is_valid(token) {
                return Ok(token.to_string());
            }
            renew(path)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => renew(path),
        Err(error) => Err(error),
    }
}

/// Makes and keeps a new token. Clients with the old one are refused.
///
/// # Errors
///
/// When the file cannot be written.
pub fn renew(path: &Path) -> std::io::Result<String> {
    let token = generate()?;
    write_private(path, token.as_bytes())?;
    Ok(token)
}

/// Writes a file that only this person can read, in place of the one there.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".new");
    let temporary = PathBuf::from(temporary);
    if temporary.exists() {
        std::fs::remove_file(&temporary)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temporary, path)
}

/// Where a running server writes its address: beside the token.
#[must_use]
pub fn address_path(token_path: &Path) -> PathBuf {
    token_path.with_file_name("mcp-address")
}

/// The characters of a nonce of a challenge, and of its proof.
pub const NONCE_CHARS: usize = 64;

/// A new nonce for a challenge.
///
/// # Errors
///
/// When the operating system gives no randomness.
pub fn nonce() -> std::io::Result<String> {
    generate()
}

/// What the server on `port` that holds `token` answers to the challenge `nonce`: the keyed
/// BLAKE3 hash of the port and the nonce, with the token as the key. `None` for a token or a
/// nonce that is not valid.
#[must_use]
pub fn proof(token: &str, port: u16, nonce: &str) -> Option<String> {
    if !is_valid(token) || !is_valid(nonce) {
        return None;
    }
    let mut key = [0_u8; 32];
    for (at, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(token.get(at * 2..at * 2 + 2)?, 16).ok()?;
    }
    let message = format!("oxabl-schema prove {port} {}", nonce.to_ascii_lowercase());
    Some(
        blake3::keyed_hash(&key, message.as_bytes())
            .to_hex()
            .to_string(),
    )
}

/// Writes the address of a running server, readable by this person only.
///
/// # Errors
///
/// When the file cannot be written.
pub fn write_address(path: &Path, url: &str) -> std::io::Result<()> {
    write_private(path, url.as_bytes())
}

/// The address that a running server wrote, if it is a loopback HTTP address.
#[must_use]
pub fn read_address(path: &Path) -> Option<String> {
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(FILE_BYTES_MAX)
        .read_to_string(&mut text)
        .ok()?;
    let url = text.trim();
    let loopback = ["http://127.0.0.1:", "http://localhost:", "http://[::1]:"]
        .iter()
        .any(|start| url.starts_with(start));
    loopback.then(|| url.to_string())
}

/// Removes the address file when it still holds `url`.
pub fn remove_address(path: &Path, url: &str) {
    if read_address(path).as_deref() == Some(url) {
        std::fs::remove_file(path).ok();
    }
}

#[must_use]
pub fn is_valid(token: &str) -> bool {
    token.len() == TOKEN_CHARS && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Compares in a time that depends on the length of `expected` only.
#[must_use]
pub(crate) fn same(given: &str, expected: &str) -> bool {
    let given = given.as_bytes();
    let expected = expected.as_bytes();
    assert!(!expected.is_empty());
    let mut difference = u8::from(given.len() != expected.len());
    for (index, byte) in expected.iter().enumerate() {
        let other = given.get(index).copied().unwrap_or(!byte);
        difference |= byte ^ other;
    }
    difference == 0
}
