use std::path::Path;
use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName as Icons;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogAction, DialogClose, DialogFooter};
use gpui_kit::component::live_region::LiveRegion;
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{Disableable as _, IconName, Sizable as _, WindowExt as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyView, App, Context, Entity, ExternalPaths, FocusHandle, Focusable,
    PathPromptOptions, Role, SharedString, StyleRefinement, Subscription, Window, div, px,
};
use oxabl_schema_api::{Command, ConnectionState, ImportMode, VersionRef};
use oxabl_schema_engine::Client;

use crate::Options;
use crate::actions::{self, *};
use crate::screens::changes::ChangesScreen;
use crate::screens::data::DataScreen;
use crate::screens::diagram::DiagramScreen;
use crate::screens::guide::GuideScreen;
use crate::screens::health::HealthScreen;
use crate::screens::migration::MigrationScreen;
use crate::screens::schema::SchemaScreen;
use crate::screens::settings::SettingsScreen;
use crate::screens::versions::VersionsScreen;
use crate::screens::{Screen, connect, report, start};
use crate::session::{SLOW, Session, SessionEvent, Show, failure_parts};
use crate::settings::Prefs;
use crate::theme::{self, Appearance, Look, SCALE_MAX, SCALE_MIN, SCALE_STEP};
use crate::widgets::palette::{Palette, PaletteEvent};
use crate::widgets::{commit, count, icon_button};

/// Below this width the guide beside a screen takes the room of its side panels.
const CROWDED_PX: f32 = 1600.0;

/// The window: title bar, navigation rail, the screen, and status bar.
pub struct Shell {
    session: Entity<Session>,
    screen: Screen,
    screens: Screens,
    palette: Entity<Palette>,
    palette_open: bool,
    /// Whether the guide shows beside the screen.
    guide_open: bool,
    announcement: SharedString,
    find_focus: FocusHandle,
    start_stops: Vec<FocusHandle>,
    alert: SharedString,
    said: u64,
    connection_seen: Option<String>,
    /// The project that the window title names.
    titled: Option<String>,
    /// What the last load did not keep, as the banner last showed it.
    not_kept_seen: Option<String>,
    not_kept_hidden: bool,
    /// A close that the quit sent has not answered yet.
    closing: bool,
    focus: FocusHandle,
    /// The screen's own region, where the focus rests after a change of screen.
    screen_focus: FocusHandle,
    /// Where the focus was before the palette opened.
    before_palette: Option<FocusHandle>,
    _subscriptions: Vec<Subscription>,
}

#[derive(Default)]
struct Screens {
    schema: Option<Entity<SchemaScreen>>,
    changes: Option<Entity<ChangesScreen>>,
    versions: Option<Entity<VersionsScreen>>,
    migration: Option<Entity<MigrationScreen>>,
    diagram: Option<Entity<DiagramScreen>>,
    data: Option<Entity<DataScreen>>,
    health: Option<Entity<HealthScreen>>,
    guide: Option<Entity<GuideScreen>>,
    settings: Option<Entity<SettingsScreen>>,
}

impl Focusable for Shell {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Shell {
    pub fn new(
        client: Client,
        options: Options,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Prefs::init(options.settings.clone(), cx);
        let settings = Prefs::get(cx).clone();
        theme::apply(settings.appearance, settings.scale, Some(window), cx);
        theme::set_contrast(Some(settings.contrast), None, cx);
        let session = cx.new(|cx| Session::new(client, cx));
        let palette = cx.new(|cx| Palette::new(session.clone(), window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&session, window, Self::on_session),
            cx.subscribe_in(&palette, window, Self::on_palette),
            cx.observe_window_appearance(window, |_, window, cx| {
                let scale = Prefs::get(cx).scale;
                if Prefs::get(cx).appearance == Appearance::System {
                    theme::apply(Appearance::System, scale, Some(window), cx);
                }
            }),
            cx.observe_global_in::<theme::Look>(window, |_, window, _| window.refresh()),
        ];
        Self::ask_before_close(window, cx);
        let focus = cx.focus_handle();
        let screen_focus = cx.focus_handle();
        window.focus(&screen_focus, cx);
        let started = options.started;
        let trace = options.trace;
        let file = options.file;
        if trace {
            cx.on_next_frame(window, move |_, _, _| {
                eprintln!("first frame after {} ms", started.elapsed().as_millis());
            });
        }
        if settings.mcp {
            let permissions = crate::screens::settings::allowed(cx);
            let mcp = session.read(cx).mcp.clone();
            let token_path = Prefs::token_path(cx);
            cx.on_next_frame(window, move |_, _, cx| {
                mcp.update(cx, |mcp, cx| mcp.start(permissions, token_path, cx));
            });
        }
        if let Some(file) = file {
            cx.spawn_in(window, async move |this, cx| {
                this.update_in(cx, |this, window, cx| this.open_path(&file, window, cx))
                    .ok();
            })
            .detach();
        }
        Shell {
            session,
            screen: Screen::Schema,
            screens: Screens::default(),
            palette,
            palette_open: false,
            guide_open: false,
            announcement: SharedString::default(),
            find_focus: cx.focus_handle().tab_stop(true),
            start_stops: (0..start::STOPS)
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            alert: SharedString::default(),
            said: 0,
            connection_seen: None,
            titled: None,
            not_kept_seen: None,
            not_kept_hidden: false,
            closing: false,
            focus,
            screen_focus,
            before_palette: None,
            _subscriptions: subscriptions,
        }
    }

    #[must_use]
    pub fn session(&self) -> &Entity<Session> {
        &self.session
    }

    #[must_use]
    pub fn screen(&self) -> Screen {
        self.screen
    }

    #[must_use]
    pub fn schema(&self) -> Option<&Entity<SchemaScreen>> {
        self.screens.schema.as_ref()
    }

    fn on_session(
        &mut self,
        _: &Entity<Session>,
        event: &SessionEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SessionEvent::Failed(failure) => {
                let (summary, details) = failure_parts(&failure.message);
                self.alert = SharedString::from(summary.to_string());
                let mut note = Notification::error(summary.to_string());
                if let Some(details) = details.map(str::to_string) {
                    note = note.action(move |_, _, _| {
                        let details = details.clone();
                        Button::new("copy-details")
                            .label("Copy details")
                            .small()
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                                    details.clone(),
                                ));
                            })
                    });
                }
                window.push_notification(note, cx);
            }
            SessionEvent::Exists { path, df } => {
                ask_existing(window, cx, self.session.clone(), path.clone(), df.clone());
            }
            SessionEvent::Removes { path, message } => {
                ask_removes(
                    window,
                    cx,
                    self.session.clone(),
                    path.clone(),
                    message.clone(),
                );
            }
            SessionEvent::FailedRetry(failure, command) => {
                let (summary, _) = failure_parts(&failure.message);
                self.alert = SharedString::from(summary.to_string());
                let session = self.session.downgrade();
                let command = command.clone();
                let note = Notification::error(summary.to_string()).action(move |_, _, _| {
                    let session = session.clone();
                    let command = command.clone();
                    Button::new("retry")
                        .label("Retry")
                        .small()
                        .on_click(move |_, _, cx| {
                            let command = command.clone();
                            session
                                .update(cx, |s, cx| {
                                    s.send_retry(command, cx, |s, _, cx| s.refresh(cx))
                                })
                                .ok();
                        })
                });
                window.push_notification(note, cx);
            }
            SessionEvent::Opened => {
                self.screen = Screen::Schema;
                self.say("Project opened.");
            }
            SessionEvent::Announce(text) => self.say(text),
            SessionEvent::Closed => {}
            SessionEvent::Committed(id) => {
                let text = format!("Version {} made.", id.0);
                self.say(&text);
                window.push_notification(Notification::success(text), cx);
            }
            SessionEvent::Changed => self.watch_not_kept(cx),
            SessionEvent::Show(show) => self.show(show.clone(), window, cx),
        }
        cx.notify();
    }

    fn announce_connection(&mut self, cx: &App) {
        let text = match &self.session.read(cx).connection {
            ConnectionState::Connected { name, .. } => Some(format!("Connected to {name}.")),
            ConnectionState::Failed { name, message } => {
                Some(format!("{name} failed: {}", failure_parts(message).0))
            }
            ConnectionState::Disconnected | ConnectionState::Connecting { .. } => None,
        };
        if text != self.connection_seen {
            if let Some(text) = &text {
                self.say(text);
            }
            self.connection_seen = text;
        }
    }

    /// What a screen reader announces: results politely, errors at once.
    fn live_regions(&self) -> [LiveRegion; 2] {
        [
            LiveRegion::new("announce", self.announcement.clone())
                .absolute()
                .size_0()
                .overflow_hidden(),
            LiveRegion::new("alert", self.alert.clone())
                .assertive()
                .absolute()
                .size_0()
                .overflow_hidden(),
        ]
    }

    /// Announces `text` politely. The same text twice is announced twice.
    fn say(&mut self, text: &str) {
        self.said = self.said.wrapping_add(1);
        let pad = if self.said.is_multiple_of(2) {
            ""
        } else {
            "\u{200b}"
        };
        self.announcement = format!("{text}{pad}").into();
    }

    fn on_palette(
        &mut self,
        _: &Entity<Palette>,
        event: &PaletteEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let PaletteEvent::GoTo(_) = event {
            self.before_palette = Some(self.screen_focus.clone());
        }
        if self.palette_open {
            self.close_palette(window, cx);
        }
        if let PaletteEvent::GoTo(object) = event {
            self.go(Screen::Schema, window, cx);
            let object = object.clone();
            if let Some(schema) = self.screens.schema.clone() {
                schema.update(cx, |schema, cx| schema.go_to(&object, window, cx));
            }
        }
        cx.notify();
    }

    /// The screen, named for a screen reader; the focus rests here after a change.
    fn screen_region(&self, content: AnyElement, cx: &App) -> impl IntoElement + use<> {
        div()
            .id("screen")
            .test_support()
            .track_focus(&self.screen_focus)
            .when(self.screen == Screen::Schema, |this| {
                this.key_context(actions::SCHEMA)
            })
            .role(Role::Group)
            .aria_label(self.screen_name(cx))
            .flex_1()
            .min_w_0()
            .h_full()
            .child(content)
    }

    fn screen_name(&self, cx: &App) -> &'static str {
        if self.screen.needs_project() && self.session.read(cx).project.is_none() {
            "Start"
        } else {
            self.screen.name()
        }
    }

    /// Puts the focus back where it was before the palette opened.
    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = false;
        let focus = self
            .before_palette
            .take()
            .unwrap_or_else(|| self.screen_focus.clone());
        window.focus(&focus, cx);
    }

    fn set_look(
        &mut self,
        appearance: Appearance,
        scale: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scale = scale.clamp(SCALE_MIN, SCALE_MAX);
        Prefs::update(cx, |settings| {
            settings.appearance = appearance;
            settings.scale = scale;
        });
        theme::apply(appearance, scale, Some(window), cx);
        cx.notify();
    }

    /// Opens a project, or makes one beside a `.df` file. A working copy that
    /// could not be saved is given up first, when the person agrees.
    pub fn open_path(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let replaces = self.session.read(cx).project.is_some()
            && !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("df"));
        let words = ("Open with the scripts not saved?", "Stay", "Open");
        let again = path.to_path_buf();
        if replaces && let Some(schema) = self.typing(cx) {
            let words = ("Open with the text not applied?", "Stay", "Open");
            Self::ask_text_then(schema, words, window, cx, move |shell, window, cx| {
                shell.open_path(&again, window, cx);
            });
            return;
        }
        if let Some(screen) = self.losing(|m| replaces && m.unsaved(), cx) {
            Self::ask_scripts_then(screen, words, window, cx, move |shell, window, cx| {
                shell.open_path(&again, window, cx);
            });
            return;
        }
        if !(replaces && self.save_failed(cx).is_some()) {
            self.open_path_now(path, cx);
            return;
        }
        let (shell, path) = (cx.entity().downgrade(), path.to_path_buf());
        self.ask_give_up(window, cx, "Open", move |_, cx| {
            shell
                .update(cx, |shell, cx| shell.open_path_now(&path, cx))
                .ok();
        });
    }

    fn open_path_now(&mut self, path: &Path, cx: &mut Context<Self>) {
        let text = path.to_string_lossy().into_owned();
        let is_df = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("df"));
        let has_project = self.session.read(cx).project.is_some();
        self.session
            .update(cx, |session, cx| match (is_df, has_project) {
                (true, true) => {
                    session.import_df(text, ImportMode::Ask, cx);
                }
                (true, false) => {
                    let project = path.with_extension("oxs").to_string_lossy().into_owned();
                    session.create(project, Some(text), cx);
                }
                (false, _) => session.open(text, cx),
            });
    }

    fn remember_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self
            .session
            .read(cx)
            .project
            .as_ref()
            .map(|p| (p.path.clone(), p.name.clone()));
        if path.as_ref().map(|p| &p.0) == self.titled.as_ref() {
            return;
        }
        self.titled = path.as_ref().map(|p| p.0.clone());
        let Some((path, name)) = path else {
            window.set_window_title("oxabl-schema");
            return;
        };
        window.set_window_title(&format!("{name} — oxabl-schema"));
        Prefs::update(cx, |settings| settings.remember(&path));
    }

    fn prompt_open(&mut self, df: bool, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = if df { "New from .df" } else { "Open" };
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update_in(cx, |this, window, cx| this.open_path(&path, window, cx))
                .ok();
        })
        .detach();
    }

    fn prompt_new_from_database(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let words = ("Start with the scripts not saved?", "Stay", "Start");
        if let Some(schema) = self.typing(cx) {
            let words = ("Start with the text not applied?", "Stay", "Start");
            Self::ask_text_then(schema, words, window, cx, Self::prompt_new_from_database);
            return;
        }
        if let Some(screen) = self.losing(MigrationScreen::unsaved, cx) {
            let again = Self::prompt_new_from_database;
            Self::ask_scripts_then(screen, words, window, cx, again);
            return;
        }
        if self.session.read(cx).project.is_some() && self.save_failed(cx).is_some() {
            let shell = cx.entity().downgrade();
            self.ask_give_up(window, cx, "Start", move |window, cx| {
                shell
                    .update(cx, |shell, cx| shell.new_from_database(window, cx))
                    .ok();
            });
            return;
        }
        self.new_from_database(window, cx);
    }

    fn new_from_database(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(
            self.session.read(cx).connection,
            ConnectionState::Connected { .. }
        ) {
            connect::open(self.session.clone(), None, window, cx);
            return;
        }
        let directory = std::env::current_dir().unwrap_or_default();
        let path = cx.prompt_for_new_path(&directory, Some("schema.oxs"));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = path.await else {
                return;
            };
            this.update_in(cx, |this, _, cx| {
                let text = path.to_string_lossy().into_owned();
                this.session.update(cx, |session, cx| {
                    session.send(
                        Command::CreateProject {
                            path: text,
                            df: None,
                        },
                        cx,
                        |s, _, cx| {
                            s.send_retry(Command::ImportDatabase, cx, |s, _, cx| s.refresh(cx));
                            s.refresh(cx);
                        },
                    );
                });
            })
            .ok();
        })
        .detach();
    }

    fn go(&mut self, screen: Screen, window: &mut Window, cx: &mut Context<Self>) {
        if self.screen != screen {
            window.focus(&self.screen_focus, cx);
        }
        self.screen = screen;
        if screen == Screen::Guide {
            self.guide_open = false;
        }
        self.ensure_screen(window, cx);
        cx.notify();
    }

    fn help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let slug = self.screen.guide();
        let guide = self.guide(window, cx);
        guide.update(cx, |guide, cx| guide.show(slug, window, cx));
        self.guide_open = self.screen != Screen::Guide;
        cx.notify();
    }

    fn guide(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<GuideScreen> {
        if let Some(guide) = &self.screens.guide {
            return guide.clone();
        }
        let session = self.session.clone();
        let guide = cx.new(|cx| GuideScreen::new(session, window, cx));
        self.screens.guide = Some(guide.clone());
        guide
    }

    fn toggle_guide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.guide_open || self.screen == Screen::Guide {
            self.guide_open = false;
            cx.notify();
        } else {
            self.help(window, cx);
        }
    }

    fn guide_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.guide_open && self.screen != Screen::Guide;
        let crowded = open && window.viewport_size().width < px(CROWDED_PX);
        if let Some(schema) = self.screens.schema.clone() {
            schema.update(cx, |schema, _| schema.set_crowded(crowded));
        }
        let guide = self.guide(window, cx);
        guide.update(cx, |guide, _| guide.set_compact(open));
        if !open {
            return None;
        }
        let look = *Look::global(cx);
        let width = (window.viewport_size().width * 0.45).min(look.grid(120));
        Some(
            div()
                .id("guide-panel")
                .test_support()
                .role(Role::Complementary)
                .aria_label("Guide")
                .flex_none()
                .w(width)
                .h_full()
                .relative()
                .border_l_1()
                .border_color(look.c(|p| p.border))
                .bg(look.c(|p| p.background))
                .child(guide)
                .child(
                    div()
                        .absolute()
                        .top(look.grid(2))
                        .right(look.grid(2))
                        .child(
                            icon_button("guide-close", IconName::Close, "Close the guide")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.guide_open = false;
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    fn show(&mut self, show: Show, window: &mut Window, cx: &mut Context<Self>) {
        let words = ("Leave the scripts not saved?", "Stay", "Leave");
        if let Some(screen) = self.losing(|m| m.would_lose(&show), cx) {
            Self::ask_scripts_then(screen, words, window, cx, move |shell, window, cx| {
                shell.show(show.clone(), window, cx);
            });
            return;
        }
        match show {
            Show::Compare { from, to } => {
                self.go(Screen::Changes, window, cx);
                if let Some(changes) = self.screens.changes.clone() {
                    changes.update(cx, |changes, cx| changes.compare(from, to, window, cx));
                }
            }
            Show::Plan { from, to, renames } => {
                self.go(Screen::Migration, window, cx);
                if let Some(migration) = self.screens.migration.clone() {
                    migration.update(cx, |m, cx| m.plan(from, to, renames, cx));
                }
            }
            Show::Migration(version) => {
                self.go(Screen::Migration, window, cx);
                if let Some(migration) = self.screens.migration.clone() {
                    migration.update(cx, |m, cx| m.open_version(version, cx));
                }
            }
        }
    }

    fn step_change(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.read(cx).project.is_none() {
            return;
        }
        self.go(Screen::Changes, window, cx);
        if let Some(changes) = self.screens.changes.clone() {
            changes.update(cx, |changes, cx| changes.step(delta, window, cx));
        }
    }

    /// Quits, after a question when an apply changes a database now.
    fn quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ask_before_quit(window, cx) {
            cx.quit();
        }
    }

    /// Asks before a quit ends an apply or loses changes that could not be
    /// saved, or closes the project first so that a save that fails now is
    /// asked about too. `true` when the quit goes on later, after the question
    /// or the close.
    fn ask_before_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let applying = self.applies(cx);
        if self.closing {
            return true;
        }
        if self.save_failed(cx).is_some() {
            self.ask_give_up(window, cx, "Quit", |_, cx| cx.quit());
            return true;
        }
        if applying {
            crate::screens::migration::ask_during_apply(
                window,
                cx,
                "Quit during the apply?",
                "Quit",
                |cx: &mut App| cx.quit(),
            );
            return true;
        }
        if let Some(schema) = self.typing(cx) {
            let words = ("Quit with the text not applied?", "Keep open", "Quit");
            Self::ask_text_then(schema, words, window, cx, Self::quit);
            return true;
        }
        let words = ("Quit with the scripts not saved?", "Keep open", "Quit");
        if let Some(screen) = self.losing(MigrationScreen::unsaved, cx) {
            Self::ask_scripts_then(screen, words, window, cx, Self::quit);
            return true;
        }
        if self.session.read(cx).project.is_none() {
            return false;
        }
        let handle = window.window_handle();
        let shell = cx.entity().downgrade();
        self.closing = true;
        self.session.update(cx, |session, cx| {
            session.try_send(Command::CloseProject, cx, move |_, closed, cx| {
                if closed.is_ok() {
                    cx.quit();
                    return;
                }
                cx.defer(move |cx| {
                    let asked = handle.update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.closing = false;
                            shell.ask_give_up(window, cx, "Quit", |_, cx| cx.quit());
                        })
                    });
                    if !matches!(asked, Ok(Ok(()))) {
                        cx.quit();
                    }
                });
            });
        });
        true
    }

    /// Asks the same as a quit when the window manager closes the window.
    fn ask_before_close(window: &mut Window, cx: &mut Context<Self>) {
        let shell = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let asked = shell.update(cx, |shell, cx| shell.ask_before_quit(window, cx));
            !asked.unwrap_or(false)
        });
    }

    /// Whether an apply changes a database now, whoever started it: the
    /// Migration screen, or an assistant through the server of the window.
    fn applies(&self, cx: &App) -> bool {
        let screen = self.screens.migration.as_ref().map(|m| m.read(cx));
        if screen.is_some_and(|m| m.applying()) {
            return true;
        }
        if !self.session.read(cx).mcp.read(cx).busy.is_empty() {
            return true;
        }
        let simulating = screen.is_some_and(|m| m.simulating());
        !simulating && self.session.read(cx).running.current.is_some()
    }

    /// Closes the project, after a question when its working copy could not be saved.
    fn close_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(schema) = self.typing(cx) {
            let words = ("Close with the text not applied?", "Keep open", "Close");
            Self::ask_text_then(schema, words, window, cx, Self::close_project);
            return;
        }
        let words = ("Close with the scripts not saved?", "Keep open", "Close");
        if let Some(screen) = self.losing(MigrationScreen::unsaved, cx) {
            Self::ask_scripts_then(screen, words, window, cx, Self::close_project);
            return;
        }
        if self.save_failed(cx).is_none() {
            self.session.update(cx, |s, cx| s.close(cx));
            return;
        }
        let shell = cx.entity().downgrade();
        self.ask_give_up(window, cx, "Close", move |_, cx| {
            let closed = shell.update(cx, |shell, cx| {
                shell.session.update(cx, |s, cx| s.close(cx));
            });
            closed.ok();
        });
    }

    /// The Migration screen, when `lost` says that a step loses its edited scripts: a quit, a
    /// close, another project or another migration.
    fn losing(
        &self,
        lost: impl Fn(&MigrationScreen) -> bool,
        cx: &App,
    ) -> Option<Entity<MigrationScreen>> {
        let screen = self.screens.migration.clone();
        screen.filter(|m| lost(m.read(cx)))
    }

    /// The Schema screen, when text was typed on its Text tab and not applied.
    fn typing(&self, cx: &App) -> Option<Entity<SchemaScreen>> {
        let screen = self.screens.schema.clone();
        screen.filter(|s| s.read(cx).text_unsaved(cx))
    }

    /// Asks about the text of `schema` that is not applied; `again` runs after the answer.
    fn ask_text_then(
        schema: Entity<SchemaScreen>,
        words: (&'static str, &'static str, &'static str),
        window: &mut Window,
        cx: &mut Context<Self>,
        again: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let shell = cx.entity().downgrade();
        let then = move |window: &mut Window, cx: &mut App| {
            shell.update(cx, |shell, cx| again(shell, window, cx)).ok();
        };
        crate::screens::schema::draft::ask_text_unsaved(window, cx, schema, words, then);
    }

    /// Asks about the edited scripts of `screen` that are not saved; `again` runs after the
    /// answer.
    fn ask_scripts_then(
        screen: Entity<MigrationScreen>,
        words: (&'static str, &'static str, &'static str),
        window: &mut Window,
        cx: &mut Context<Self>,
        again: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let shell = cx.entity().downgrade();
        let then = move |window: &mut Window, cx: &mut App| {
            shell.update(cx, |shell, cx| again(shell, window, cx)).ok();
        };
        crate::screens::migration::ask_scripts_unsaved(window, cx, screen, words, then);
    }

    /// Asks whether to leave the working copy that could not be saved. When the
    /// person agrees, the engine hears it before `then` runs.
    fn ask_give_up(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        leave: &'static str,
        then: impl Fn(&mut Window, &mut App) + 'static,
    ) {
        let applying = self.applies(cx);
        ask_give_up(
            window,
            cx,
            self.session.clone(),
            (give_up_text(applying, leave), leave),
            Rc::new(then),
        );
    }

    /// Why the working copy could not be saved, while that lasts.
    fn save_failed(&self, cx: &App) -> Option<String> {
        self.session.read(cx).project.as_ref()?.save_failed.clone()
    }

    /// Asks for a place and writes the working copy there as a `.df` file.
    fn export_working_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let directory = std::env::current_dir().unwrap_or_default();
        let path = cx.prompt_for_new_path(&directory, Some("working-copy.df"));
        let session = self.session.clone();
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(path))) = path.await else {
                return;
            };
            let path = path.to_string_lossy().into_owned();
            let command = Command::ExportDf {
                version: VersionRef::Draft,
                path: path.clone(),
            };
            session.update(cx, |session, cx| {
                session.send(command, cx, move |session, _, cx| {
                    session.announce(format!("Saved {path}."), cx);
                });
            });
        })
        .detach();
    }

    /// What the last load did not keep, while that lasts.
    fn not_kept(&self, cx: &App) -> Option<String> {
        self.session.read(cx).project.as_ref()?.not_kept.clone()
    }

    /// Shows the banner again and tells a screen reader when a load leaves something out.
    fn watch_not_kept(&mut self, cx: &App) {
        let note = self.not_kept(cx);
        if note == self.not_kept_seen {
            return;
        }
        self.not_kept_hidden = false;
        if let Some(text) = &note {
            self.say(text);
        }
        self.not_kept_seen = note;
    }

    fn not_kept_banner(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.not_kept_hidden {
            return None;
        }
        let look = *Look::global(cx);
        let text = SharedString::from(self.not_kept(cx)?);
        Some(
            div()
                .id("not-kept")
                .test_support()
                .role(Role::Status)
                .aria_label(text.clone())
                .flex_none()
                .flex()
                .items_center()
                .gap(look.grid(3))
                .px(look.grid(3))
                .py(look.grid(1))
                .text_sm()
                .text_color(look.c(|p| p.text))
                .bg(look.c(|p| p.surface))
                .border_b_1()
                .border_color(look.c(|p| p.changed))
                .child(div().flex_1().min_w_0().child(text))
                .child(
                    div().flex_none().child(
                        Button::new("not-kept-hide")
                            .label("Hide")
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.not_kept_hidden = true;
                                cx.notify();
                            })),
                    ),
                ),
        )
    }

    fn save_banner(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let failed = self.save_failed(cx)?;
        let look = *Look::global(cx);
        let text = SharedString::from(format!(
            "Your changes are not saved. {failed} The app keeps trying."
        ));
        Some(
            div()
                .id("save-failed")
                .test_support()
                .role(Role::Alert)
                .aria_label(text.clone())
                .flex_none()
                .flex()
                .items_center()
                .gap(look.grid(3))
                .px(look.grid(3))
                .py(look.grid(1))
                .text_sm()
                .text_color(look.c(|p| p.removed))
                .bg(look.c(|p| p.surface))
                .border_b_1()
                .border_color(look.c(|p| p.removed))
                .child(div().flex_1().child(text))
                .child(
                    Button::new("save-failed-export")
                        .label("Export .df")
                        .small()
                        .on_click(cx.listener(|this, _, w, cx| this.export_working_copy(w, cx))),
                ),
        )
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette_open {
            self.toggle_palette(window, cx);
            return;
        }
        if self.guide_open {
            self.guide_open = false;
            cx.notify();
            return;
        }
        if let Some(schema) = self.screens.schema.clone() {
            schema.update(cx, |schema, cx| schema.dismiss(cx));
        }
    }

    fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette_open {
            self.close_palette(window, cx);
        } else {
            self.palette_open = true;
            self.before_palette = window.focused(cx);
            self.palette
                .update(cx, |palette, cx| palette.reset(window, cx));
        }
        cx.notify();
    }

    fn with_schema(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut SchemaScreen, &mut Window, &mut Context<SchemaScreen>),
    ) {
        if self.session.read(cx).project.is_none() {
            return;
        }
        self.go(Screen::Schema, window, cx);
        if let Some(schema) = self.screens.schema.clone() {
            schema.update(cx, |schema, cx| f(schema, window, cx));
        }
    }

    fn ensure_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.session.clone();
        let s = &mut self.screens;
        match self.screen {
            Screen::Schema => make(&mut s.schema, || {
                cx.new(|cx| SchemaScreen::new(session, window, cx))
            }),
            Screen::Changes => make(&mut s.changes, || {
                cx.new(|cx| ChangesScreen::new(session, window, cx))
            }),
            Screen::Versions => make(&mut s.versions, || {
                cx.new(|cx| VersionsScreen::new(session, window, cx))
            }),
            Screen::Migration => make(&mut s.migration, || {
                cx.new(|cx| MigrationScreen::new(session, window, cx))
            }),
            Screen::Diagram => make(&mut s.diagram, || {
                cx.new(|cx| DiagramScreen::new(session, window, cx))
            }),
            Screen::Data => make(&mut s.data, || {
                cx.new(|cx| DataScreen::new(session, window, cx))
            }),
            Screen::Health => make(&mut s.health, || {
                cx.new(|cx| HealthScreen::new(session, window, cx))
            }),
            Screen::Guide => make(&mut s.guide, || {
                cx.new(|cx| GuideScreen::new(session, window, cx))
            }),
            Screen::Settings => make(&mut s.settings, || {
                cx.new(|cx| SettingsScreen::new(session, window, cx))
            }),
        }
    }

    fn content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let has_project = self.session.read(cx).project.is_some();
        if self.screen.needs_project() && !has_project {
            let this = cx.entity().downgrade();
            let on_recent: start::OnRecent = Rc::new(move |path, window, cx| {
                this.update(cx, |this, cx| this.open_path(Path::new(&path), window, cx))
                    .ok();
            });
            let recent = Prefs::get(cx).recent.clone();
            return start::render(&recent, &on_recent, &self.start_stops, cx);
        }
        self.ensure_screen(window, cx);
        let s = &self.screens;
        let view: Option<AnyView> = match self.screen {
            Screen::Schema => s.schema.clone().map(AnyView::from),
            Screen::Changes => s.changes.clone().map(AnyView::from),
            Screen::Versions => s.versions.clone().map(AnyView::from),
            Screen::Migration => s.migration.clone().map(AnyView::from),
            Screen::Diagram => s.diagram.clone().map(AnyView::from),
            Screen::Data => s.data.clone().map(AnyView::from),
            Screen::Health => s.health.clone().map(AnyView::from),
            Screen::Guide => s.guide.clone().map(AnyView::from),
            Screen::Settings => s.settings.clone().map(AnyView::from),
        };
        let Some(view) = view else {
            return div().into_any_element();
        };
        if self.palette_open {
            view.cached(StyleRefinement::default().size_full())
                .into_any_element()
        } else {
            view.into_any_element()
        }
    }
}

fn make<T>(slot: &mut Option<T>, build: impl FnOnce() -> T) {
    if slot.is_none() {
        *slot = Some(build());
    }
}

impl Shell {
    fn register_actions<E: InteractiveElement>(&self, root: E, cx: &mut Context<Self>) -> E {
        root.on_action(cx.listener(|this, _: &OpenPalette, w, cx| this.toggle_palette(w, cx)))
            .on_action(cx.listener(|this, _: &OpenProject, w, cx| this.prompt_open(false, w, cx)))
            .on_action(cx.listener(|this, _: &NewProject, w, cx| this.prompt_open(true, w, cx)))
            .on_action(
                cx.listener(|this, _: &NewFromDatabase, w, cx| {
                    this.prompt_new_from_database(w, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &CloseProject, window, cx| {
                this.close_project(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Commit, w, cx| {
                if this
                    .session
                    .read(cx)
                    .project
                    .as_ref()
                    .is_some_and(|p| p.changed_objects > 0)
                {
                    commit::open(this.session.clone(), w, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &Undo, _, cx| this.session.update(cx, |s, cx| s.undo(cx))),
            )
            .on_action(
                cx.listener(|this, _: &Redo, _, cx| this.session.update(cx, |s, cx| s.redo(cx))),
            )
            .on_action(cx.listener(|this, _: &AddTable, w, cx| {
                this.with_schema(w, cx, SchemaScreen::add_table)
            }))
            .on_action(cx.listener(|this, _: &AddSequence, w, cx| {
                this.with_schema(w, cx, SchemaScreen::add_sequence)
            }))
            .on_action(cx.listener(|this, _: &AddField, w, cx| {
                this.with_schema(w, cx, SchemaScreen::add_field)
            }))
            .on_action(cx.listener(|this, _: &AddIndex, w, cx| {
                this.with_schema(w, cx, SchemaScreen::add_index)
            }))
            .on_action(cx.listener(|this, _: &RemoveSelected, w, cx| {
                this.with_schema(w, cx, SchemaScreen::remove_selected)
            }))
            .on_action(cx.listener(|this, _: &RenameSelected, w, cx| {
                this.with_schema(w, cx, SchemaScreen::rename_selected)
            }))
            .on_action(cx.listener(|this, _: &FocusFilter, w, cx| {
                this.with_schema(w, cx, SchemaScreen::focus_filter)
            }))
            .on_action(cx.listener(|this, _: &ToggleObjects, w, cx| {
                this.with_schema(w, cx, SchemaScreen::toggle_objects)
            }))
            .on_action(cx.listener(|this, _: &ToggleInspector, w, cx| {
                this.with_schema(w, cx, SchemaScreen::toggle_inspector)
            }))
            .on_action(cx.listener(|this, _: &CopyTableDf, w, cx| {
                this.with_schema(w, cx, SchemaScreen::copy_df)
            }))
            .on_action(cx.listener(|this, _: &CopyTempTable, w, cx| {
                this.with_schema(w, cx, SchemaScreen::copy_temp_table)
            }))
            .on_action(cx.listener(|this, _: &DuplicateTable, w, cx| {
                this.with_schema(w, cx, SchemaScreen::duplicate_table)
            }))
            .on_action(cx.listener(|this, _: &PasteFields, w, cx| {
                this.with_schema(w, cx, SchemaScreen::paste_fields)
            }))
    }

    fn register_field_actions<E: InteractiveElement>(&self, root: E, cx: &mut Context<Self>) -> E {
        root.on_action(cx.listener(|this, _: &CopyTableJson, w, cx| {
            this.with_schema(w, cx, SchemaScreen::copy_json)
        }))
        .on_action(cx.listener(|this, _: &CopyFields, w, cx| {
            this.with_schema(w, cx, SchemaScreen::copy_fields)
        }))
        .on_action(cx.listener(|this, _: &SelectAll, w, cx| {
            this.with_schema(w, cx, SchemaScreen::choose_all_fields)
        }))
        .on_action(cx.listener(|this, _: &MoveUp, w, cx| {
            this.with_schema(w, cx, |s, w, cx| s.move_fields(false, w, cx))
        }))
        .on_action(cx.listener(|this, _: &MoveDown, w, cx| {
            this.with_schema(w, cx, |s, w, cx| s.move_fields(true, w, cx))
        }))
    }

    fn register_table_actions<E: InteractiveElement>(&self, root: E, cx: &mut Context<Self>) -> E {
        root.on_action(
            cx.listener(|this, _: &GoBack, w, cx| this.with_schema(w, cx, SchemaScreen::go_back)),
        )
        .on_action(cx.listener(|this, _: &GoForward, w, cx| {
            this.with_schema(w, cx, SchemaScreen::go_forward)
        }))
        .on_action(cx.listener(|this, _: &GoOverview, w, cx| {
            this.with_schema(w, cx, SchemaScreen::go_overview)
        }))
        .on_action(
            cx.listener(|this, _: &CopyFind, w, cx| {
                this.with_schema(w, cx, SchemaScreen::copy_find)
            }),
        )
        .on_action(cx.listener(|this, _: &CopyForEach, w, cx| {
            this.with_schema(w, cx, SchemaScreen::copy_for_each)
        }))
        .on_action(cx.listener(|this, _: &TogglePin, w, cx| {
            this.with_schema(w, cx, SchemaScreen::toggle_pin)
        }))
        .on_action(cx.listener(|this, _: &RemoveTable, w, cx| {
            this.with_schema(w, cx, SchemaScreen::remove_table)
        }))
        .on_action(cx.listener(|this, _: &RenameTable, w, cx| {
            this.with_schema(w, cx, SchemaScreen::rename_table)
        }))
        .on_action(cx.listener(|this, _: &ExportReport, w, cx| {
            report::export(&this.session, false, w, cx);
        }))
        .on_action(cx.listener(|this, _: &ExportReportFindings, w, cx| {
            report::export(&this.session, true, w, cx);
        }))
    }

    fn register_view_actions<E: InteractiveElement>(&self, root: E, cx: &mut Context<Self>) -> E {
        root.on_action(cx.listener(|this, _: &ZoomIn, w, cx| {
            this.set_look(
                Prefs::get(cx).appearance,
                Prefs::get(cx).scale.saturating_add(SCALE_STEP),
                w,
                cx,
            );
        }))
        .on_action(cx.listener(|this, _: &ZoomOut, w, cx| {
            this.set_look(
                Prefs::get(cx).appearance,
                Prefs::get(cx).scale.saturating_sub(SCALE_STEP),
                w,
                cx,
            );
        }))
        .on_action(cx.listener(|this, _: &ZoomReset, w, cx| {
            this.set_look(Prefs::get(cx).appearance, 100, w, cx)
        }))
        .on_action(cx.listener(|this, _: &UseLight, w, cx| {
            this.set_look(Appearance::Light, Prefs::get(cx).scale, w, cx)
        }))
        .on_action(cx.listener(|this, _: &UseDark, w, cx| {
            this.set_look(Appearance::Dark, Prefs::get(cx).scale, w, cx)
        }))
        .on_action(cx.listener(|this, _: &UseSystem, w, cx| {
            this.set_look(Appearance::System, Prefs::get(cx).scale, w, cx)
        }))
        .on_action(cx.listener(|this, _: &Help, w, cx| this.help(w, cx)))
        .on_action(cx.listener(|this, _: &GoSchema, w, cx| this.go(Screen::Schema, w, cx)))
        .on_action(cx.listener(|this, _: &GoChanges, w, cx| this.go(Screen::Changes, w, cx)))
        .on_action(cx.listener(|this, _: &GoVersions, w, cx| this.go(Screen::Versions, w, cx)))
        .on_action(cx.listener(|this, _: &GoMigration, w, cx| this.go(Screen::Migration, w, cx)))
        .on_action(cx.listener(|this, _: &NextChange, w, cx| this.step_change(1, w, cx)))
        .on_action(cx.listener(|this, _: &PreviousChange, w, cx| this.step_change(-1, w, cx)))
        .on_action(cx.listener(|this, _: &GoDiagram, w, cx| this.go(Screen::Diagram, w, cx)))
        .on_action(cx.listener(|this, _: &GoData, w, cx| this.go(Screen::Data, w, cx)))
        .on_action(cx.listener(|this, _: &GoHealth, w, cx| this.go(Screen::Health, w, cx)))
        .on_action(cx.listener(|this, _: &GoGuide, w, cx| this.go(Screen::Guide, w, cx)))
        .on_action(cx.listener(|this, _: &GoSettings, w, cx| this.go(Screen::Settings, w, cx)))
        .on_action(cx.listener(|this, _: &Quit, w, cx| this.quit(w, cx)))
        .on_action(cx.listener(|this, _: &Dismiss, w, cx| this.dismiss(w, cx)))
        .on_action(cx.listener(|this, _: &OpenConnect, w, cx| this.open_connect(w, cx)))
        .on_action(cx.listener(|this, _: &ToggleGuide, w, cx| this.toggle_guide(w, cx)))
        .on_action(cx.listener(|this, _: &DisconnectDatabase, _, cx| {
            this.session.update(cx, |s, cx| s.disconnect(cx));
        }))
    }

    /// Opens the connection dialog: for the connection that failed, so that
    /// its failure shows, or for a new one.
    fn open_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        let failed = match &session.connection {
            ConnectionState::Failed { name, .. } => session
                .connections
                .iter()
                .find(|c| c.name == *name)
                .cloned(),
            _ => None,
        };
        connect::open(self.session.clone(), failed, window, cx);
    }

    fn title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let session = self.session.read(cx);
        let project = session.project.clone();
        let changed = project.as_ref().map_or(0, |p| p.changed_objects);
        let can_undo = project.as_ref().is_some_and(|p| p.can_undo);
        let can_redo = project.as_ref().is_some_and(|p| p.can_redo);
        let name: SharedString = project
            .as_ref()
            .map_or_else(|| "oxabl-schema".into(), |p| p.name.clone().into());
        div()
            .id("title-bar")
            .test_support()
            .role(Role::Toolbar)
            .aria_label("Project")
            .flex_none()
            .h(look.grid(11))
            .px(look.grid(3))
            .flex()
            .items_center()
            .gap(look.grid(2))
            .bg(look.c(|p| p.surface))
            .border_b_1()
            .border_color(look.c(|p| p.border))
            .child(
                div()
                    .id("project-name")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(name.clone())
                    .min_w_0()
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .truncate()
                    .child(name),
            )
            .when(changed > 0, |this| this.child(changed_badge(changed, cx)))
            .child(div().flex_1())
            .when(project.is_some(), |this| {
                this.child(find_button(&self.find_focus, cx))
            })
            .child(div().flex_1())
            .when(project.is_some(), |this| {
                this.child(
                    icon_button("undo", IconName::Undo2, "Undo")
                        .disabled(!can_undo)
                        .on_click(|_, w, cx| w.dispatch_action(Box::new(Undo), cx)),
                )
                .child(
                    icon_button("redo", IconName::Redo2, "Redo")
                        .disabled(!can_redo)
                        .on_click(|_, w, cx| w.dispatch_action(Box::new(Redo), cx)),
                )
            })
            .when(project.is_some(), |this| this.child(export_menu()))
            .child(
                icon_button("help", Icons::CircleQuestionMark, "Help")
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(Help), cx)),
            )
            .when(project.is_some(), |this| {
                this.child(
                    Button::new("commit")
                        .primary()
                        .small()
                        .label("Commit")
                        .disabled(changed == 0)
                        .on_click(|_, w, cx| w.dispatch_action(Box::new(Commit), cx)),
                )
            })
    }

    fn rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let current = self.screen;
        let has_project = self.session.read(cx).project.is_some();
        div()
            .id("rail")
            .test_support()
            .role(Role::TabList)
            .aria_label("Screens")
            .flex_none()
            .w(look.grid(12))
            .min_h_0()
            .overflow_y_scroll()
            .py(look.grid(2))
            .flex()
            .flex_col()
            .items_center()
            .gap(look.grid(1))
            .bg(look.c(|p| p.surface))
            .border_r_1()
            .border_color(look.c(|p| p.border))
            .children(Screen::ALL.into_iter().map(|screen| {
                let selected = screen == current && (has_project || !screen.needs_project());
                let disabled = screen.needs_project() && !has_project;
                let tip: SharedString = if disabled {
                    format!("{}: open a project first", screen.name()).into()
                } else {
                    screen.name().into()
                };
                div()
                    .relative()
                    .flex_none()
                    .flex()
                    .items_center()
                    .when(selected, |this| {
                        this.child(
                            div()
                                .absolute()
                                .left(-look.grid(2))
                                .w(px(3.))
                                .h(look.grid(5))
                                .rounded_full()
                                .bg(look.c(|p| p.accent)),
                        )
                    })
                    .child(
                        Button::new(SharedString::from(format!(
                            "go-{}",
                            screen.name().to_lowercase()
                        )))
                        .ghost()
                        .icon(
                            gpui_kit::component::Icon::new(screen.icon())
                                .when(selected, |icon| icon.text_color(look.c(|p| p.accent))),
                        )
                        .accessibility_label(screen.name())
                        .tooltip(tip)
                        .disabled(disabled)
                        .aria_selected(selected)
                        .when(selected, |button| button.bg(look.c(|p| p.selection)))
                        .on_click(cx.listener(move |this, _, w, cx| this.go(screen, w, cx))),
                    )
            }))
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        let session = self.session.read(cx);
        let counts = session.summary.as_ref().map(|s| {
            format!(
                "{} tables · {} fields · {} indexes",
                count(s.tables.len() as u64),
                count(s.field_count),
                count(s.index_count)
            )
        });
        let mcp = session.mcp_url.as_ref().map_or("MCP off", |_| "MCP on");
        let busy = session.busy_for().is_some_and(|waited| waited >= SLOW);
        div()
            .id("status-bar")
            .test_support()
            .role(Role::Status)
            .aria_label("Status")
            .flex_none()
            .h(look.grid(7))
            .px(look.grid(3))
            .flex()
            .items_center()
            .gap(look.grid(4))
            .text_xs()
            .text_color(look.c(|p| p.text_muted))
            .bg(look.c(|p| p.surface))
            .border_t_1()
            .border_color(look.c(|p| p.border))
            .children(counts.map(SharedString::from))
            .child(div().flex_1())
            .when(busy, |this| this.child(working(cx)))
            .when(
                self.not_kept_hidden && self.not_kept(cx).is_some(),
                |this| {
                    this.child(
                        div()
                            .id("status-not-kept")
                            .test_support()
                            .role(Role::Button)
                            .aria_label("Show what was not kept")
                            .cursor_pointer()
                            .hover(|s| s.text_color(look.c(|p| p.text)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.not_kept_hidden = false;
                                cx.notify();
                            }))
                            .child("Not kept"),
                    )
                },
            )
            .child(self.connection_status(cx))
            .child(
                div()
                    .id("status-mcp")
                    .test_support()
                    .role(Role::Button)
                    .aria_label(mcp)
                    .cursor_pointer()
                    .hover(|s| s.text_color(look.c(|p| p.text)))
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(GoSettings), cx))
                    .child(mcp),
            )
    }
}

impl Shell {
    /// The state of the connection, and a button that connects again after a failure.
    fn connection_status(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let session = self.session.read(cx);
        let connection = match &session.connection {
            ConnectionState::Disconnected => "Not connected".to_string(),
            ConnectionState::Connecting { name } => format!("Connecting to {name}…"),
            ConnectionState::Connected { name, .. } => format!("Connected to {name}"),
            ConnectionState::Failed { name, .. } if session.is_lost() => format!("Lost {name}"),
            ConnectionState::Failed { name, .. } => format!("Could not connect to {name}"),
        };
        let failed = match &session.connection {
            ConnectionState::Failed { message, .. } => Some(failure_parts(message).0.to_string()),
            _ => None,
        };
        let again = if session.is_lost() {
            "Reconnect"
        } else {
            "Retry"
        };
        div()
            .flex()
            .items_center()
            .gap(look.grid(2))
            .child(
                div()
                    .id("status-connection")
                    .test_support()
                    .role(Role::Button)
                    .aria_label(SharedString::from(connection.clone()))
                    .aria_description(SharedString::from(failed.clone().unwrap_or_default()))
                    .cursor_pointer()
                    .hover(|s| s.text_color(look.c(|p| p.text)))
                    .when(failed.is_some(), |this| {
                        this.text_color(look.c(|p| p.removed))
                    })
                    .on_click(|_, w, cx| w.dispatch_action(Box::new(OpenConnect), cx))
                    .child(SharedString::from(connection)),
            )
            .when(failed.is_some(), |this| {
                this.child(
                    Button::new("status-reconnect")
                        .label(again)
                        .xsmall()
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.session.update(cx, |s, cx| s.reconnect(cx));
                        })),
                )
            })
    }
}

/// That a command works, with a button that stops it.
fn working(cx: &mut Context<Shell>) -> impl IntoElement {
    let look = *Look::global(cx);
    div()
        .flex()
        .items_center()
        .gap(look.grid(2))
        .child("Working…")
        .child(
            Button::new("stop")
                .label("Stop")
                .xsmall()
                .ghost()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.session.update(cx, |s, cx| s.stop(cx));
                })),
        )
}

fn changed_badge(changed: u32, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    let text: SharedString = match changed {
        1 => "1 change".into(),
        n => format!("{n} changes").into(),
    };
    div()
        .id("changed")
        .test_support()
        .role(Role::Status)
        .aria_label(text.clone())
        .flex_none()
        .px(look.grid(2))
        .rounded(look.grid(1))
        .text_xs()
        .bg(look.c(|p| p.hover))
        .text_color(look.c(|p| p.text_muted))
        .cursor_pointer()
        .on_click(|_, w, cx| w.dispatch_action(Box::new(GoChanges), cx))
        .child(text)
}

fn export_menu() -> impl IntoElement {
    icon_button("export", Icons::Download, "Export").dropdown_menu(|menu, _, _| {
        menu.menu("Report of the schema…", Box::new(ExportReport))
            .menu("Report with the findings…", Box::new(ExportReportFindings))
    })
}

fn find_button(stop: &FocusHandle, cx: &App) -> impl IntoElement {
    let look = *Look::global(cx);
    div()
        .id("find")
        .test_support()
        .role(Role::Button)
        .aria_label("Find")
        .aria_keyshortcuts("Control+K")
        .track_focus(stop)
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .max_w(look.grid(90))
        .h(look.grid(7))
        .px(look.grid(3))
        .flex()
        .items_center()
        .gap(look.grid(2))
        .rounded(look.grid(1))
        .border_1()
        .border_color(look.c(|p| p.border))
        .bg(look.c(|p| p.background))
        .text_xs()
        .text_color(look.c(|p| p.text_faint))
        .cursor_pointer()
        .hover(|s| s.border_color(look.c(|p| p.border_strong)))
        .focus_visible(|s| s.border_color(look.c(|p| p.accent)))
        .child(gpui_kit::component::Icon::new(IconName::Search).small())
        .child(div().flex_1().child("Find"))
        .child("Ctrl K")
        .on_click(|_, w, cx| w.dispatch_action(Box::new(OpenPalette), cx))
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.remember_project(window, cx);
        self.announce_connection(cx);
        let look = *Look::global(cx);
        let content = self.content(window, cx);
        let guide_panel = self.guide_panel(window, cx);
        let root = div()
            .id("shell")
            .test_support()
            .key_context(actions::SHELL)
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(look.c(|p| p.background))
            .text_color(look.c(|p| p.text))
            .text_size(gpui_kit::rems(0.8125));
        let root = self.register_actions(root, cx);
        let root = self.register_field_actions(root, cx);
        let root = self.register_view_actions(root, cx);
        let root = self.register_table_actions(root, cx);
        root.on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
            if let Some(path) = paths.paths().first() {
                this.open_path(path, window, cx);
            }
        }))
        .child(self.title_bar(cx))
        .children(self.save_banner(cx))
        .children(self.not_kept_banner(cx))
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(self.rail(cx))
                .child(self.screen_region(content, cx))
                .children(guide_panel),
        )
        .child(self.status_bar(cx))
        .children(self.live_regions())
        .when(self.palette_open, |this| {
            this.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .justify_center()
                    .pt(look.grid(16))
                    .px(look.grid(4))
                    .bg(gpui_kit::black().opacity(0.25))
                    .on_mouse_down(
                        gpui_kit::MouseButton::Left,
                        cx.listener(|this, _, w, cx| {
                            this.close_palette(w, cx);
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .w_full()
                            .max_w(look.grid(150))
                            .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation()
                            })
                            .child(self.palette.clone()),
                    ),
            )
        })
    }
}

/// What runs after the person agrees to leave.
type Then = Rc<dyn Fn(&mut Window, &mut App)>;

/// What the question about a working copy that could not be saved says.
fn give_up_text(applying: bool, leave: &str) -> &'static str {
    match (applying, leave) {
        (true, "Quit") => {
            "Your changes could not be saved, and an apply runs: quitting ends it in the middle of a step. Export the working copy as a .df file first, or quit and lose the changes."
        }
        (false, "Quit") => {
            "Your changes could not be saved. Export the working copy as a .df file first, or quit and lose them."
        }
        (_, _) => {
            "Your changes could not be saved. Export the working copy as a .df file first, or go on and lose them."
        }
    }
}

/// Asks what to do with a `.df` file whose project was made before.
fn ask_existing(
    window: &mut Window,
    cx: &mut App,
    session: Entity<Session>,
    path: String,
    df: String,
) {
    let name = |path: &str| {
        let name = Path::new(path).file_name();
        name.map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
    };
    let title = format!("{} is already there", name(&path));
    let text = SharedString::from(format!("Load {} into its working copy?", name(&df)));
    window.open_dialog(cx, move |dialog, _, cx| {
        let look = *Look::global(cx);
        let (to_open, to_load) = (session.clone(), session.clone());
        let (open_path, path, df) = (path.clone(), path.clone(), df.clone());
        let open = Button::new("existing-open").label("Only open").on_click(
            move |_, window: &mut Window, cx: &mut App| {
                to_open.update(cx, |session, cx| session.open(open_path.clone(), cx));
                window.close_dialog(cx);
            },
        );
        dialog
            .title(title.clone())
            .w(look.grid(120))
            .child(
                div()
                    .id("existing-text")
                    .test_support()
                    .aria_label(text.clone())
                    .text_sm()
                    .child(text.clone()),
            )
            .footer(
                DialogFooter::new()
                    .child(DialogClose::new().trigger(|b| b.label("Cancel").ghost()))
                    .child(open)
                    .child(
                        DialogAction::new().child(
                            Button::new("existing-load")
                                .label("Open and load")
                                .primary(),
                        ),
                    ),
            )
            .on_ok(move |_, _, cx| {
                to_load.update(cx, |session, cx| {
                    session.open_with(path.clone(), df.clone(), cx);
                });
                true
            })
    });
}

/// Asks whether a `.df` file that would remove objects is added to the working copy or replaces it.
fn ask_removes(
    window: &mut Window,
    cx: &mut App,
    session: Entity<Session>,
    path: String,
    message: String,
) {
    let text = SharedString::from(message);
    window.open_dialog(cx, move |dialog, _, cx| {
        let look = *Look::global(cx);
        let (to_add, to_replace) = (session.clone(), session.clone());
        let (add_path, replace_path) = (path.clone(), path.clone());
        let add = Button::new("import-add").label("Add").on_click(
            move |_, window: &mut Window, cx: &mut App| {
                to_add.update(cx, |session, cx| {
                    session.import_df(add_path.clone(), ImportMode::Add, cx);
                });
                window.close_dialog(cx);
            },
        );
        let replace = Button::new("import-replace")
            .label("Replace")
            .danger()
            .on_click(move |_, window: &mut Window, cx: &mut App| {
                to_replace.update(cx, |session, cx| {
                    session.import_df(replace_path.clone(), ImportMode::Replace, cx);
                });
                window.close_dialog(cx);
            });
        dialog
            .title("Add or replace?")
            .w(look.grid(120))
            .child(
                div()
                    .id("import-text")
                    .test_support()
                    .aria_label(text.clone())
                    .text_sm()
                    .child(text.clone()),
            )
            .footer(
                DialogFooter::new()
                    .child(DialogClose::new().trigger(|b| b.label("Cancel").ghost()))
                    .child(add)
                    .child(replace),
            )
    });
}

/// Asks before the working copy that could not be saved is lost. **Leave**
/// tells the engine that the person gave it up, and then runs `then`.
fn ask_give_up(
    window: &mut Window,
    cx: &mut App,
    session: Entity<Session>,
    (text, leave): (&'static str, &'static str),
    then: Then,
) {
    let handle = window.window_handle();
    window.open_dialog(cx, move |dialog, _, cx| {
        let look = *Look::global(cx);
        let (session, then) = (session.clone(), then.clone());
        dialog
            .title("Leave without your changes?")
            .w(look.grid(120))
            .child(
                div()
                    .id("give-up-text")
                    .test_support()
                    .aria_label(text)
                    .text_sm()
                    .child(text),
            )
            .footer(
                DialogFooter::new()
                    .child(DialogClose::new().trigger(|b| b.label("Keep open").ghost()))
                    .child(DialogAction::new().child(Button::new("give-up").label(leave).danger())),
            )
            .on_ok(move |_, _, cx| {
                let (then, handle) = (then.clone(), handle);
                session.update(cx, |session, cx| {
                    session.send(Command::GiveUpChanges, cx, move |_, _, cx| {
                        cx.defer(move |cx| {
                            handle.update(cx, |_, window, cx| then(window, cx)).ok();
                        });
                    });
                });
                true
            })
    });
}
