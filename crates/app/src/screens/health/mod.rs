//! Findings, live measurements and forecasts.

mod charts;
mod findings;
mod measures;
mod series;

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, FocusHandle, ListAlignment, ListState, Role, Task, Window, div};
use oxabl_schema_api::{
    Command, ConnectionState, FailureKind, Finding, FindingLevel, Forecast, Reply, Telemetry,
};

use crate::session::Session;
use crate::theme::Look;
use crate::widgets::quiet;

/// How often the engine measures the database while the page is open.
const SAMPLE_EVERY: Duration = Duration::from_secs(5);
/// How often the page reads the stored measurements while it is open.
const TICK: Duration = Duration::from_secs(2);
/// The most measurements that the charts show.
const HISTORY_LIMIT: u32 = 120;
/// Below this width the measurements go under the findings.
const NARROW_PX: f32 = 1100.0;

/// Which findings show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Filter {
    All,
    Level(FindingLevel),
}

pub struct HealthScreen {
    session: Entity<Session>,
    findings: Rc<Vec<Finding>>,
    findings_read: bool,
    filter: Filter,
    /// The project revision that `findings` belongs to.
    revision: Option<u64>,
    history: Rc<Vec<Telemetry>>,
    forecasts: Rc<Vec<Forecast>>,
    /// The charts that show as a table.
    as_table: Vec<series::Rate>,
    /// The point of each chart that the arrow keys moved to.
    pointed: [Option<usize>; 4],
    chart_focus: [FocusHandle; 4],
    /// The rows of the findings list: a heading for each level, then its findings.
    items: Rc<Vec<findings::Item>>,
    list: ListState,
    /// What the last fix did, for the person to see and undo.
    fixed: Option<Result<String, String>>,
    /// Whether the revision that the fix made came; a later one takes the note away.
    fix_seen: bool,
    sampling: bool,
    /// Why the last measure failed, while the connection still works.
    measure_failed: Option<String>,
    /// Whether the page was drawn since the last tick; a hidden page is not.
    drawn: bool,
    _tick: Task<()>,
}

impl HealthScreen {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tick = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                    break;
                }
            }
        });
        cx.observe(&session, |this, _, cx| {
            this.sync(cx);
            cx.notify();
        })
        .detach();
        HealthScreen {
            session,
            findings: Rc::new(Vec::new()),
            findings_read: false,
            filter: Filter::All,
            revision: None,
            history: Rc::new(Vec::new()),
            forecasts: Rc::new(Vec::new()),
            as_table: Vec::new(),
            pointed: [None; 4],
            chart_focus: std::array::from_fn(|_| cx.focus_handle()),
            items: Rc::new(Vec::new()),
            list: ListState::new(0, ListAlignment::Top, gpui_kit::px(200.)),
            fixed: None,
            fix_seen: false,
            sampling: false,
            measure_failed: None,
            drawn: false,
            _tick: tick,
        }
    }

    fn connected(&self, cx: &gpui_kit::App) -> bool {
        matches!(
            self.session.read(cx).connection,
            ConnectionState::Connected { .. }
        )
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let revision = self.session.read(cx).project.as_ref().map(|p| p.revision);
        if revision != self.revision {
            self.revision = revision;
            if matches!(self.fixed, Some(Ok(_))) {
                if self.fix_seen {
                    self.fixed = None;
                }
                self.fix_seen = true;
            }
            if revision.is_some() {
                self.read_findings(cx);
                self.read_measures(cx);
            } else {
                self.findings = Rc::new(Vec::new());
                self.findings_read = false;
                self.rebuild_items();
            }
        }
        if self.sampling && !self.connected(cx) {
            self.set_sampling(false, cx);
        }
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.drawn) {
            if self.sampling {
                self.set_sampling(false, cx);
            }
            return;
        }
        if self.sampling {
            self.read_measures(cx);
        }
        cx.notify();
    }

    fn set_sampling(&mut self, on: bool, cx: &mut Context<Self>) {
        self.sampling = on;
        let client = self.session.read(cx).client().clone();
        client.sample(on.then_some(SAMPLE_EVERY));
        if on {
            self.measure(cx);
        }
    }

    /// Measures now, and keeps why it failed.
    pub(crate) fn measure(&mut self, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        self.session.update(cx, |session, cx| {
            session.send_cancellable(Command::Measure, cx, move |_, answer, cx| {
                let failed = match answer {
                    Err(failure) if failure.kind != FailureKind::Cancelled => Some(
                        crate::session::failure_parts(&failure.message)
                            .0
                            .to_string(),
                    ),
                    _ => None,
                };
                this.update(cx, |screen, cx| {
                    screen.measure_failed = failed;
                    cx.notify();
                })
                .ok();
            });
        });
    }

    fn read_findings(&mut self, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        self.session.update(cx, |session, cx| {
            session.send_cancellable(Command::Findings, cx, move |_, answer, cx| {
                if let Ok(Reply::Findings(list)) = answer {
                    this.update(cx, |screen, cx| {
                        let first = !screen.findings_read;
                        screen.findings_read = true;
                        if first || *screen.findings != list {
                            screen.findings = Rc::new(list);
                            screen.rebuild_items();
                        }
                        cx.notify();
                    })
                    .ok();
                }
            });
        });
    }

    fn read_measures(&mut self, cx: &mut Context<Self>) {
        if self.session.read(cx).project.is_none() {
            return;
        }
        let history = cx.entity().downgrade();
        let forecasts = history.clone();
        self.session.update(cx, |session, cx| {
            let command = Command::History {
                limit: HISTORY_LIMIT,
            };
            session.send_cancellable(command, cx, move |_, answer, cx| {
                if let Ok(Reply::History(list)) = answer {
                    history
                        .update(cx, |screen, cx| {
                            if list.len() != screen.history.len()
                                || list.last() != screen.history.last()
                            {
                                screen.history = Rc::new(list);
                                // Measured findings change with the measurements. The
                                // session is being updated here, so they are read after.
                                let this = cx.entity().downgrade();
                                cx.defer(move |cx| {
                                    this.update(cx, |screen, cx| screen.read_findings(cx)).ok();
                                });
                                cx.notify();
                            }
                        })
                        .ok();
                }
            });
            session.send_cancellable(Command::Forecasts, cx, move |_, answer, cx| {
                if let Ok(Reply::Forecasts(list)) = answer {
                    forecasts
                        .update(cx, |screen, cx| {
                            screen.forecasts = Rc::new(list);
                            cx.notify();
                        })
                        .ok();
                }
            });
        });
    }
}

impl Render for HealthScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = *Look::global(cx);
        self.drawn = true;
        let connected = self.connected(cx);
        if connected && !self.sampling {
            cx.defer_in(window, |this, _, cx| {
                if !this.sampling {
                    this.set_sampling(true, cx);
                }
            });
        }
        let root = div()
            .id("health")
            .test_support()
            .role(Role::Main)
            .aria_label("Health")
            .size_full()
            .bg(look.c(|p| p.background));
        if self.session.read(cx).project.is_none() {
            return root.child(quiet("Open a project to see its health.", cx));
        }
        let narrow =
            window.viewport_size().width < gpui_kit::px(NARROW_PX * f32::from(look.scale) / 100.0);
        let findings = self.findings_panel(cx);
        let measures = self.measures_panel(connected, cx);
        root.flex()
            .when(narrow, |d| d.flex_col())
            .child(
                div()
                    .when(narrow, |d| d.h_1_2().w_full())
                    .when(!narrow, |d| d.w(look.grid(120)).h_full())
                    .flex_none()
                    .min_h_0()
                    .border_color(look.c(|p| p.border))
                    .when(narrow, |d| d.border_b_1())
                    .when(!narrow, |d| d.border_r_1())
                    .child(findings),
            )
            .child(div().flex_1().min_w_0().min_h_0().child(measures))
    }
}
