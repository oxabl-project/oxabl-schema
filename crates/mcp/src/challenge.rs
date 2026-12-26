//! The question whether the program at an address holds the token, asked without the token: the
//! server hashes a fresh nonce and its port with the token as the key.

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use crate::http::find_head_end;
use crate::server::PROVE_PATH;
use crate::token;

/// The longest time to connect, and to get the whole answer to a challenge.
pub const CONNECT_TIME: Duration = Duration::from_secs(3);

/// The most bytes of the answer to a challenge.
const PROOF_BYTES_MAX: usize = 4096;

/// Connects to `address`, and gives the connection when the server at its other end holds the
/// token. The proof counts for this connection only: another program can have the port later.
///
/// # Errors
///
/// The error of the socket, and [`ErrorKind::PermissionDenied`] for a program without the token.
pub fn connect(address: SocketAddr, host: &str, token: &str) -> std::io::Result<TcpStream> {
    let nonce = token::nonce()?;
    let mut stream = TcpStream::connect_timeout(&address, CONNECT_TIME)?;
    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(CONNECT_TIME))?;
    let request = format!(
        "POST {PROVE_PATH} HTTP/1.1\r\nHost: {host}\r\nContent-Type: text/plain\r\n\
         Content-Length: {}\r\n\r\n{nonce}",
        nonce.len()
    );
    stream.write_all(request.as_bytes())?;
    let answer = read_answer(&mut stream)?;
    let text = String::from_utf8_lossy(&answer);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or_default();
    if head.starts_with("HTTP/1.1 503 ") {
        return Err(std::io::Error::other("it has too many clients"));
    }
    let expected = token::proof(token, address.port(), &nonce);
    if head.starts_with("HTTP/1.1 200 ") && expected.as_deref() == Some(body) {
        return Ok(stream);
    }
    Err(ErrorKind::PermissionDenied.into())
}

/// Reads until the answer has a head and the characters of a proof, the server closes, or the
/// time or the limit is reached.
fn read_answer(stream: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let deadline = Instant::now() + CONNECT_TIME;
    let mut answer = Vec::new();
    let mut chunk = [0_u8; PROOF_BYTES_MAX];
    while answer.len() < PROOF_BYTES_MAX {
        let whole = find_head_end(&answer).map(|end| end + 4 + token::NONCE_CHARS);
        if whole.is_some_and(|whole| answer.len() >= whole) {
            break;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        stream.set_read_timeout(Some(left))?;
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(count) => answer.extend_from_slice(&chunk[..count]),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(answer)
}
