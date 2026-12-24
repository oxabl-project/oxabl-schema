//! The window of oxabl-schema.
//!
//! [`Shell`] is the whole window. Each screen sends commands through the
//! [`session::Session`] it shares with the others.

pub mod actions;
mod assets;
pub mod mcp;
pub mod screens;
pub mod session;
pub mod settings;
mod shell;
pub mod theme;
pub mod widgets;

use std::path::PathBuf;
use std::time::Instant;

use gpui_kit::{
    App, AppContext as _, Bounds, TaskExt as _, TitlebarOptions, WindowBounds, WindowOptions, px,
    size,
};
use oxabl_schema_engine::Client;

pub use assets::AppAssets;
pub use shell::Shell;

/// How the window starts.
pub struct Options {
    /// A project or a `.df` file to open after the first frame.
    pub file: Option<PathBuf>,
    /// The settings file. `None` keeps nothing between runs.
    pub settings: Option<PathBuf>,
    pub started: Instant,
    /// Prints how long the window took to show.
    pub trace: bool,
}

impl Options {
    /// Options that keep nothing on disk, for tests.
    #[must_use]
    pub fn ephemeral() -> Options {
        Options {
            file: None,
            settings: None,
            started: Instant::now(),
            trace: false,
        }
    }
}

/// Sets up the components, the theme and the shortcuts. Call it once.
pub fn init(cx: &mut App) {
    gpui_kit::init(cx);
    actions::bind(cx);
}

/// Runs the app until its window closes.
pub fn run(options: Options, client: Client) {
    let started = options.started;
    let trace = options.trace;
    let mark = move |stage: &str| {
        if trace {
            eprintln!("{stage} after {} ms", started.elapsed().as_millis());
        }
    };
    mark("platform");
    gpui_kit::application()
        .with_assets(AppAssets)
        .run(move |cx| {
            mark("loop");
            init(cx);
            mark("components");
            let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
            let window = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(640.), px(480.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("oxabl-schema".into()),
                    ..TitlebarOptions::default()
                }),
                app_id: Some("oxabl-schema".into()),
                ..WindowOptions::default()
            };
            gpui_kit::open_window(window, cx, move |window, cx| {
                mark("window");
                let shell = cx.new(|cx| Shell::new(client, options, window, cx));
                mark("shell");
                shell
            })
            .detach_and_log_err(cx);
            theme::follow_system_contrast(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
        });
}
