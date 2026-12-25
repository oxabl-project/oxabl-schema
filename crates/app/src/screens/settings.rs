//! Settings: the look, the MCP server for assistants, and the connections.
//!
//! Interface: `SettingsScreen::new(session, window, cx)`.

use std::collections::HashSet;
use std::path::Path;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogAction, DialogClose, DialogFooter};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable as _, IconName, Sizable as _, WindowExt as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    Action, AnyElement, App, ClipboardItem, Context, ElementId, Entity, PathPromptOptions, Role,
    SharedString, Subscription, Window, div,
};
use oxabl_schema_api::{Access, Connection, ConnectionState};
use oxabl_schema_mcp::Permissions;

use crate::actions::{UseDark, UseLight, UseSystem, ZoomIn, ZoomOut, ZoomReset};
use crate::mcp::Mcp;
use crate::screens::connect;
use crate::session::{Session, failure_parts};
use crate::settings::{FOLDER_CHARS_MAX, FOLDERS_MAX, Prefs, Settings};
use crate::theme::{self, Appearance, Contrast, Look};
use crate::widgets::{caption, icon_button, quiet};

pub struct SettingsScreen {
    session: Entity<Session>,
    /// Whether the token shows in clear.
    reveal: bool,
    folder_input: Entity<InputState>,
    /// The allowed folders that are not there, found off the window's thread.
    gone: HashSet<String>,
    folder_notice: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsScreen {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mcp = session.read(cx).mcp.clone();
        let folder_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Or type a folder path")
                .validate(|text, _| text.chars().count() <= FOLDER_CHARS_MAX)
        });
        let subscriptions = vec![
            cx.observe(&session, |_, _, cx| cx.notify()),
            cx.observe(&mcp, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &folder_input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.add_typed_folder(window, cx),
                    _ => {}
                },
            ),
        ];
        session.update(cx, |s, cx| s.load_connections(cx));
        let mut screen = SettingsScreen {
            session,
            reveal: false,
            folder_input,
            gone: HashSet::new(),
            folder_notice: None,
            _subscriptions: subscriptions,
        };
        screen.find_gone(cx);
        screen
    }

    fn mcp(&self, cx: &App) -> Entity<Mcp> {
        self.session.read(cx).mcp.clone()
    }

    fn set_server(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mcp = self.mcp(cx);
        if !on && !mcp.read(cx).busy.is_empty() {
            crate::screens::migration::ask_during_apply(
                window,
                cx,
                "Turn off while an assistant changes a database?",
                "Turn off",
                move |cx: &mut App| {
                    Prefs::update(cx, |s| s.mcp = false);
                    mcp.update(cx, |mcp, cx| {
                        mcp.stop_running(cx);
                        mcp.stop(cx);
                    });
                },
            );
            return;
        }
        let permissions = allowed(cx);
        let token_path = Prefs::token_path(cx);
        Prefs::update(cx, |s| s.mcp = on);
        mcp.update(cx, |mcp, cx| {
            if on {
                mcp.start(permissions, token_path.clone(), cx);
            } else {
                mcp.stop(cx);
            }
        });
    }

    fn ask_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mcp = self.mcp(cx);
        crate::screens::migration::ask_during_apply(
            window,
            cx,
            "Stop what the assistant runs?",
            "Stop",
            move |cx: &mut App| mcp.update(cx, |mcp, cx| mcp.stop_running(cx)),
        );
    }

    /// Looks for the allowed folders that are gone, off the window's thread.
    fn find_gone(&mut self, cx: &mut Context<Self>) {
        let folders = Prefs::get(cx).mcp_folders.clone();
        let task = cx.background_spawn(async move {
            folders
                .into_iter()
                .filter(|folder| !Path::new(folder).is_dir())
                .collect::<HashSet<String>>()
        });
        cx.spawn(async move |this, cx| {
            let gone = task.await;
            this.update(cx, |this, cx| {
                this.gone = gone;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn folders_changed(&mut self, cx: &mut Context<Self>) {
        let folders = crate::mcp::folders_of(Prefs::get(cx));
        self.mcp(cx)
            .update(cx, |mcp, cx| mcp.set_folders(folders, cx));
        self.find_gone(cx);
        cx.notify();
    }

    /// Allows a folder for assistants, or says why not.
    pub fn allow_folder(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let text = text.trim();
        self.folder_notice = folder_problem(text, Prefs::get(cx));
        if self.folder_notice.is_none() {
            Prefs::update(cx, |s| {
                s.allow_folder(text);
            });
            self.folders_changed(cx);
        }
        cx.notify();
        self.folder_notice.is_none()
    }

    fn add_typed_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.folder_input.read(cx).value().to_string();
        if text.trim().is_empty() {
            return;
        }
        if self.allow_folder(&text, cx) {
            self.folder_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    fn browse_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Allow".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |this, cx| {
                this.allow_folder(&path.to_string_lossy(), cx);
            })
            .ok();
        })
        .detach();
    }

    fn remove_folder(&mut self, folder: &str, cx: &mut Context<Self>) {
        self.folder_notice = None;
        Prefs::update(cx, |s| s.mcp_folders.retain(|kept| kept != folder));
        self.folders_changed(cx);
    }

    fn set_switch(&mut self, set: fn(&mut Permissions, bool), on: bool, cx: &mut Context<Self>) {
        let mut permissions = allowed(cx);
        set(&mut permissions, on);
        Prefs::update(cx, |s| s.mcp_allow = permissions.to_string());
        self.mcp(cx)
            .update(cx, |mcp, cx| mcp.set_permissions(permissions, cx));
    }
}

/// A switch of the server: its id, title, text, state and setter.
type SwitchRow = (
    &'static str,
    &'static str,
    &'static str,
    bool,
    fn(&mut Permissions, bool),
);

fn folder_problem(text: &str, settings: &Settings) -> Option<String> {
    if text.chars().count() > FOLDER_CHARS_MAX {
        return Some("That path is too long.".into());
    }
    if !Path::new(text).is_absolute() {
        return Some("Give the whole path of the folder.".into());
    }
    if settings.mcp_folders.iter().any(|kept| kept == text) {
        return Some("That folder is allowed already.".into());
    }
    if settings.mcp_folders.len() >= FOLDERS_MAX {
        return Some(format!("You can allow {FOLDERS_MAX} folders."));
    }
    None
}

/// What the window says while assistants change a database.
fn busy_text(busy: &[&str]) -> Option<String> {
    let what = |tool: &&str| match *tool {
        "apply_migration" => "applies a migration",
        "end_apply" => "ends an apply",
        _ => "runs an ABL program",
    };
    let first = busy.first().map(what)?;
    Some(match busy.len() {
        1 => format!("An assistant {first}."),
        count => format!("Assistants run {count} commands in a database."),
    })
}

/// The switches that the person turned on, from the settings.
#[must_use]
pub fn allowed(cx: &App) -> Permissions {
    Permissions::parse(&Prefs::get(cx).mcp_allow).unwrap_or_default()
}

fn ask_remove(name: String, session: Entity<Session>, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _, cx| {
        let look = *Look::global(cx);
        let (name, session) = (name.clone(), session.clone());
        let text = format!("Remove the connection {name}? Its command and folders are forgotten.");
        dialog
            .title(SharedString::from(format!("Remove {name}?")))
            .w(look.grid(110))
            .child(
                div()
                    .id("connection-remove-text")
                    .test_support()
                    .aria_label(SharedString::from(text.clone()))
                    .text_sm()
                    .child(SharedString::from(text)),
            )
            .footer(
                DialogFooter::new()
                    .child(DialogClose::new().trigger(|b| b.label("Keep it").ghost()))
                    .child(
                        DialogAction::new().child(
                            Button::new("connection-remove-ok")
                                .label("Remove")
                                .primary(),
                        ),
                    ),
            )
            .on_ok(move |_, _, cx| {
                let name = name.clone();
                session.update(cx, |s, cx| s.remove_connection(name, cx));
                true
            })
    });
}

fn copy(text: String, what: &'static str, window: &mut Window, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    window.push_notification(Notification::success(format!("{what} copied.")), cx);
}

fn section(id: &'static str, title: &'static str, cx: &App) -> gpui_kit::Stateful<gpui_kit::Div> {
    let look = *Look::global(cx);
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap(look.grid(3))
        .pb(look.grid(6))
        .child(
            div()
                .text_base()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(title),
        )
}

fn line(title: &'static str, control: impl IntoElement, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(look.grid(3))
        .child(div().w(look.grid(32)).text_sm().child(title))
        .child(control)
}

fn choice(id: &'static str, title: &'static str, on: bool, action: Box<dyn Action>) -> Button {
    Button::new(id)
        .label(title)
        .small()
        .when(on, |b| b.outline())
        .when(!on, |b| b.ghost())
        .aria_selected(on)
        .on_click(move |_, w, cx| w.dispatch_action(action.boxed_clone(), cx))
}

impl SettingsScreen {
    fn contrast(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let current = Prefs::get(cx).contrast;
        let choices = [
            ("contrast-system", "System", Contrast::System),
            ("contrast-high", "High", Contrast::High),
            ("contrast-normal", "Normal", Contrast::Normal),
        ];
        div()
            .flex()
            .gap(look.grid(1))
            .children(choices.into_iter().map(|(id, title, contrast)| {
                let on = contrast == current;
                Button::new(id)
                    .label(title)
                    .small()
                    .when(on, |b| b.outline())
                    .when(!on, |b| b.ghost())
                    .aria_selected(on)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        Prefs::update(cx, |s| s.contrast = contrast);
                        theme::set_contrast(Some(contrast), None, cx);
                    }))
            }))
            .into_any_element()
    }

    fn appearance(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let contrast = self.contrast(cx);
        let look = *Look::global(cx);
        let settings = Prefs::get(cx);
        let theme = settings.appearance;
        let scale = settings.scale;
        section("settings-look", "Appearance", cx)
            .child(line("High contrast", contrast, cx))
            .child(line(
                "Theme",
                div()
                    .flex()
                    .gap(look.grid(1))
                    .child(choice(
                        "theme-system",
                        "System",
                        theme == Appearance::System,
                        Box::new(UseSystem),
                    ))
                    .child(choice(
                        "theme-light",
                        "Light",
                        theme == Appearance::Light,
                        Box::new(UseLight),
                    ))
                    .child(choice(
                        "theme-dark",
                        "Dark",
                        theme == Appearance::Dark,
                        Box::new(UseDark),
                    )),
                cx,
            ))
            .child(line(
                "Text size",
                div()
                    .flex()
                    .items_center()
                    .gap(look.grid(1))
                    .child(choice("text-smaller", "Smaller", false, Box::new(ZoomOut)))
                    .child(
                        div()
                            .id("text-size")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(SharedString::from(format!("{scale} percent")))
                            .w(look.grid(14))
                            .text_sm()
                            .text_center()
                            .child(SharedString::from(format!("{scale} %"))),
                    )
                    .child(choice("text-larger", "Larger", false, Box::new(ZoomIn)))
                    .child(choice(
                        "text-default",
                        "Default",
                        false,
                        Box::new(ZoomReset),
                    )),
                cx,
            ))
    }

    fn assistants(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let mcp = self.mcp(cx).read(cx);
        let on = mcp.is_on() || mcp.starting;
        let url = mcp.url.clone();
        let line_text = mcp.claude_line(self.reveal);
        let secret = mcp.claude_line(true);
        let stdio = mcp.stdio_line();
        let error = mcp.error.clone();
        let busy = busy_text(&mcp.busy);
        let permissions = mcp.permissions;
        let mut body = section("settings-mcp", "AI assistants", cx)
            .child(
                Switch::new("mcp-on")
                    .label("Run the MCP server")
                    .accessibility_label("Run the MCP server")
                    .checked(on)
                    .on_click(
                        cx.listener(|this, on: &bool, window, cx| {
                            this.set_server(*on, window, cx)
                        }),
                    ),
            )
            .child(div().text_xs().text_color(look.c(|p| p.text_muted)).child(
                "An assistant on this computer, such as Claude Code, can then read the schema. Other computers cannot reach it.",
            ));
        if let Some(error) = error {
            body = body.child(
                div()
                    .id("mcp-error")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(SharedString::from(error.clone()))
                    .text_sm()
                    .text_color(look.c(|p| p.removed))
                    .child(SharedString::from(error)),
            );
        }
        if let Some(busy) = busy {
            body = body.child(self.busy_row(busy, cx));
        }
        if let (Some(url), Some(line_text), Some(secret), Some(stdio)) =
            (url, line_text, secret, stdio)
        {
            body =
                body.child(self.server_details((url, line_text, secret, stdio), permissions, cx));
        }
        body.into_any_element()
    }

    fn busy_row(&self, text: String, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        div()
            .flex()
            .items_center()
            .gap(look.grid(3))
            .child(
                div()
                    .id("mcp-busy")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(SharedString::from(text.clone()))
                    .text_sm()
                    .child(SharedString::from(text)),
            )
            .child(
                Button::new("mcp-stop")
                    .label("Stop")
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| this.ask_stop(window, cx))),
            )
            .into_any_element()
    }

    fn server_details(
        &self,
        (url, line_text, secret, stdio): (String, String, String, String),
        permissions: Permissions,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = *Look::global(cx);
        let reveal = self.reveal;
        let eye = icon_button(
            "mcp-reveal",
            if reveal {
                IconName::EyeOff
            } else {
                IconName::Eye
            },
            if reveal {
                "Hide the token"
            } else {
                "Show the token"
            },
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.reveal = !this.reveal;
            cx.notify();
        }))
        .into_any_element();
        div()
            .flex()
            .flex_col()
            .gap(look.grid(3))
            .child(copy_row(("mcp-url", "Address"), url.clone(), url, None, cx))
            .child(copy_row(
                ("mcp-claude", "Claude Code"),
                line_text,
                secret,
                Some(eye),
                cx,
            ))
            .child(copy_row(
                ("mcp-stdio", "Other clients"),
                stdio.clone(),
                stdio,
                None,
                cx,
            ))
            .child(self.switches(permissions, cx))
            .child(self.folders(cx))
            .child(
                div().flex().child(
                    Button::new("mcp-token")
                        .label("New token")
                        .small()
                        .outline()
                        .on_click(cx.listener(|this, _, _, cx| {
                            let path = Prefs::token_path(cx);
                            this.mcp(cx).update(cx, |mcp, cx| mcp.renew_token(path, cx));
                        })),
                ),
            )
            .into_any_element()
    }

    fn switches(&self, permissions: Permissions, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let rows: [SwitchRow; 4] = [
            (
                "mcp-edit",
                "Edit",
                "Change the working copy, commit and export.",
                permissions.edit,
                |p, on| p.edit = on,
            ),
            (
                "mcp-database",
                "Database",
                "Connect, measure and apply migrations. Develop connections only once you connected them.",
                permissions.database,
                |p, on| p.database = on,
            ),
            (
                "mcp-rows",
                "Rows",
                "Read the data. It leaves this computer when the assistant runs in the cloud.",
                permissions.rows,
                |p, on| p.rows = on,
            ),
            (
                "mcp-programs",
                "Programs",
                "Run ABL that the app did not write. It can do all that you can do.",
                permissions.programs,
                |p, on| p.programs = on,
            ),
        ];
        div()
            .flex()
            .flex_col()
            .gap(look.grid(2))
            .child(caption("An assistant may always read. It may also:", cx))
            .children(rows.into_iter().map(|(id, title, text, on, set)| {
                div()
                    .flex()
                    .items_start()
                    .gap(look.grid(3))
                    .child(
                        Switch::new(id)
                            .accessibility_label(title)
                            .checked(on)
                            .on_click(cx.listener(move |this, on: &bool, _, cx| {
                                this.set_switch(set, *on, cx)
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_sm().child(title))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(look.c(|p| p.text_muted))
                                    .child(text),
                            ),
                    )
            }))
    }

    fn folders(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let folders = Prefs::get(cx).mcp_folders.clone();
        let rows: Vec<AnyElement> = folders
            .iter()
            .enumerate()
            .map(|(at, folder)| self.folder_row(at, folder, cx))
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(look.grid(2))
            .child(caption(
                "An assistant may use files in the folder of the open project and in:",
                cx,
            ))
            .when(rows.is_empty(), |this| {
                this.child(quiet("No other folders.", cx))
            })
            .when(!rows.is_empty(), |this| {
                this.child(
                    div()
                        .id("mcp-folder-list")
                        .test_support()
                        .role(Role::List)
                        .aria_label("Allowed folders")
                        .flex()
                        .flex_col()
                        .rounded(look.grid(2))
                        .border_1()
                        .border_color(look.c(|p| p.border))
                        .children(rows),
                )
            })
            .child(self.folder_adder(cx))
            .children(self.folder_notice.clone().map(|text| {
                div()
                    .id("mcp-folder-notice")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(SharedString::from(text.clone()))
                    .text_sm()
                    .text_color(look.c(|p| p.removed))
                    .child(SharedString::from(text))
            }))
    }

    fn folder_adder(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let typed = !self.folder_input.read(cx).value().trim().is_empty();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(look.grid(2))
            .child(
                Button::new("mcp-folder-add")
                    .label("Add folder…")
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.browse_folder(window, cx);
                    })),
            )
            .child(
                div().flex_1().min_w(look.grid(60)).child(
                    Input::new(&self.folder_input)
                        .id("mcp-folder-input")
                        .aria_label("Folder path"),
                ),
            )
            .child(
                Button::new("mcp-folder-type")
                    .label("Add")
                    .small()
                    .outline()
                    .disabled(!typed)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.add_typed_folder(window, cx);
                    })),
            )
    }

    fn folder_row(&self, at: usize, folder: &str, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let gone = self.gone.contains(folder);
        let id = |what: &str| {
            ElementId::NamedInteger(SharedString::from(format!("mcp-folder-{what}")), at as u64)
        };
        let name = if gone {
            format!("{folder}, not found")
        } else {
            folder.to_string()
        };
        let remove = folder.to_string();
        div()
            .id(id("row"))
            .test_support()
            .role(Role::ListItem)
            .aria_label(SharedString::from(name))
            .px(look.grid(3))
            .py(look.grid(1))
            .flex()
            .items_center()
            .gap(look.grid(2))
            .when(at > 0, |this| {
                this.border_t_1().border_color(look.c(|p| p.border))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .truncate()
                    .child(SharedString::from(folder.to_string())),
            )
            .when(gone, |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(look.c(|p| p.removed))
                        .child("Not found"),
                )
            })
            .child(
                Button::new(id("remove"))
                    .label("Remove")
                    .small()
                    .ghost()
                    .accessibility_label(format!("Remove {folder}"))
                    .on_click(cx.listener(move |this, _, _, cx| this.remove_folder(&remove, cx))),
            )
            .into_any_element()
    }

    fn connections(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let session = self.session.read(cx);
        let connections = session.connections.clone();
        let state = session.connection.clone();
        let lost = session.is_lost();
        let last_failure = session.last_failure.clone();
        let rows: Vec<AnyElement> = connections
            .into_iter()
            .enumerate()
            .map(|(i, c)| {
                let state = match (row_state(&state, lost, &c.name), &last_failure) {
                    (RowState::Idle, Some((name, message))) if *name == c.name => {
                        RowState::Failed(failure_parts(message).0.to_string())
                    }
                    (state, _) => state,
                };
                let row = Row {
                    state,
                    connection: c,
                };
                self.connection_row(i, row, cx)
            })
            .collect();
        let session = self.session.clone();
        section("settings-connections", "Connections", cx)
            .when(rows.is_empty(), |this| {
                this.child(quiet("No connections yet.", cx))
            })
            .child(
                div()
                    .id("connection-list")
                    .test_support()
                    .role(Role::List)
                    .aria_label("Connections")
                    .flex()
                    .flex_col()
                    .rounded(look.grid(2))
                    .when(!rows.is_empty(), |this| {
                        this.border_1().border_color(look.c(|p| p.border))
                    })
                    .children(rows),
            )
            .child(
                div().flex().child(
                    Button::new("connection-add")
                        .label("Add connection")
                        .small()
                        .outline()
                        .on_click(move |_, w, cx| connect::open(session.clone(), None, w, cx)),
                ),
            )
            .into_any_element()
    }

    fn connection_row(&self, index: usize, row: Row, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let Row { connection, state } = row;
        let connected = matches!(state, RowState::Connected | RowState::Connecting);
        let access = match connection.access {
            Access::ReadOnly => "Read-only",
            Access::Develop => "Develop",
        };
        let detail = match &state {
            RowState::Idle => access.to_string(),
            RowState::Connecting => format!("{access} · connecting…"),
            RowState::Connected => format!("{access} · connected"),
            RowState::Lost(why) => format!("{access} · lost: {why}"),
            RowState::Failed(why) => format!("{access} · could not connect: {why}"),
        };
        let failed = matches!(state, RowState::Lost(_) | RowState::Failed(_));
        let id = |what: &str| {
            ElementId::NamedInteger(
                SharedString::from(format!("connection-{what}")),
                index as u64,
            )
        };
        div()
            .id(id("row"))
            .test_support()
            .role(Role::ListItem)
            .aria_label(SharedString::from(format!("{}, {detail}", connection.name)))
            .px(look.grid(3))
            .py(look.grid(2))
            .flex()
            .items_center()
            .gap(look.grid(2))
            .when(index > 0, |this| {
                this.border_t_1().border_color(look.c(|p| p.border))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_sm()
                            .truncate()
                            .child(SharedString::from(connection.name.clone())),
                    )
                    .child(
                        div()
                            .id(id("detail"))
                            .test_support()
                            .role(Role::Label)
                            .aria_label(SharedString::from(detail.clone()))
                            .text_xs()
                            .text_color(if failed {
                                look.c(|p| p.removed)
                            } else {
                                look.c(|p| p.text_muted)
                            })
                            .child(SharedString::from(detail)),
                    ),
            )
            .children(self.connection_buttons(index, &connection, connected, cx))
            .into_any_element()
    }
    fn connection_buttons(
        &self,
        index: usize,
        connection: &Connection,
        connected: bool,
        cx: &mut Context<Self>,
    ) -> [AnyElement; 3] {
        let name = connection.name.clone();
        let session = self.session.clone();
        let edit_session = self.session.clone();
        let connection = connection.clone();
        let id = |what: &str| {
            ElementId::NamedInteger(
                SharedString::from(format!("connection-{what}")),
                index as u64,
            )
        };
        let connect = Button::new(id("connect"))
            .label(if connected { "Disconnect" } else { "Connect" })
            .small()
            .ghost()
            .on_click(cx.listener(move |this, _, _, cx| {
                let name = name.clone();
                this.session.update(cx, |s, cx| {
                    if connected {
                        s.disconnect(cx);
                    } else {
                        s.connect(name, cx);
                    }
                });
            }));
        let edit = Button::new(id("edit"))
            .label("Change")
            .small()
            .ghost()
            .on_click({
                let connection = connection.clone();
                move |_, w, cx| connect::open(edit_session.clone(), Some(connection.clone()), w, cx)
            });
        let remove = Button::new(id("remove"))
            .label("Remove")
            .small()
            .ghost()
            .disabled(connected)
            .on_click(move |_, window, cx| {
                ask_remove(connection.name.clone(), session.clone(), window, cx);
            });
        [
            connect.into_any_element(),
            edit.into_any_element(),
            remove.into_any_element(),
        ]
    }
}

/// A saved connection and how it stands.
struct Row {
    connection: Connection,
    state: RowState,
}

enum RowState {
    Idle,
    Connecting,
    Connected,
    /// It worked, then failed; the plain sentence of the failure.
    Lost(String),
    Failed(String),
}

fn row_state(state: &ConnectionState, lost: bool, name: &str) -> RowState {
    match state {
        ConnectionState::Connected { name: n, .. } if n == name => RowState::Connected,
        ConnectionState::Connecting { name: n } if n == name => RowState::Connecting,
        ConnectionState::Failed { name: n, message } if n == name => {
            let why = failure_parts(message).0.to_string();
            if lost {
                RowState::Lost(why)
            } else {
                RowState::Failed(why)
            }
        }
        _ => RowState::Idle,
    }
}

fn copy_row(
    (id, title): (&'static str, &'static str),
    text: String,
    value: String,
    extra: Option<AnyElement>,
    cx: &App,
) -> impl IntoElement {
    let look = *Look::global(cx);
    let copy_id = SharedString::from(format!("{id}-copy"));
    div()
        .flex()
        .flex_col()
        .gap(look.grid(1))
        .child(caption(title, cx))
        .child(
            div()
                .flex()
                .items_center()
                .gap(look.grid(2))
                .child(
                    div()
                        .id(id)
                        .test_support()
                        .role(Role::Label)
                        .aria_label(SharedString::from(text.clone()))
                        .flex_1()
                        .min_w_0()
                        .p(look.grid(2))
                        .rounded(look.grid(1))
                        .bg(look.c(|p| p.surface))
                        .border_1()
                        .border_color(look.c(|p| p.border))
                        .font_family(
                            gpui_kit::component::Theme::global(cx)
                                .mono_font_family
                                .clone(),
                        )
                        .text_xs()
                        .child(SharedString::from(text)),
                )
                .children(extra)
                .child(
                    Button::new(copy_id)
                        .label("Copy")
                        .small()
                        .outline()
                        .accessibility_label(format!("Copy {}", title.to_lowercase()))
                        .on_click(move |_, w, cx| copy(value.clone(), title, w, cx)),
                ),
        )
}

impl Render for SettingsScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let assistants = self.assistants(cx);
        let connections = self.connections(cx);
        div()
            .id("settings")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .max_w(look.grid(170))
                    .px(look.grid(6))
                    .py(look.grid(8))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .pb(look.grid(6))
                            .child("Settings"),
                    )
                    .children(Prefs::notice(cx).map(|text| {
                        div()
                            .id("settings-notice")
                            .test_support()
                            .aria_label(text.clone())
                            .text_sm()
                            .pb(look.grid(6))
                            .child(text)
                    }))
                    .child(self.appearance(cx))
                    .child(assistants)
                    .child(connections),
            )
    }
}
