//! The changes of the working copy, or between two versions.
//!
//! Interface: `ChangesScreen::new(session, window, cx)`; the shell renders it in its
//! content area.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Window};

use crate::session::Session;

pub struct ChangesScreen {
    _session: Entity<Session>,
}

impl ChangesScreen {
    pub fn new(session: Entity<Session>, _: &mut Window, _: &mut Context<Self>) -> Self {
        ChangesScreen { _session: session }
    }
}

impl Render for ChangesScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::placeholder("Changes", "Coming soon.", cx)
    }
}
