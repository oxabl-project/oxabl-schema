//! The file where a server writes its address for the bridge. Of two servers of one person, the
//! first keeps the file, and the other one takes over when the first ends.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::http::POLL;
use crate::server::Shared;
use crate::{challenge, token};

/// How often a server looks whether the file names a server that runs.
const LOOK_TIME: Duration = Duration::from_secs(5);

/// Writes `url` to the file, unless another server that holds the token has it.
pub fn publish(path: &Path, url: &str, secret: &str) -> std::io::Result<()> {
    let written = token::read_address(path);
    if written.is_some_and(|written| written == url || answers(&written, secret)) {
        return Ok(());
    }
    token::write_address(path, url)
}

fn answers(url: &str, secret: &str) -> bool {
    let host = url
        .strip_prefix("http://")
        .and_then(|rest| rest.split('/').next());
    let Some(host) = host else {
        return false;
    };
    let numbers = host.replace("localhost:", "127.0.0.1:");
    numbers
        .parse::<SocketAddr>()
        .is_ok_and(|address| challenge::connect(address, host, secret).is_ok())
}

/// Starts the thread that publishes the address again when the server that has the file ends.
pub fn keep(shared: Arc<Shared>, path: PathBuf, url: String) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("mcp address".into())
        .spawn(move || {
            let mut looked = Instant::now();
            while !shared.stop.load(Ordering::Acquire) {
                std::thread::sleep(POLL);
                if looked.elapsed() >= LOOK_TIME {
                    // A file that cannot be written now is tried again at the next look.
                    publish(&path, &url, &shared.token()).ok();
                    looked = Instant::now();
                }
            }
        })
}
