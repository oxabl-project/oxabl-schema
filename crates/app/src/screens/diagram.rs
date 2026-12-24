//! Tables and their relations.
//!
//! Interface: `DiagramScreen::new(session, window, cx)`; the shell renders it in its
//! content area.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Window};

use crate::session::Session;

pub struct DiagramScreen {
    _session: Entity<Session>,
}

impl DiagramScreen {
    pub fn new(session: Entity<Session>, _: &mut Window, _: &mut Context<Self>) -> Self {
        DiagramScreen { _session: session }
    }
}

impl Render for DiagramScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::placeholder("Diagram", "Coming soon.", cx)
    }
}
