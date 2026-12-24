//! The versions of the project.
//!
//! Interface: `VersionsScreen::new(session, window, cx)`; the shell renders it in its
//! content area.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Window};

use crate::session::Session;

pub struct VersionsScreen {
    _session: Entity<Session>,
}

impl VersionsScreen {
    pub fn new(session: Entity<Session>, _: &mut Window, _: &mut Context<Self>) -> Self {
        VersionsScreen { _session: session }
    }
}

impl Render for VersionsScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::placeholder("Versions", "Coming soon.", cx)
    }
}
