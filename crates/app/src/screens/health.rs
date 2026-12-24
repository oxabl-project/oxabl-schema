//! Findings, measurements and forecasts.
//!
//! Interface: `HealthScreen::new(session, window, cx)`; the shell renders it in its
//! content area.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Window};

use crate::session::Session;

pub struct HealthScreen {
    _session: Entity<Session>,
}

impl HealthScreen {
    pub fn new(session: Entity<Session>, _: &mut Window, _: &mut Context<Self>) -> Self {
        HealthScreen { _session: session }
    }
}

impl Render for HealthScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::placeholder("Health", "Coming soon.", cx)
    }
}
