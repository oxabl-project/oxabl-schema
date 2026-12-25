//! The Data and Health screens against a real OpenEdge database, with
//! screenshots and times. It runs only when asked:
//!
//! `cargo test -p oxabl-schema --test shots_openedge -- <directory>`
//!
//! with a GPU or a software Vulkan driver, and the variables of the opt-in
//! tests of the link: `OXS_OPENEDGE_EXEC` (a JSON array of words that run a
//! command where OpenEdge is), `OXS_OPENEDGE_SCRATCH` (a folder there that
//! this program may fill and empty) and `OXS_OPENEDGE_DLC`.
//!
//! It makes a served UTF-8 database of three tables with a word index, an
//! array, dates, decimals, unknown values and long text, loads it from a
//! second session, holds a lock that a third session waits for, and stops
//! the servers at the end.

use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command as Process, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, Entity, HeadlessAppContext, Role, base::Root, px,
    size,
};
use oxabl_schema_api::{
    Access, Command, Connection, FilterOp, Reply, RowFilter, RowQuery, SearchQuery,
};
use oxabl_schema_app::{AppAssets, Options, Shell, theme};
use oxabl_schema_engine::synthetic::MemoryWorld;
use oxabl_schema_engine::{Client, MemoryShelf, Parts};
use oxabl_schema_link::AblDialer;

const SCHEMA: &str = include_str!("openedge/shop.df");
const FILL: &str = include_str!("openedge/fill.p");
const LOAD: &str = include_str!("openedge/load.p");
const HOLD: &str = include_str!("openedge/hold.p");
const WAIT: &str = include_str!("openedge/wait.p");
const UTF8: &str = "-cpinternal UTF-8 -cpstream UTF-8";

struct Place {
    exec: Vec<String>,
    folder: String,
    dlc: String,
}

impl Place {
    fn from_env() -> Place {
        let read = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
        let exec: Vec<String> = serde_json::from_str(&read("OXS_OPENEDGE_EXEC"))
            .unwrap_or_else(|e| panic!("OXS_OPENEDGE_EXEC is a JSON array of words: {e}"));
        Place {
            exec,
            folder: format!("{}/data-shop", read("OXS_OPENEDGE_SCRATCH")),
            dlc: read("OXS_OPENEDGE_DLC"),
        }
    }

    /// Runs a script there, with `input` on its standard input.
    fn shell(&self, script: &str, input: &str) -> String {
        let mut words = self.exec.clone();
        words.extend(["sh".into(), "-c".into(), script.into()]);
        let mut child = Process::new(&words[0])
            .args(&words[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("the command starts: {e}"));
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(input.as_bytes())
                .unwrap_or_else(|e| panic!("the input is written: {e}"));
        }
        let output = child
            .wait_with_output()
            .unwrap_or_else(|e| panic!("the command ends: {e}"));
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            output.status.success(),
            "{script}: {text}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        text
    }

    fn put(&self, name: &str, text: &str) {
        self.shell(&format!("cat > {}/{name}", self.folder), text);
    }

    fn make_database(&self) {
        let (f, d) = (&self.folder, &self.dlc);
        self.shell(&format!("rm -rf {f} && mkdir -p {f}"), "");
        self.put("shop.df", SCHEMA);
        for (name, text) in [
            ("fill.p", FILL),
            ("load.p", LOAD),
            ("hold.p", HOLD),
            ("wait.p", WAIT),
        ] {
            self.put(name, text);
        }
        self.shell(
            &format!(
                "set -e; cd {f}; printf 'b .\\nd \"Schema Area\":6,32;1 .\\nd \"Data\":7,64;8 .\\nd \"Index\":8,32;8 .\\n' > shop.st; \
                 {d}/bin/prostrct create shop shop.st -blocksize 4096 >/dev/null; \
                 {d}/bin/procopy {d}/prolang/utf/empty4 shop >/dev/null; \
                 echo 'RUN prodict/load_df.p (\"shop.df\").' > schema.p; \
                 {d}/bin/_progres -b -db shop -1 {UTF8} -p schema.p; test ! -f shop.e; \
                 {d}/bin/_progres -b -db shop -1 {UTF8} -p fill.p; \
                 {d}/bin/proserve shop -tablerangesize 2 -indexrangesize 4 >/dev/null"
            ),
            "",
        );
    }

    /// Starts the load and the two sessions of the lock, detached.
    fn start_work(&self) {
        let (f, d) = (&self.folder, &self.dlc);
        self.shell(
            &format!(
                "cd {f}; for p in load hold; do setsid nohup {d}/bin/_progres -b shop {UTF8} -p $p.p > $p.log 2>&1 & done; \
                 sleep 2; setsid nohup {d}/bin/_progres -b shop {UTF8} -p wait.p > wait.log 2>&1 &"
            ),
            "",
        );
    }

    fn stop(&self) {
        let (f, d) = (&self.folder, &self.dlc);
        self.shell(
            &format!(
                "cd {f} && timeout 60 {d}/bin/proshut shop -by >/dev/null; cd / && rm -rf {f}"
            ),
            "",
        );
    }

    fn connection(&self) -> Connection {
        let mut command = self.exec.clone();
        let script = format!(
            "cd {f} && F={{program}}; head -c {{program_bytes}} > \"$F\" && {d}/bin/_progres -b shop {UTF8} -p \"$F\"; rm -f \"$F\"",
            f = self.folder,
            d = self.dlc,
        );
        command.extend(["sh".into(), "-c".into(), script]);
        Connection {
            name: "shop".into(),
            command,
            directory: None,
            runtime_directory: Some(self.folder.clone()),
            access: Access::ReadOnly,
            scratch_command: Vec::new(),
        }
    }
}

struct Run {
    cx: HeadlessAppContext,
    directory: PathBuf,
}

impl Run {
    fn settle(&mut self) {
        for _ in 0..30 {
            self.cx.advance_clock(Duration::from_millis(100));
            self.cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn shot(&mut self, handle: AnyWindowHandle, name: &str) {
        self.settle();
        self.cx
            .update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap_or_else(|e| panic!("the window is open: {e}"));
        let image = self
            .cx
            .capture_screenshot(handle)
            .unwrap_or_else(|e| panic!("the renderer works: {e}"));
        let path = self.directory.join(format!("{name}.png"));
        image
            .save(&path)
            .unwrap_or_else(|e| panic!("the screenshot is written: {e}"));
        println!("{}", path.display());
    }

    fn act(
        &mut self,
        handle: AnyWindowHandle,
        act: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App),
    ) {
        self.cx
            .update_window(handle, |_, window, cx| act(window, cx))
            .unwrap_or_else(|e| panic!("the window is open: {e}"));
        self.settle();
    }

    /// Waits up to a minute for the window to show something.
    fn wait(
        &mut self,
        handle: AnyWindowHandle,
        what: &str,
        ready: impl Fn(&gpui_kit::Window) -> bool,
    ) {
        let started = Instant::now();
        loop {
            self.settle();
            let done = self
                .cx
                .update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    ready(window)
                })
                .unwrap_or(false);
            if done {
                return;
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "timed out waiting for {what}"
            );
        }
    }

    fn pick(&mut self, handle: AnyWindowHandle, option: &str) {
        let option = option.to_string();
        let find = move |window: &gpui_kit::Window| {
            window
                .elements()
                .into_iter()
                .find(|e| {
                    e.role() == Some(Role::ListItem)
                        && e.label() == Some(option.as_str())
                        && e.path().iter().any(|id| {
                            matches!(id, ElementId::NamedInteger(n, _) if n.as_ref() == "select-popup")
                        })
                })
                .and_then(|e| e.path().last().cloned())
        };
        let probe = find.clone();
        self.wait(handle, "an option", move |window| probe(window).is_some());
        self.act(handle, move |window, cx| {
            if let Some(id) = find(window) {
                window.click(id, cx);
            }
        });
    }
}

fn label(window: &gpui_kit::Window, id: impl Into<ElementId>) -> String {
    window
        .try_find(id)
        .and_then(|e| e.label().map(str::to_string))
        .unwrap_or_default()
}

fn main() {
    let place = Place::from_env();
    let directory = std::env::args()
        .skip(1)
        .find(|a| !a.starts_with('-'))
        .map_or_else(|| PathBuf::from("shots"), PathBuf::from);
    std::fs::create_dir_all(&directory).unwrap_or_else(|e| panic!("the directory is made: {e}"));
    let started = Instant::now();
    place.make_database();
    println!("database made in {} ms", started.elapsed().as_millis());
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&place, directory)));
    place.stop();
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

fn run(place: &Place, directory: PathBuf) {
    let world = MemoryWorld::new();
    world.put("/work/shop.df", SCHEMA.as_bytes());
    let client = Client::start(Parts {
        world: Box::new(world),
        shelf: Box::new(MemoryShelf::new()),
        dialer: Box::new(AblDialer::new()),
    });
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
    let window_client = client.clone();
    let mut shell: Option<Entity<Shell>> = None;
    let handle = run
        .cx
        .open_window(size(px(1440.), px(900.)), |window, cx| {
            let mut options = Options::ephemeral();
            options.file = Some("/work/shop.df".into());
            let view = cx.new(|cx| Shell::new(window_client, options, window, cx));
            shell = Some(view.clone());
            cx.new(|cx| Root::new(view, window, cx))
        })
        .unwrap_or_else(|e| panic!("the window opens: {e}"))
        .into();
    run.settle();
    let connection = place.connection();
    client
        .call(Command::SaveConnection { connection })
        .unwrap_or_else(|e| panic!("the connection is saved: {e}"));
    client
        .call(Command::Connect {
            name: "shop".into(),
        })
        .unwrap_or_else(|e| panic!("the database answers: {e}"));
    times(&client);
    data(&mut run, handle);
    place.start_work();
    health(&mut run, handle, &client);
}

/// Times a page, a word search and a scan search, the best of three.
fn times(client: &Client) {
    let best = |command: &Command| {
        (0..3)
            .map(|_| {
                let start = Instant::now();
                client
                    .call(command.clone())
                    .unwrap_or_else(|e| panic!("{command:?}: {e}"));
                start.elapsed()
            })
            .min()
            .unwrap_or_default()
    };
    let page = Command::Rows {
        query: RowQuery {
            table: "Customer".into(),
            limit: 200,
            ..RowQuery::default()
        },
    };
    let indexed = Command::Rows {
        query: RowQuery {
            table: "Customer".into(),
            limit: 200,
            filters: vec![RowFilter {
                field: "City".into(),
                op: FilterOp::Equals,
                value: Some("Zürich".into()),
            }],
            ..RowQuery::default()
        },
    };
    let scan = Command::Rows {
        query: RowQuery {
            table: "Event".into(),
            limit: 200,
            filters: vec![RowFilter {
                field: "Note".into(),
                op: FilterOp::Contains,
                value: Some("rare".into()),
            }],
            ..RowQuery::default()
        },
    };
    let word = Command::SearchRows {
        query: SearchQuery {
            text: "red paint".into(),
            tables: vec!["Customer".into()],
            limit: 1_000,
        },
    };
    let scan_search = Command::SearchRows {
        query: SearchQuery {
            text: "rare".into(),
            tables: vec!["Event".into()],
            limit: 1_000,
        },
    };
    if let Ok(Reply::Rows(page)) = client.call(scan.clone()) {
        println!(
            "scan filter: {} rows, scan {}, partial {}",
            page.rows.len(),
            page.scan,
            page.partial
        );
    }
    println!("page of 200 rows      {:?}", best(&page));
    println!("indexed filter        {:?}", best(&indexed));
    println!("scan filter, 100,000  {:?}", best(&scan));
    println!("word search           {:?}", best(&word));
    println!("scan search, 100,000  {:?}", best(&scan_search));
}

fn data(run: &mut Run, handle: AnyWindowHandle) {
    run.act(handle, |window, cx| window.click("go-data", cx));
    run.wait(handle, "the toolbar", |window| {
        window.try_find("data-table").is_some()
    });
    run.act(handle, |window, cx| window.click("data-table", cx));
    run.pick(handle, "Customer");
    run.wait(handle, "the rows", |window| {
        label(window, "data-status").contains("rows in memory")
    });
    run.shot(handle, "oe-data-customer");
    run.act(handle, |window, cx| {
        window.click(ElementId::NamedInteger("data-cell-6".into(), 0), cx);
        for _ in 0..49 {
            window.press("down", cx);
        }
        window.press("enter", cx);
    });
    run.shot(handle, "oe-data-row");
    run.act(handle, |window, cx| {
        window.press("escape", cx);
        for _ in 0..4 {
            window.press("left", cx);
        }
        window.press("ctrl-shift-f", cx);
    });
    run.wait(handle, "the filter", |window| {
        label(window, "data-status").contains("Where City")
    });
    run.shot(handle, "oe-data-filter-indexed");
    run.act(handle, |window, cx| window.click("data-filter-clear", cx));
    run.act(handle, |window, cx| window.click("data-table", cx));
    run.pick(handle, "Event");
    run.act(handle, |window, cx| window.click("data-filter-toggle", cx));
    run.act(handle, |window, cx| {
        window.click(("data-filter-field", 0_u64), cx)
    });
    run.pick(handle, "Note");
    run.act(handle, |window, cx| {
        window.click(("data-filter-op", 0_u64), cx)
    });
    run.pick(handle, "contains");
    run.act(handle, |window, cx| {
        window.click(("data-filter-value", 0_u64), cx);
        window.input("rare", cx);
        window.click("data-filter-apply", cx);
    });
    run.wait(handle, "the scan", |window| {
        label(window, "data-status").contains("Stopped after")
    });
    run.shot(handle, "oe-data-filter-scan");
    run.act(handle, |window, cx| window.click("data-filter-clear", cx));
    run.act(handle, |window, cx| window.click("data-table", cx));
    run.pick(handle, "Customer");
    search(run, handle, "red paint", "oe-data-search-word");
    run.act(handle, |window, cx| {
        window.click("data-search-back", cx);
        window.click("data-search-all", cx);
    });
    search(run, handle, "rare", "oe-data-search-scan");
}

fn search(run: &mut Run, handle: AnyWindowHandle, text: &'static str, shot: &str) {
    run.act(handle, move |window, cx| {
        window.click("data-search", cx);
        window.press("ctrl-a", cx);
        window.input(text, cx);
        window.press("enter", cx);
    });
    run.wait(handle, "the hits", |window| {
        let head = label(window, "data-search-head");
        head.contains("hits") || head.contains("1 hit ")
    });
    run.shot(handle, shot);
}

fn health(run: &mut Run, handle: AnyWindowHandle, client: &Client) {
    run.act(handle, |window, cx| window.click("go-health", cx));
    for _ in 0..6 {
        client
            .call(Command::Measure)
            .unwrap_or_else(|e| panic!("the database is measured: {e}"));
        std::thread::sleep(Duration::from_secs(3));
        run.settle();
    }
    run.wait(handle, "the charts", |window| {
        let reads = label(window, "health-Reads");
        reads.starts_with("Record reads per second: ") && !reads.contains(": not measured")
    });
    run.shot(handle, "oe-health");
    run.cx
        .update(|cx| theme::apply(theme::Appearance::Dark, 100, None, cx));
    run.shot(handle, "oe-health-dark");
    let last = client.call(Command::History { limit: 1 });
    if let Ok(Reply::History(list)) = last {
        if let Some(t) = list.last() {
            println!("lock waits: {:?}", t.lock_waits);
            println!("sessions: {}", t.sessions.len());
        }
    }
}
