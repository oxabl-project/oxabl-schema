//! Screenshots of the window in its main states, through the real renderer.
//!
//! Run with `cargo test -p oxabl-schema --test shots -- <directory>`. It needs
//! a GPU or a software Vulkan driver, so it is not part of the test suite.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, HeadlessAppContext, Pixels, Size, base::Root, px,
    size,
};
use oxabl_schema_app::session::Selected;
use oxabl_schema_app::{AppAssets, Options, Shell, theme};
use oxabl_schema_engine::synthetic::{MemoryWorld, memory_parts, schema_df};
use oxabl_schema_engine::{Client, MemoryShelf};

const SP2K: &str = include_str!("../../image/tests/fixtures/sp2k.df");

struct Run {
    cx: HeadlessAppContext,
    directory: PathBuf,
}

impl Run {
    fn open(&mut self, size: Size<Pixels>, df: &str) -> (AnyWindowHandle, Entity<Shell>) {
        let world = MemoryWorld::new();
        world.put("/work/schema.df", df.as_bytes());
        let client = Client::start(memory_parts(&world, &MemoryShelf::new()));
        let settings = self.directory.join("config").join("settings.json");
        let mut shell = None;
        let handle = self
            .cx
            .open_window(size, |window, cx| {
                let mut options = Options::ephemeral();
                options.settings = Some(settings.clone());
                let view = cx.new(|cx| Shell::new(client, options, window, cx));
                shell = Some(view.clone());
                cx.new(|cx| Root::new(view, window, cx))
            })
            .unwrap_or_else(|error| panic!("the window opens: {error}"));
        self.cx.run_until_parked();
        (
            handle.into(),
            shell.unwrap_or_else(|| panic!("the window ran its builder")),
        )
    }

    fn settle(&mut self) {
        for _ in 0..20 {
            self.cx.advance_clock(std::time::Duration::from_millis(20));
            self.cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    fn shot(&mut self, handle: AnyWindowHandle, name: &str) {
        self.settle();
        self.cx
            .update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap_or_else(|error| panic!("the window is open: {error}"));
        let image = self
            .cx
            .capture_screenshot(handle)
            .unwrap_or_else(|error| panic!("the renderer works: {error}"));
        let path = self.directory.join(format!("{name}.png"));
        image
            .save(&path)
            .unwrap_or_else(|error| panic!("the screenshot is written: {error}"));
        println!("{}", path.display());
    }

    fn create(&mut self, shell: &Entity<Shell>) {
        self.cx.update(|cx| {
            let session = shell.read(cx).session().clone();
            session.update(cx, |s, cx| {
                s.create(
                    "/work/schema.oxs".into(),
                    Some("/work/schema.df".into()),
                    cx,
                );
            });
        });
        self.settle();
    }

    fn select(&mut self, shell: &Entity<Shell>, table: &str) {
        self.cx.update(|cx| {
            let session = shell.read(cx).session().clone();
            session.update(cx, |s, cx| {
                s.select(Some(Selected::Table(table.into())), cx)
            });
        });
        self.settle();
    }

    fn act(
        &mut self,
        handle: AnyWindowHandle,
        act: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App),
    ) {
        self.cx
            .update_window(handle, |_, window, cx| act(window, cx))
            .unwrap_or_else(|error| panic!("the window is open: {error}"));
    }

    fn tab(&mut self, handle: AnyWindowHandle, label: &str) {
        self.act(handle, |window, cx| {
            let path = window.find_by_label(label).path().to_vec();
            if let Some(id) = path.last().cloned() {
                window.click(id, cx);
            }
        });
    }

    fn look(&mut self, dark: bool, scale: u16, contrast: theme::Contrast) {
        let appearance = if dark {
            theme::Appearance::Dark
        } else {
            theme::Appearance::Light
        };
        self.cx.update(|cx| {
            theme::apply(appearance, scale, None, cx);
            theme::set_contrast(Some(contrast), None, cx);
        });
    }

    fn dark(&mut self, dark: bool) {
        let appearance = if dark {
            theme::Appearance::Dark
        } else {
            theme::Appearance::Light
        };
        self.cx.update(|cx| theme::apply(appearance, 100, None, cx));
    }
}

fn long_names() -> String {
    let mut text = String::new();
    for n in 0..30 {
        let name = format!("customer-shipping-address-history-archive-{n:02}");
        text.push_str(&format!(
            "ADD TABLE \"{name}\"\n  LABEL \"A table with a long label that does not fit in the panel\"\n\n\
             ADD FIELD \"the-delivery-instructions-for-the-courier\" OF \"{name}\" AS character\n  \
             FORMAT \"x(200)\"\n  INITIAL \"\"\n  LABEL \"Delivery instructions for the courier, as typed by the customer\"\n  ORDER 10\n\n"
        ));
    }
    text
}

fn main() {
    let directory = std::env::args()
        .skip(1)
        .find(|a| !a.starts_with('-'))
        .map_or_else(|| PathBuf::from("shots"), PathBuf::from);
    std::fs::create_dir_all(&directory)
        .unwrap_or_else(|error| panic!("the directory is made: {error}"));
    let cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(AppAssets),
        gpui_kit::platform::current_headless_renderer,
    );
    let mut run = Run { cx, directory };
    run.cx.update(|cx| {
        oxabl_schema_app::init(cx);
        cx.set_reduce_motion(true);
    });
    let started = Instant::now();
    if std::env::args().any(|a| a == "--screens") {
        screens_part(&mut run);
        println!("done in {} ms", started.elapsed().as_millis());
        return;
    }
    if std::env::args().any(|a| a == "--folders") {
        folders_part(&mut run);
        println!("done in {} ms", started.elapsed().as_millis());
        return;
    }
    if std::env::args().any(|a| a == "--overview") {
        overview_part(&mut run);
        println!("done in {} ms", started.elapsed().as_millis());
        return;
    }
    if std::env::args().any(|a| a == "--choose") {
        choose_part(&mut run);
        println!("done in {} ms", started.elapsed().as_millis());
        return;
    }
    states(&mut run);
    overview_part(&mut run);
    screens_part(&mut run);
    second_part(&mut run);
    third_part(&mut run);
    choose_part(&mut run);
    folders_part(&mut run);
    println!("done in {} ms", started.elapsed().as_millis());
}

fn states(run: &mut Run) {
    let wide = size(px(1440.), px(900.));
    let (handle, shell) = run.open(wide, SP2K);
    run.shot(handle, "start-light");
    run.dark(true);
    run.shot(handle, "start-dark");
    run.dark(false);
    run.create(&shell);
    run.shot(handle, "schema-empty-light");
    run.select(&shell, "Customer");
    run.shot(handle, "schema-customer-light");
    run.cx
        .update_window(handle, |_, window, cx| {
            window.click(gpui_kit::ElementId::NamedInteger("cell-3".into(), 2), cx);
            window.click(gpui_kit::ElementId::NamedInteger("cell-3".into(), 2), cx);
        })
        .ok();
    run.shot(handle, "schema-editing-light");
    run.dark(true);
    run.shot(handle, "schema-customer-dark");
    run.dark(false);
    run.act(handle, |window, cx| {
        window.press("escape", cx);
        window.press("ctrl-k", cx);
        window.input("cust", cx);
    });
    run.shot(handle, "palette-light");
    run.act(handle, |window, cx| window.press("escape", cx));
    run.act(handle, |window, cx| window.press("escape", cx));
    run.tab(handle, "Indexes");
    run.shot(handle, "schema-indexes-light");
    run.tab(handle, "Text");
    run.dark(true);
    run.shot(handle, "schema-text-dark");
    run.dark(false);

    let (handle, shell) = run.open(size(px(640.), px(480.)), SP2K);
    run.create(&shell);
    run.select(&shell, "Order");
    run.shot(handle, "schema-narrow-light");

    let (handle, shell) = run.open(size(px(2560.), px(1440.)), &schema_df(2_000, 40, 7));
    run.create(&shell);
    run.select(&shell, "tab00042");
    run.shot(handle, "schema-2000-wide");

    let (handle, shell) = run.open(size(px(1100.), px(700.)), &long_names());
    run.create(&shell);
    run.select(&shell, "customer-shipping-address-history-archive-03");
    run.dark(true);
    run.shot(handle, "schema-long-names-dark");
    run.dark(false);
}

fn second_part(run: &mut Run) {
    let wide = size(px(1440.), px(900.));
    let (handle, shell) = run.open(wide, SP2K);
    run.create(&shell);
    run.select(&shell, "Customer");
    run.act(handle, |window, cx| window.press("f1", cx));
    run.shot(handle, "guide-panel-light");
    run.act(handle, |window, cx| window.click("go-guide", cx));
    run.dark(true);
    run.shot(handle, "guide-dark");
    run.dark(false);
    run.act(handle, |window, cx| {
        window.click("guide-search", cx);
        window.input("password", cx);
    });
    run.shot(handle, "guide-search-light");
    run.act(handle, |window, cx| window.click("status-connection", cx));
    run.shot(handle, "connect-light");
    run.act(handle, |window, cx| {
        window.click("connect-name", cx);
        window.input("sports", cx);
        window.click("connect-place-container", cx);
        window.click("connect-container", cx);
        window.input("openedge", cx);
        window.click("connect-database", cx);
        window.input("/data/sports", cx);
        window.click("connect-password", cx);
        window.input("OE_PASSWORD", cx);
    });
    run.dark(true);
    run.shot(handle, "connect-container-dark");
    run.dark(false);
    run.act(handle, |window, cx| window.click("connect-cancel", cx));
    run.act(handle, |window, cx| window.click("go-settings", cx));
    run.act(handle, |window, cx| window.click("mcp-on", cx));
    for _ in 0..50 {
        run.settle();
    }
    run.shot(handle, "settings-light");
    run.dark(true);
    run.shot(handle, "settings-dark");
    run.dark(false);
    run.act(handle, |window, cx| window.click("mcp-on", cx));

    let (handle, shell) = run.open(size(px(640.), px(480.)), SP2K);
    run.create(&shell);
    run.select(&shell, "Order");
    run.act(handle, |window, cx| window.press("f1", cx));
    run.shot(handle, "guide-panel-narrow");
    let (handle, _) = run.open(size(px(900.), px(600.)), SP2K);
    run.shot(handle, "start-disabled-rail");
}

fn third_part(run: &mut Run) {
    use theme::Contrast::{High, Normal};
    let (handle, shell) = run.open(size(px(1280.), px(800.)), SP2K);
    run.look(false, 200, Normal);
    run.shot(handle, "big-start");
    run.create(&shell);
    run.select(&shell, "Customer");
    run.shot(handle, "big-schema");
    // With the note there, the settings are below the edge of the rail, which scrolls.
    run.act(handle, |window, cx| window.click("not-kept-hide", cx));
    run.act(handle, |window, cx| window.click("go-settings", cx));
    run.shot(handle, "big-settings");
    run.act(handle, |window, cx| window.click("go-guide", cx));
    run.shot(handle, "big-guide");
    run.act(handle, |window, cx| window.click("status-connection", cx));
    run.shot(handle, "big-connect");
    run.act(handle, |window, cx| window.click("connect-cancel", cx));
    run.look(false, 100, High);
    run.act(handle, |window, cx| window.click("go-schema", cx));
    run.act(handle, |window, cx| {
        for _ in 0..3 {
            window.press("tab", cx);
        }
    });
    run.shot(handle, "high-light-focus");
    run.look(true, 100, High);
    run.shot(handle, "high-dark-focus");
    run.look(true, 100, Normal);
    run.act(handle, |window, cx| {
        window.click("object-list", cx);
        window.press("enter", cx);
    });
    run.shot(handle, "focus-dark-grid");
    run.look(false, 100, Normal);
    run.act(handle, |window, cx| {
        window.press("shift-tab", cx);
        window.press("shift-tab", cx);
    });
    run.shot(handle, "focus-light");
}

/// Settings, scrolled to the folders that an assistant may use, with one folder there and one gone.
fn folders_part(run: &mut Run) {
    let file = run.directory.join("config").join("settings.json");
    std::fs::create_dir_all(file.parent().unwrap_or(&file))
        .unwrap_or_else(|error| panic!("the settings folder is made: {error}"));
    for (width, tag) in [(1280., "1280"), (800., "800")] {
        std::fs::write(
            &file,
            r#"{"mcp_folders": ["/tmp", "/home/you/old-schemas"]}"#,
        )
        .unwrap_or_else(|error| panic!("the settings are written: {error}"));
        let (handle, _) = run.open(size(px(width), px(800.)), SP2K);
        run.act(handle, |window, cx| window.click("go-settings", cx));
        run.act(handle, |window, cx| window.click("mcp-on", cx));
        for _ in 0..50 {
            run.settle();
        }
        run.act(handle, |window, cx| {
            for _ in 0..40 {
                window.render_frame(cx);
                let input = window.find("mcp-folder-input");
                if input.bounds().origin.y + input.bounds().size.height < px(720.) {
                    break;
                }
                window.scroll(
                    "settings",
                    gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-100.))),
                    cx,
                );
            }
        });
        run.shot(handle, &format!("settings-folders-light-{tag}"));
        run.dark(true);
        run.shot(handle, &format!("settings-folders-dark-{tag}"));
        run.dark(false);
        run.act(handle, |window, cx| {
            window.scroll(
                "settings",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(4000.))),
                cx,
            );
            window.render_frame(cx);
            window.click("mcp-on", cx);
        });
        run.settle();
    }
}

fn choose_fields(run: &mut Run, handle: AnyWindowHandle) {
    run.act(handle, |window, cx| {
        window.click(gpui_kit::ElementId::NamedInteger("cell-3".into(), 3), cx);
        window.press("shift-down", cx);
        window.press("shift-down", cx);
        window.press("ctrl-down", cx);
        window.press("ctrl-down", cx);
        window.press("ctrl-space", cx);
    });
}

fn choose_part(run: &mut Run) {
    let (handle, shell) = run.open(size(px(1440.), px(900.)), SP2K);
    run.create(&shell);
    run.select(&shell, "Customer");
    choose_fields(run, handle);
    run.shot(handle, "choose-light");
    run.dark(true);
    run.shot(handle, "choose-dark");
    run.dark(false);
    run.act(handle, |window, cx| window.click("table-more", cx));
    run.shot(handle, "more-menu-light");
    run.act(handle, |window, cx| window.press("escape", cx));

    let (handle, shell) = run.open(size(px(640.), px(480.)), SP2K);
    run.create(&shell);
    run.select(&shell, "Customer");
    choose_fields(run, handle);
    run.shot(handle, "choose-narrow-light");
}

fn overview_part(run: &mut Run) {
    let (handle, shell) = run.open(size(px(1440.), px(900.)), SP2K);
    run.create(&shell);
    run.shot(handle, "overview-light");
    run.dark(true);
    run.shot(handle, "overview-dark");
    run.dark(false);
    run.select(&shell, "Order");
    run.shot(handle, "joins-light");
    run.dark(true);
    run.shot(handle, "joins-dark");
    run.dark(false);
    run.act(handle, |window, cx| window.click("table-more", cx));
    run.shot(handle, "more-menu-snippets-light");
    run.act(handle, |window, cx| window.press("escape", cx));
    run.act(handle, |window, cx| window.press("ctrl-shift-t", cx));
    run.settle();
    run.act(handle, |window, cx| window.click("go-overview", cx));
    run.shot(handle, "overview-changes-light");
    run.dark(true);
    run.shot(handle, "overview-changes-dark");
    run.dark(false);

    let (handle, shell) = run.open(size(px(800.), px(600.)), SP2K);
    run.create(&shell);
    run.shot(handle, "overview-800");
    run.look(false, 200, theme::Contrast::Normal);
    run.shot(handle, "overview-800-big");
    run.look(false, 100, theme::Contrast::Normal);
    run.select(&shell, "Order");
    run.act(handle, |window, cx| window.click("table-more", cx));
    run.shot(handle, "narrow-more-menu");
    run.act(handle, |window, cx| window.press("escape", cx));

    let (handle, shell) = run.open(size(px(2560.), px(1440.)), &schema_df(2_000, 40, 7));
    run.create(&shell);
    for _ in 0..30 {
        run.settle();
    }
    run.shot(handle, "overview-2000-wide");

    let (handle, shell) = run.open(size(px(1100.), px(700.)), &long_names());
    run.create(&shell);
    run.shot(handle, "overview-long-names");
    run.select(&shell, "customer-shipping-address-history-archive-03");
    run.shot(handle, "long-names-light");
}

fn edit(run: &mut Run, shell: &Entity<Shell>, edits: Vec<oxabl_schema_api::Edit>) {
    run.cx.update(|cx| {
        let session = shell.read(cx).session().clone();
        session.update(cx, |s, cx| s.edit(edits, cx));
    });
    run.settle();
}

fn field(table: &str, name: &str) -> oxabl_schema_api::ObjectName {
    oxabl_schema_api::ObjectName {
        kind: oxabl_schema_api::ObjectKind::Field,
        table: Some(table.into()),
        name: name.into(),
    }
}

fn screens_part(run: &mut Run) {
    use oxabl_schema_api::Edit;
    for (width, height, tag) in [(1280., 800., "1280"), (800., 600., "800")] {
        let (handle, shell) = run.open(size(px(width), px(height)), SP2K);
        run.create(&shell);
        edit(
            run,
            &shell,
            vec![Edit::Remove {
                object: field("Customer", "Address2"),
            }],
        );
        run.cx.update(|cx| {
            let session = shell.read(cx).session().clone();
            session.update(cx, |s, cx| {
                s.commit("Drop the second address".into(), None, cx)
            });
        });
        run.settle();
        edit(
            run,
            &shell,
            vec![Edit::Rename {
                object: field("Customer", "Phone"),
                new_name: "PhoneNumber".into(),
            }],
        );
        run.act(handle, |window, cx| window.click("go-changes", cx));
        run.shot(handle, &format!("changes-{tag}-light"));
        run.dark(true);
        run.shot(handle, &format!("changes-{tag}-dark"));
        run.dark(false);
        run.act(handle, |window, cx| window.click("go-versions", cx));
        run.shot(handle, &format!("versions-{tag}-light"));
        run.act(handle, |window, cx| window.click("go-migration", cx));
        for _ in 0..10 {
            run.settle();
        }
        run.shot(handle, &format!("migration-{tag}-light"));
        run.dark(true);
        run.shot(handle, &format!("migration-{tag}-dark"));
        run.dark(false);
    }
}
