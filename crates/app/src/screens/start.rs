//! The first screen: open a project, make one, or pick a recent one.

use std::path::Path;

use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::*;
use gpui_kit::{Action, AnyElement, App, ElementId, Role, SharedString, Window, div};

use crate::actions::{NewFromDatabase, NewProject, OpenConnect, OpenProject};
use crate::theme::Look;
use crate::widgets::caption;

/// What the start screen asks the shell to do.
pub type OnRecent = std::rc::Rc<dyn Fn(String, &mut Window, &mut App)>;

struct Choice {
    id: &'static str,
    icon: IconName,
    label: &'static str,
    keys: &'static str,
    action: fn() -> Box<dyn Action>,
}

const CHOICES: [Choice; 4] = [
    Choice {
        id: "start-open",
        icon: IconName::FolderOpen,
        label: "Open",
        keys: "Control+O",
        action: || Box::new(OpenProject),
    },
    Choice {
        id: "start-new",
        icon: IconName::FilePlus,
        label: "New from .df",
        keys: "Control+N",
        action: || Box::new(NewProject),
    },
    Choice {
        id: "start-database",
        icon: IconName::Database,
        label: "New from database",
        keys: "",
        action: || Box::new(NewFromDatabase),
    },
    Choice {
        id: "start-connect",
        icon: IconName::Plug,
        label: "Connect",
        keys: "",
        action: || Box::new(OpenConnect),
    },
];

pub fn render(recent: &[String], on_recent: &OnRecent, cx: &App) -> AnyElement {
    let look = *Look::global(cx);
    let choices = div()
        .flex()
        .flex_wrap()
        .gap(look.grid(3))
        .children(CHOICES.iter().map(|c| choice(c, cx)));
    div()
        .id("start")
        .test_support()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .overflow_y_scroll()
        .child(
            div()
                .flex_none()
                .w_full()
                .max_w(look.grid(150))
                .px(look.grid(6))
                .pt(look.grid(24))
                .pb(look.grid(8))
                .flex()
                .flex_col()
                .gap(look.grid(8))
                .child(heading(cx))
                .child(choices)
                .when(!recent.is_empty(), |this| {
                    this.child(recent_list(recent, on_recent, cx))
                })
                .child(
                    div()
                        .text_xs()
                        .text_color(look.c(|p| p.text_faint))
                        .child("Or drop a .df or .oxs file here."),
                ),
        )
        .into_any_element()
}

fn heading(cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    div()
        .flex()
        .flex_col()
        .gap(look.grid(1))
        .child(
            div()
                .text_2xl()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child("oxabl-schema"),
        )
        .child(
            div()
                .text_sm()
                .text_color(look.c(|p| p.text_muted))
                .child("OpenEdge schemas, with versions."),
        )
}

fn recent_list(recent: &[String], on_recent: &OnRecent, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    div()
        .flex()
        .flex_col()
        .gap(look.grid(2))
        .child(caption("Recent", cx))
        .child(
            div()
                .id("recent")
                .test_support()
                .role(Role::List)
                .aria_label("Recent projects")
                .flex()
                .flex_col()
                .children(
                    recent
                        .iter()
                        .enumerate()
                        .map(|(index, path)| recent_row(index, path, on_recent.clone(), cx)),
                ),
        )
}

fn choice(choice: &Choice, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    let action = choice.action;
    div()
        .id(choice.id)
        .test_support()
        .role(Role::Button)
        .aria_label(choice.label)
        .when(!choice.keys.is_empty(), |this| {
            this.aria_keyshortcuts(choice.keys)
        })
        .focusable()
        .tab_stop(true)
        .w(look.grid(44))
        .p(look.grid(4))
        .flex()
        .flex_col()
        .gap(look.grid(3))
        .rounded(look.grid(2))
        .border_1()
        .border_color(look.c(|p| p.border))
        .bg(look.c(|p| p.raised))
        .cursor_pointer()
        .hover(|style| style.border_color(look.c(|p| p.border_strong)))
        .focus_visible(|style| style.border_color(look.c(|p| p.accent)))
        .child(
            Icon::new(choice.icon)
                .size(look.grid(5))
                .text_color(look.c(|p| p.accent)),
        )
        .child(
            div()
                .text_sm()
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .child(choice.label),
        )
        .on_click(move |_, window, cx| window.dispatch_action(action(), cx))
}

fn recent_row(index: usize, path: &str, on_recent: OnRecent, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    let name = Path::new(path)
        .file_stem()
        .map_or_else(|| path.to_string(), |s| s.to_string_lossy().into_owned());
    let owned = path.to_string();
    div()
        .id(ElementId::NamedInteger("recent".into(), index as u64))
        .test_support()
        .role(Role::ListItem)
        .aria_label(SharedString::from(name.clone()))
        .focusable()
        .tab_stop(true)
        .px(look.grid(3))
        .py(look.grid(2))
        .rounded(look.grid(1))
        .flex()
        .items_baseline()
        .gap(look.grid(3))
        .cursor_pointer()
        .hover(|style| style.bg(look.c(|p| p.hover)))
        .focus_visible(|style| style.bg(look.c(|p| p.hover)))
        .child(div().text_sm().flex_none().child(SharedString::from(name)))
        .child(
            div()
                .text_xs()
                .text_color(look.c(|p| p.text_faint))
                .truncate()
                .child(SharedString::from(path.to_string())),
        )
        .on_click(move |_, window, cx| on_recent(owned.clone(), window, cx))
}
