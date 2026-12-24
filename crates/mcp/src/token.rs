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
    file.write_all(token.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temporary, path)?;
    Ok(token)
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
