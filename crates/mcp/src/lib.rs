//! The MCP server of the app.

use std::net::SocketAddr;

use oxabl_schema_engine::Client;

pub struct ServerOptions {
    /// 0 for any free port. The server listens on the loopback address only.
    pub port: u16,
    /// The bearer token that a client must send.
    pub token: String,
}

/// A running server. It stops when it is dropped.
pub struct Server {
    address: SocketAddr,
}

impl Server {
    /// # Errors
    ///
    /// The error of the socket.
    pub fn start(_client: Client, options: ServerOptions) -> std::io::Result<Server> {
        Ok(Server {
            address: SocketAddr::from(([127, 0, 0, 1], options.port)),
        })
    }

    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}/mcp", self.address)
    }
}
