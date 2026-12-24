//! Theme, text size, the MCP server and connections.
//!
//! Interface: `SettingsScreen::new(session, window, cx)`; the shell renders it in its
//! content area.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Window};

use crate::session::Session;

pub struct SettingsScreen {
    _session: Entity<Session>,
}

impl SettingsScreen {
    pub fn new(session: Entity<Session>, _: &mut Window, _: &mut Context<Self>) -> Self {
        SettingsScreen { _session: session }
    }
}

impl Render for SettingsScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::placeholder("Settings", "Coming soon.", cx)
    }
}
