//! The versions of the project, newest first.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName as Icons;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogAction, DialogClose, DialogFooter};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, IconName, Sizable as _, WindowExt as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, FocusHandle, Focusable, Role, ScrollStrategy,
    SharedString, Subscription, UniformListScrollHandle, Window, div, uniform_list,
};
use oxabl_schema_api::{Command, Origin, Reply, StoreStats, VersionId, VersionInfo, VersionRef};

use crate::actions::{CellDown, CellEdit, CellFirst, CellLast, CellUp, GRID};
use crate::session::{Session, Show};
use crate::theme::Look;
use crate::widgets::format::{ago, bytes, now_ms, stamp};
use crate::widgets::version_pick::first_line;
use crate::widgets::{caption, count, quiet};

pub struct VersionsScreen {
    session: Entity<Session>,
    /// Newest first.
    versions: Rc<Vec<VersionInfo>>,
    stats: Option<StoreStats>,
    cursor: Option<usize>,
    loading: bool,
    failure: Option<String>,
    notice: Option<String>,
    revision: Option<u64>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for VersionsScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl VersionsScreen {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscriptions =
            vec![cx.observe_in(&session, window, |this, _, _, cx| this.session_changed(cx))];
        let mut screen = VersionsScreen {
            session,
            versions: Rc::new(Vec::new()),
            stats: None,
            cursor: None,
            loading: false,
            failure: None,
            notice: None,
            revision: None,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        };
        screen.session_changed(cx);
        screen
    }

    /// The versions in view, newest first.
    #[must_use]
    pub fn versions(&self) -> &[VersionInfo] {
        &self.versions
    }

    fn session_changed(&mut self, cx: &mut Context<Self>) {
        let revision = self.session.read(cx).project.as_ref().map(|p| p.revision);
        if revision == self.revision {
            return;
        }
        self.revision = revision;
        if revision.is_none() {
            self.versions = Rc::new(Vec::new());
            self.stats = None;
            self.cursor = None;
            cx.notify();
            return;
        }
        self.reload(cx);
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        let this = cx.entity().downgrade();
        let stats = this.clone();
        self.session.update(cx, |session, cx| {
            session.try_send(Command::Versions, cx, move |_, reply, cx| {
                this.update(cx, |screen, cx| screen.loaded(reply, cx)).ok();
            });
            session.try_send(Command::StoreStats, cx, move |_, reply, cx| {
                if let Ok(Reply::StoreStats(value)) = reply {
                    stats
                        .update(cx, |screen, cx| {
                            screen.stats = Some(value);
                            cx.notify();
                        })
                        .ok();
                }
            });
        });
    }

    fn loaded(&mut self, reply: Result<Reply, oxabl_schema_api::Failure>, cx: &mut Context<Self>) {
        self.loading = false;
        match reply {
            Ok(Reply::Versions(mut list)) => {
                list.reverse();
                let selected = self.selected().map(|v| v.id);
                self.versions = Rc::new(list);
                self.cursor = selected
                    .and_then(|id| self.versions.iter().position(|v| v.id == id))
                    .or((!self.versions.is_empty()).then_some(0));
                self.failure = None;
            }
            Ok(_) => {}
            Err(failure) => self.failure = Some(failure.message),
        }
        cx.notify();
    }

    fn selected(&self) -> Option<&VersionInfo> {
        self.versions.get(self.cursor?)
    }

    /// Selects the version with this number.
    pub fn select_version(&mut self, id: VersionId, cx: &mut Context<Self>) {
        if let Some(at) = self.versions.iter().position(|v| v.id == id) {
            self.select(at, cx);
        }
    }

    fn select(&mut self, at: usize, cx: &mut Context<Self>) {
        if at >= self.versions.len() {
            return;
        }
        self.cursor = Some(at);
        self.notice = None;
        self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.versions.is_empty() {
            return;
        }
        let last = self.versions.len() - 1;
        let next = self
            .cursor
            .map_or(0, |at| at.saturating_add_signed(delta).min(last));
        self.select(next, cx);
    }

    fn show(&mut self, show: Show, cx: &mut Context<Self>) {
        self.session
            .update(cx, |session, cx| session.show(show, cx));
    }

    /// Shows every object of the selected version.
    pub fn open_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(info) = self.selected() {
            let show = Show::Compare {
                from: VersionRef::Empty,
                to: VersionRef::Version(info.id),
            };
            self.show(show, cx);
        }
    }

    /// Compares the selected version with the one before it.
    pub fn compare_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(info) = self.selected() {
            let show = Show::Compare {
                from: info.parent.map_or(VersionRef::Empty, VersionRef::Version),
                to: VersionRef::Version(info.id),
            };
            self.show(show, cx);
        }
    }

    /// Opens the migration that leads to the selected version.
    pub fn migration_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(info) = self.selected() {
            self.show(Show::Migration(info.id), cx);
        }
    }

    fn tag(&mut self, version: VersionId, tag: String, cx: &mut Context<Self>) {
        self.session.update(cx, |session, cx| {
            session.send(Command::Tag { version, tag }, cx, |session, _, cx| {
                session.refresh(cx);
            });
        });
    }

    fn restore(&mut self, version: VersionId, cx: &mut Context<Self>) {
        self.session.update(cx, |session, cx| {
            session.send(Command::Restore { version }, cx, |session, _, cx| {
                session.refresh(cx);
            });
        });
        self.notice = Some(format!(
            "The working copy is now version {}. Ctrl Z brings your edits back.",
            version.0
        ));
        cx.notify();
    }

    fn export(&mut self, version: VersionId, window: &mut Window, cx: &mut Context<Self>) {
        let directory = std::env::current_dir().unwrap_or_default();
        let name = format!("schema-v{}.df", version.0);
        let path = cx.prompt_for_new_path(&directory, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = path.await else {
                return;
            };
            this.update(cx, |screen, cx| {
                screen.export_to(version, path.to_string_lossy().into_owned(), cx);
            })
            .ok();
        })
        .detach();
    }

    /// Writes a version as a `.df` file.
    pub fn export_to(&mut self, version: VersionId, path: String, cx: &mut Context<Self>) {
        let command = Command::ExportDf {
            version: VersionRef::Version(version),
            path: path.clone(),
        };
        let this = cx.entity().downgrade();
        self.session.update(cx, |session, cx| {
            session.send(command, cx, move |_, _, cx| {
                this.update(cx, |screen, cx| {
                    screen.notice = Some(format!("Saved {path}."));
                    cx.notify();
                })
                .ok();
            });
        });
    }
}

impl VersionsScreen {
    fn tag_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(version) = self.selected().map(|v| v.id) else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Such as release-12"));
        let first = Cell::new(true);
        let this = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) {
                input.focus_handle(cx).focus(window, cx);
            }
            let look = *Look::global(cx);
            let input_ok = input.clone();
            let this = this.clone();
            dialog
                .title(SharedString::from(format!("Tag version {}", version.0)))
                .w(look.grid(100))
                .child(Input::new(&input).id("tag-input").aria_label("Tag"))
                .footer(
                    DialogFooter::new()
                        .child(DialogClose::new().trigger(|b| b.label("Cancel").ghost()))
                        .child(
                            DialogAction::new().child(Button::new("tag-ok").label("Tag").primary()),
                        ),
                )
                .on_ok(move |_, _, cx| {
                    let tag = input_ok.read(cx).value().trim().to_string();
                    if tag.is_empty() {
                        return false;
                    }
                    this.update(cx, |screen, cx| screen.tag(version, tag, cx))
                        .ok();
                    true
                })
        });
    }

    fn restore_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(version) = self.selected().map(|v| v.id) else {
            return;
        };
        let this = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, cx| {
            let look = *Look::global(cx);
            let this = this.clone();
            dialog
                .title(SharedString::from(format!("Restore version {}?", version.0)))
                .w(look.grid(110))
                .child(
                    div()
                        .text_sm()
                        .child("The working copy becomes equal to this version. Edits you did not commit are replaced; Ctrl Z brings them back."),
                )
                .footer(
                    DialogFooter::new()
                        .child(DialogClose::new().trigger(|b| b.label("Cancel").ghost()))
                        .child(
                            DialogAction::new()
                                .child(Button::new("restore-ok").label("Restore").primary()),
                        ),
                )
                .on_ok(move |_, _, cx| {
                    this.update(cx, |screen, cx| screen.restore(version, cx)).ok();
                    true
                })
        });
    }
}

fn origin_words(origin: &Origin) -> Option<String> {
    match origin {
        Origin::Edit => None,
        Origin::File(path) => {
            let name = std::path::Path::new(path)
                .file_name()
                .map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
            Some(format!("from {name}"))
        }
        Origin::Database(name) => Some(format!("from database {name}")),
        Origin::Restore(id) => Some(format!("restored version {}", id.0)),
    }
}

/// How a row of the timeline shows.
#[derive(Clone, Copy)]
struct RowState {
    selected: bool,
    focused: bool,
    now_ms: i64,
}

fn shown_message(info: &VersionInfo) -> &str {
    let message = first_line(&info.message);
    if message.is_empty() {
        "No message"
    } else {
        message
    }
}

fn row_label(info: &VersionInfo) -> String {
    let tags = if info.tags.is_empty() {
        String::new()
    } else {
        format!(", tags {}", info.tags.join(" "))
    };
    format!(
        "Version {}, {}, {}, {} added, {} changed, {} removed{tags}",
        info.id.0,
        shown_message(info),
        stamp(info.created_ms),
        info.added,
        info.changed,
        info.removed,
    )
}

fn row_text(info: &VersionInfo, now_ms: i64, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    let mut meta = vec![info.author.clone(), ago(info.created_ms, now_ms)];
    meta.extend(origin_words(&info.origin));
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .gap(look.grid(2))
                .min_w_0()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .child(SharedString::from(shown_message(info).to_string())),
                )
                .children(info.tags.iter().map(|tag| tag_chip(tag, cx))),
        )
        .child(
            div()
                .truncate()
                .text_xs()
                .text_color(look.c(|p| p.text_muted))
                .child(SharedString::from(meta.join(" · "))),
        )
}

fn small_figure(text: String, width: Option<u16>, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    let mono = gpui_kit::component::ActiveTheme::theme(cx)
        .mono_font_family
        .clone();
    div()
        .flex_none()
        .when_some(width, |this, w| this.w(look.grid(w)).text_right())
        .text_xs()
        .font_family(mono)
        .text_color(look.c(|p| p.text_muted))
        .child(SharedString::from(text))
}

fn version_row(
    info: &VersionInfo,
    index: usize,
    state: RowState,
    cx: &App,
) -> impl IntoElement + StatefulInteractiveElement + use<> {
    let look = *Look::global(cx);
    let counts = format!("+{} ~{} −{}", info.added, info.changed, info.removed);
    div()
        .id(ElementId::NamedInteger("version".into(), index as u64))
        .test_support()
        .role(Role::ListItem)
        .aria_label(SharedString::from(row_label(info)))
        .aria_selected(state.selected)
        .tooltip({
            let message = info.message.clone();
            move |window, cx| Tooltip::new(message.clone()).build(window, cx)
        })
        .w_full()
        .h(look.grid(12))
        .min_w_0()
        .overflow_hidden()
        .px(look.grid(3))
        .flex()
        .items_center()
        .gap(look.grid(3))
        .rounded(look.grid(1))
        .cursor_pointer()
        .when(state.selected, |this| this.bg(look.c(|p| p.selection)))
        .when(state.selected && state.focused, |this| {
            this.border_1().border_color(look.c(|p| p.accent))
        })
        .when(!state.selected, |this| {
            this.hover(|s| s.bg(look.c(|p| p.hover)))
        })
        .child(
            div()
                .flex_none()
                .w(look.grid(12))
                .text_sm()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(SharedString::from(format!("v{}", info.id.0))),
        )
        .child(row_text(info, state.now_ms, cx))
        .when(info.has_migration, |this| {
            this.child(
                gpui_kit::component::Icon::new(Icons::ListChecks)
                    .size(look.grid(4))
                    .text_color(look.c(|p| p.text_muted)),
            )
        })
        .child(small_figure(counts, None, cx))
        .child(small_figure(bytes(info.layer_bytes), Some(16), cx))
}

fn tag_chip(tag: &str, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(look.grid(1))
        .px(look.grid(1))
        .rounded(look.grid(1))
        .border_1()
        .border_color(look.c(|p| p.accent))
        .text_xs()
        .text_color(look.c(|p| p.accent))
        .child(gpui_kit::component::Icon::new(Icons::Tag).size(look.grid(3)))
        .child(SharedString::from(tag.to_string()))
}

impl VersionsScreen {
    fn view_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let none = self.selected().is_none();
        let has_parent = self.selected().is_some_and(|v| v.parent.is_some());
        let button = |id: &'static str, label: &'static str| {
            Button::new(id).ghost().small().label(label).disabled(none)
        };
        div()
            .flex()
            .flex_wrap()
            .gap(look.grid(1))
            .child(
                button("version-open", "Open")
                    .icon(IconName::Eye)
                    .on_click(cx.listener(|this, _, _, cx| this.open_selected(cx))),
            )
            .child(
                button("version-compare", "Compare with the one before")
                    .icon(Icons::GitCompare)
                    .tooltip(if has_parent {
                        "Changes since the version before"
                    } else {
                        "Changes from an empty database"
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.compare_selected(cx))),
            )
            .child(
                button("version-migration", "Migration")
                    .icon(Icons::ListChecks)
                    .on_click(cx.listener(|this, _, _, cx| this.migration_selected(cx))),
            )
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let none = self.selected().is_none();
        let button = |id: &'static str, label: &'static str| {
            Button::new(id).ghost().small().label(label).disabled(none)
        };
        div()
            .id("version-actions")
            .test_support()
            .role(Role::Toolbar)
            .aria_label("Version")
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(look.grid(1))
            .px(look.grid(3))
            .py(look.grid(2))
            .border_b_1()
            .border_color(look.c(|p| p.border))
            .child(self.view_buttons(cx))
            .child(
                button("version-tag", "Tag")
                    .icon(Icons::Tag)
                    .on_click(cx.listener(|this, _, w, cx| this.tag_dialog(w, cx))),
            )
            .child(
                button("version-export", "Export .df")
                    .icon(Icons::Download)
                    .on_click(cx.listener(|this, _, w, cx| {
                        if let Some(id) = this.selected().map(|v| v.id) {
                            this.export(id, w, cx);
                        }
                    })),
            )
            .child(div().flex_1())
            .child(
                button("version-restore", "Restore")
                    .icon(IconName::Undo2)
                    .on_click(cx.listener(|this, _, w, cx| this.restore_dialog(w, cx))),
            )
    }

    fn stats(&self, cx: &App) -> AnyElement {
        let look = *Look::global(cx);
        let Some(stats) = &self.stats else {
            return div().into_any_element();
        };
        let full = stats.full_bytes.max(1);
        let ratio = stats.full_bytes / stats.file_bytes.max(1);
        let text = format!(
            "{} versions of {} objects take {} in the project file. As whole .df files they would take {}.",
            count(stats.versions),
            count(stats.objects),
            bytes(stats.file_bytes),
            bytes(stats.full_bytes)
        );
        let share = (stats.file_bytes.min(full) as f32 / full as f32).max(0.005);
        div()
            .id("store-stats")
            .test_support()
            .role(Role::Figure)
            .aria_label(SharedString::from(text.clone()))
            .flex_none()
            .flex()
            .flex_col()
            .gap(look.grid(1))
            .px(look.grid(4))
            .py(look.grid(3))
            .border_b_1()
            .border_color(look.c(|p| p.border))
            .child(
                div()
                    .flex()
                    .gap(look.grid(2))
                    .child(caption("Store", cx))
                    .when(ratio > 1, |this| {
                        this.child(caption(
                            format!("{}× smaller than .df files", count(ratio)),
                            cx,
                        ))
                    }),
            )
            .child(size_bar(
                share,
                look.c(|p| p.accent),
                format!("Project file {}", bytes(stats.file_bytes)),
                cx,
            ))
            .child(size_bar(
                1.0,
                look.c(|p| p.border_strong),
                format!("As .df files {}", bytes(stats.full_bytes)),
                cx,
            ))
            .into_any_element()
    }
}

fn size_bar(fill: f32, color: gpui_kit::Hsla, words: String, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    div()
        .flex()
        .items_center()
        .gap(look.grid(2))
        .text_xs()
        .child(
            div()
                .w(look.grid(28))
                .flex_none()
                .text_color(look.c(|p| p.text_muted))
                .child(SharedString::from(words)),
        )
        .child(
            div()
                .flex_1()
                .h(look.grid(2))
                .rounded(look.grid(1))
                .bg(look.c(|p| p.hover))
                .child(
                    div()
                        .h_full()
                        .rounded(look.grid(1))
                        .w(gpui_kit::relative(fill))
                        .bg(color),
                ),
        )
}

impl VersionsScreen {
    fn list(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let versions = self.versions.clone();
        let cursor = self.cursor;
        let focused = self.focus.contains_focused(window, cx);
        let now = now_ms();
        let this = cx.entity().downgrade();
        uniform_list("versions-list", versions.len(), move |range, _, cx| {
            range
                .map(|index| {
                    let this = this.clone();
                    let state = RowState {
                        selected: cursor == Some(index),
                        focused,
                        now_ms: now,
                    };
                    version_row(&versions[index], index, state, cx).on_click(
                        move |event, window, cx| {
                            let twice = event.click_count() > 1;
                            this.update(cx, |screen, cx| {
                                screen.select(index, cx);
                                window.focus(&screen.focus, cx);
                                if twice {
                                    screen.compare_selected(cx);
                                }
                            })
                            .ok();
                        },
                    )
                })
                .collect()
        })
        .track_scroll(&self.scroll)
        .flex_1()
        .p(look.grid(1))
    }
}

impl Render for VersionsScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let list = self.list(window, cx);
        let empty = match &self.failure {
            Some(failure) => Some(failure.clone()),
            None if self.versions.is_empty() && self.loading => Some("Loading…".to_string()),
            None if self.versions.is_empty() => {
                Some("No versions yet. Commit to make the first one.".to_string())
            }
            None => None,
        };
        div()
            .id("versions")
            .test_support()
            .size_full()
            .flex()
            .flex_col()
            .child(self.stats(cx))
            .child(self.toolbar(cx))
            .children(self.notice.clone().map(|text| {
                div()
                    .id("versions-notice")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(SharedString::from(text.clone()))
                    .px(look.grid(4))
                    .py(look.grid(2))
                    .text_sm()
                    .text_color(look.c(|p| p.text_muted))
                    .child(SharedString::from(text))
            }))
            .child(
                div()
                    .id("versions-timeline")
                    .test_support()
                    .key_context(GRID)
                    .track_focus(&self.focus)
                    .role(Role::List)
                    .aria_label("Versions")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .on_action(cx.listener(|this, _: &CellUp, _, cx| this.step(-1, cx)))
                    .on_action(cx.listener(|this, _: &CellDown, _, cx| this.step(1, cx)))
                    .on_action(cx.listener(|this, _: &CellFirst, _, cx| this.select(0, cx)))
                    .on_action(cx.listener(|this, _: &CellLast, _, cx| {
                        let last = this.versions.len().saturating_sub(1);
                        this.select(last, cx);
                    }))
                    .on_action(cx.listener(|this, _: &CellEdit, _, cx| this.compare_selected(cx)))
                    .children(empty.map(|text| quiet(text, cx)))
                    .child(list),
            )
    }
}
