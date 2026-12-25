//! The MCP server and its bridge as a client sees them: over sockets on the loopback address,
//! with an engine behind them and, where a test needs a database, the fake runtime. The test
//! program starts itself as the fake when its arguments name it.

mod bridge;
mod catalog;
mod common;
mod database;
mod folders;
mod http;
mod protocol;
mod tools;
mod unit;

#[test]
fn fake_avm() {
    common::serve_fake_when_asked();
}
