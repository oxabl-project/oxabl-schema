//! The screens of the window.
//!
//! Each screen is an entity made by `new(session, window, cx)` that renders
//! in the content area of the [`crate::Shell`]. The shell makes a screen when
//! the person first opens it and keeps it after that.

pub mod changes;
pub mod connect;
pub mod data;
pub mod diagram;
pub mod guide;
pub mod health;
pub mod migration;
pub mod report;
pub mod schema;
pub mod settings;
pub mod start;
pub mod versions;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::{App, SharedString, div};

use crate::theme::Look;

/// A place on the navigation rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Screen {
    Schema,
    Changes,
    Versions,
    Migration,
    Diagram,
    Data,
    Health,
    Guide,
    Settings,
}

impl Screen {
    pub const ALL: [Screen; 9] = [
        Screen::Schema,
        Screen::Changes,
        Screen::Versions,
        Screen::Migration,
        Screen::Diagram,
        Screen::Data,
        Screen::Health,
        Screen::Guide,
        Screen::Settings,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Screen::Schema => "Schema",
            Screen::Changes => "Changes",
            Screen::Versions => "Versions",
            Screen::Migration => "Migration",
            Screen::Diagram => "Diagram",
            Screen::Data => "Data",
            Screen::Health => "Health",
            Screen::Guide => "Guide",
            Screen::Settings => "Settings",
        }
    }

    #[must_use]
    pub fn icon(self) -> IconName {
        match self {
            Screen::Schema => IconName::Table,
            Screen::Changes => IconName::GitCompare,
            Screen::Versions => IconName::Clock,
            Screen::Migration => IconName::ListChecks,
            Screen::Diagram => IconName::Waypoints,
            Screen::Data => IconName::Rows3,
            Screen::Health => IconName::HeartPulse,
            Screen::Guide => IconName::BookOpen,
            Screen::Settings => IconName::Settings,
        }
    }

    /// The page of the guide about the screen.
    #[must_use]
    pub fn guide(self) -> &'static str {
        match self {
            Screen::Schema => "edit",
            Screen::Changes => "compare",
            Screen::Versions => "versions",
            Screen::Migration => "migrations",
            Screen::Diagram => "diagram",
            Screen::Data => "data",
            Screen::Health => "health",
            Screen::Guide => "quick-start",
            Screen::Settings => "settings",
        }
    }

    /// Whether the screen shows nothing without an open project.
    #[must_use]
    pub fn needs_project(self) -> bool {
        !matches!(self, Screen::Guide | Screen::Settings)
    }
}

/// The body of a screen that is not built yet.
pub fn placeholder(title: &'static str, text: &'static str, cx: &App) -> impl IntoElement {
    let look = Look::global(cx);
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(look.grid(2))
        .child(
            div()
                .text_lg()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(SharedString::from(title)),
        )
        .child(
            div()
                .text_sm()
                .text_color(look.c(|p| p.text_muted))
                .child(SharedString::from(text)),
        )
}
