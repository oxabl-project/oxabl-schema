//! The live charts, the area fill, the busiest tables and indexes, a heat
//! strip over the tables, and the forecasts.

use gpui_kit::TestSupportExt as _;
use gpui_kit::base::ObservedElement;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, Hsla, Pixels, Role, SharedString, Window, canvas, div,
    fill, outline, point, px, size,
};
use oxabl_schema_api::{ConnectionState, Forecast, Telemetry};

use super::HealthScreen;
use super::series::{self, RATES, Ranked};
use crate::actions::OpenConnect;
use crate::session::failure_parts;
use crate::theme::Look;
use crate::widgets::{after_lost, caption, count, quiet};

/// The size of one cell of the heat strip, in steps of the grid.
const HEAT_CELL: u16 = 2;
/// The most tables in the heat strip.
const HEAT_MAX: usize = 20_000;
const DAY_MS: i64 = 86_400_000;

type Part = ObservedElement<gpui_kit::Stateful<Div>>;

fn section(id: &'static str, title: &'static str, cx: &App) -> Part {
    let look = Look::global(cx);
    div()
        .id(id)
        .test_support()
        .role(Role::Region)
        .aria_label(title)
        .flex()
        .flex_col()
        .gap(look.grid(2))
        .child(
            div()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(title),
        )
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// "Area Data fills up in 41 days".
fn forecast_text(forecast: &Forecast) -> String {
    match forecast.limit_at_ms {
        Some(at) => {
            let days = (at - now_ms()).div_euclid(DAY_MS);
            match days {
                ..=0 => format!("{} today", forecast.title),
                1 => format!("{} in 1 day", forecast.title),
                _ => format!("{} in {} days", forecast.title, count(days.unsigned_abs())),
            }
        }
        None => {
            let (Some(first), Some(last)) = (forecast.measured.first(), forecast.measured.last())
            else {
                return format!("{}: not measured", forecast.title);
            };
            let days = (last.at_ms - first.at_ms) as f64 / DAY_MS as f64;
            if days <= 0.0 || last.value < first.value {
                return format!("{}: not enough measurements", forecast.title);
            }
            let per_day = (last.value - first.value) as f64 / days;
            format!(
                "{}: about {} a day",
                forecast.title,
                series::number(per_day)
            )
        }
    }
}

fn bar(label: String, value: String, fraction: Option<f32>, cx: &App) -> Div {
    let look = *Look::global(cx);
    let track = div()
        .flex_1()
        .h(look.grid(2))
        .rounded(look.grid(1))
        .bg(look.c(|p| p.hover));
    let track = match fraction {
        Some(f) => track.child(
            div()
                .h_full()
                .rounded(look.grid(1))
                .bg(look.c(|p| p.accent))
                .w(gpui_kit::relative(f.clamp(0.0, 1.0))),
        ),
        None => track
            .bg(look.c(|p| p.surface))
            .border_1()
            .border_color(look.c(|p| p.border_strong)),
    };
    div()
        .flex()
        .items_center()
        .gap(look.grid(2))
        .text_sm()
        .child(
            div()
                .w(look.grid(44))
                .flex_none()
                .truncate()
                .child(SharedString::from(label)),
        )
        .child(track)
        .child(
            div()
                .w(look.grid(40))
                .flex_none()
                .text_right()
                .text_color(look.c(|p| p.text_muted))
                .child(SharedString::from(value)),
        )
}

fn ranking(id: &'static str, title: &'static str, list: &[Ranked], cx: &App) -> Part {
    let (top, missing) = series::top(list);
    let largest = top.first().and_then(|r| r.value).unwrap_or(0).max(1);
    let mut part = section(id, title, cx);
    if top.is_empty() {
        let text = if missing > 0 {
            "Not measured."
        } else {
            "No reads yet."
        };
        part = part.child(quiet(text, cx));
    }
    for ranked in &top {
        let value = ranked.value.unwrap_or(0);
        part = part.child(bar(
            ranked.name.clone(),
            format!("{} reads", count(value)),
            Some(value as f32 / largest as f32),
            cx,
        ));
    }
    if missing > 0 && !top.is_empty() {
        part = part.child(caption(
            format!("{} not measured", count(missing as u64)),
            cx,
        ));
    }
    part
}

fn paint_heat(
    bounds: Bounds<Pixels>,
    cells: &[Option<f32>],
    colors: (Hsla, Hsla),
    cell: Pixels,
    window: &mut Window,
) {
    let (accent, empty) = colors;
    let mut per_line = 1_usize;
    while per_line < HEAT_MAX && cell * ((per_line + 1) as f32) <= bounds.size.width {
        per_line += 1;
    }
    for (at, value) in cells.iter().enumerate().take(HEAT_MAX) {
        let x = bounds.origin.x + cell * ((at % per_line) as f32);
        let y = bounds.origin.y + cell * ((at / per_line) as f32);
        let square = Bounds::new(point(x, y), size(cell - px(1.), cell - px(1.)));
        match value {
            Some(v) => window.paint_quad(fill(square, accent.opacity(0.12 + 0.88 * *v))),
            None => window.paint_quad(outline(square, empty, gpui_kit::BorderStyle::Solid)),
        }
    }
}

impl HealthScreen {
    fn areas(&self, cx: &App) -> Part {
        let mut part = section("health-areas", "Area fill", cx);
        let Some(last) = self.history.last() else {
            return part.child(quiet("Not measured.", cx));
        };
        if last.areas.is_empty() {
            return part.child(quiet("Not measured.", cx));
        }
        for area in &last.areas {
            let fraction =
                (area.total_blocks > 0).then(|| area.used_blocks as f32 / area.total_blocks as f32);
            let value = match (fraction, area.grows) {
                (None, _) => "not measured".to_string(),
                (Some(f), Some(true)) => {
                    format!("{}% used, grows", series::number(f64::from(f) * 100.0))
                }
                (Some(f), _) => format!("{}% full", series::number(f64::from(f) * 100.0)),
            };
            part = part.child(bar(area.name.clone(), value, fraction, cx));
        }
        part
    }

    fn heat(&self, cx: &App) -> Part {
        let look = *Look::global(cx);
        let part = section("health-heat", "Reads by table", cx);
        let reads = series::table_reads(&self.history);
        let names: Vec<String> = self
            .session
            .read(cx)
            .summary
            .iter()
            .flat_map(|s| s.tables.iter().map(|t| t.name.clone()))
            .take(HEAT_MAX)
            .collect();
        if reads.is_empty() || names.is_empty() {
            return part.child(quiet("Not measured.", cx));
        }
        let value = |name: &String| {
            reads
                .iter()
                .find(|r| r.name.eq_ignore_ascii_case(name))
                .and_then(|r| r.value)
        };
        let largest = names.iter().filter_map(value).max().unwrap_or(0).max(1) as f32;
        let cells: Vec<Option<f32>> = names
            .iter()
            .map(|n| value(n).map(|v| (v as f32 / largest).sqrt()))
            .collect();
        let missing = cells.iter().filter(|c| c.is_none()).count();
        let (hot, _) = series::top(&reads);
        let hot: Vec<String> = hot.iter().take(3).map(|r| r.name.clone()).collect();
        let cell = look.grid(HEAT_CELL);
        let colors = (look.c(|p| p.accent), look.c(|p| p.border_strong));
        let lines = names.len().div_ceil(80).max(1);
        part.child(
            div()
                .id("health-heat-strip")
                .test_support()
                .role(Role::Image)
                .aria_label(SharedString::from(format!(
                    "{} tables. Busiest: {}. {} not measured.",
                    count(names.len() as u64),
                    hot.join(", "),
                    count(missing as u64)
                )))
                .w_full()
                .min_h(cell * (lines as f32))
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, (), window, _| {
                            paint_heat(bounds, &cells, colors, cell, window);
                        },
                    )
                    .size_full(),
                ),
        )
        .child(caption(
            "Darker is busier. An outline is a table that is not measured.",
            cx,
        ))
    }

    fn forecasts_part(&self, cx: &App) -> Part {
        let look = *Look::global(cx);
        let mut part = section("health-forecasts", "Forecasts", cx);
        if self.forecasts.is_empty() {
            return part.child(quiet("Not enough measurements yet.", cx));
        }
        for (at, forecast) in self.forecasts.iter().enumerate() {
            let text = forecast_text(forecast);
            part = part.child(
                div()
                    .id(("health-forecast", at as u64))
                    .role(Role::ListItem)
                    .aria_label(SharedString::from(text.clone()))
                    .text_sm()
                    .when(forecast.limit_at_ms.is_some(), |d| {
                        d.font_weight(gpui_kit::FontWeight::MEDIUM)
                    })
                    .pl(look.grid(1))
                    .child(SharedString::from(text)),
            );
        }
        part
    }

    /// What to do next when the page cannot measure everything, in one line.
    fn next_step(&self, connected: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let (text, button) = self.next_text(connected, cx);
        let text = text
            .unwrap_or_else(|| "Measuring every 5 seconds while this page is open.".to_string());
        div()
            .id("health-next")
            .test_support()
            .role(Role::Status)
            .aria_label(SharedString::from(text.clone()))
            .flex()
            .items_center()
            .gap(look.grid(2))
            .child(
                div()
                    .text_sm()
                    .text_color(look.c(|p| p.text_muted))
                    .child(SharedString::from(text)),
            )
            .children(button.map(|next| self.next_button(next, cx)))
    }

    fn next_text(&self, connected: bool, cx: &App) -> (Option<String>, Option<Next>) {
        let session = self.session.read(cx);
        if let ConnectionState::Failed { message, .. } = &session.connection {
            let why = failure_parts(message).0;
            return if session.is_lost() {
                (
                    Some(format!("Lost the connection. {}", after_lost(why))),
                    Some(Next::Reconnect),
                )
            } else {
                (Some(format!("Could not connect. {why}")), Some(Next::Retry))
            };
        }
        if connected {
            return match &self.measure_failed {
                Some(why) => (
                    Some(format!("Could not measure. {why}")),
                    Some(Next::Measure),
                ),
                None => (self.unmeasured(), None),
            };
        }
        let text = if self.history.is_empty() {
            "Not connected. Connect to a database to measure it."
        } else {
            "Not connected. These are the stored measurements; connect to measure again."
        };
        (Some(text.to_string()), Some(Next::Connect))
    }

    fn next_button(&self, next: Next, cx: &mut Context<Self>) -> Button {
        let (label, name) = match next {
            Next::Connect => ("Connect…", "Connect to a database"),
            Next::Reconnect => ("Reconnect", "Connect to the database again"),
            Next::Retry => ("Retry", "Try to connect again"),
            Next::Measure => ("Retry", "Measure again"),
        };
        Button::new("health-connect")
            .small()
            .outline()
            .label(label)
            .accessibility_label(name)
            .on_click(cx.listener(move |this, _, window, cx| match next {
                Next::Connect => window.dispatch_action(Box::new(OpenConnect), cx),
                Next::Reconnect | Next::Retry => {
                    this.session.update(cx, |s, cx| s.reconnect(cx));
                }
                Next::Measure => this.measure(cx),
            }))
    }

    /// The server parameter to raise when tables or indexes are out of its measured range.
    fn unmeasured(&self) -> Option<String> {
        let last = self.history.last()?;
        let tables = last.tables.iter().filter(|t| t.reads.is_none()).count();
        let indexes = last.indexes.iter().filter(|i| i.reads.is_none()).count();
        let (code, what) = match (tables, indexes) {
            (0, 0) => return None,
            (0, 1) => (
                "US016",
                "1 index is not measured. Raise -indexrangesize".to_string(),
            ),
            (0, n) => (
                "US016",
                format!(
                    "{} indexes are not measured. Raise -indexrangesize",
                    count(n as u64)
                ),
            ),
            (1, _) => (
                "US015",
                "1 table is not measured. Raise -tablerangesize".to_string(),
            ),
            (n, _) => (
                "US015",
                format!(
                    "{} tables are not measured. Raise -tablerangesize",
                    count(n as u64)
                ),
            ),
        };
        Some(format!(
            "{what} when the database starts; {code} says how far."
        ))
    }

    pub(super) fn measures_panel(&self, connected: bool, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let next = self.next_step(connected, cx);
        let waits = self.history.last().map(|t: &Telemetry| t.lock_waits.len());
        let cards: Vec<_> = RATES.iter().map(|rate| self.rate_card(*rate, cx)).collect();
        let tables = series::table_reads(&self.history);
        let indexes = series::index_reads(&self.history);
        div()
            .id("health-measures")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .p(look.grid(4))
            .flex()
            .flex_col()
            .gap(look.grid(6))
            .child(next)
            .children(waits.map(|n| {
                div()
                    .text_sm()
                    .child(SharedString::from(format!("Waiting for a lock now: {n}")))
            }))
            .child(div().grid().grid_cols(2).gap(look.grid(3)).children(cards))
            .child(self.areas(cx))
            .child(ranking("health-top-tables", "Busiest tables", &tables, cx))
            .child(ranking(
                "health-top-indexes",
                "Busiest indexes",
                &indexes,
                cx,
            ))
            .child(self.heat(cx))
            .child(self.forecasts_part(cx))
            .into_any_element()
    }
}

/// What the button beside the next step does.
#[derive(Debug, Clone, Copy)]
enum Next {
    Connect,
    Reconnect,
    Retry,
    Measure,
}
