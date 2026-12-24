//! The built-in guide.
//!
//! Interface: `GuideScreen::new(session, window, cx)`, and
//! `GuideScreen::show(slug, window, cx)` that opens a page of
//! `oxabl_schema_docs`.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, SharedString, Window};

use crate::session::Session;

pub struct GuideScreen {
    _session: Entity<Session>,
    slug: SharedString,
}

impl GuideScreen {
    pub fn new(session: Entity<Session>, _: &mut Window, _: &mut Context<Self>) -> Self {
        GuideScreen {
            _session: session,
            slug: SharedString::default(),
        }
    }

    /// Opens a page. An unknown slug opens the first page.
    pub fn show(&mut self, slug: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.slug = SharedString::from(slug.to_string());
        cx.notify();
    }

    #[must_use]
    pub fn slug(&self) -> &str {
        &self.slug
    }
}

impl Render for GuideScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::placeholder("Guide", "Coming soon.", cx)
    }
}
