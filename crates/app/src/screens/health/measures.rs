//! The live charts, the area fill, the busiest tables and indexes, a heat
//! strip over the tables, and the forecasts.

use gpui_kit::TestSupportExt as _;
use gpui_kit::base::ObservedElement;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::chart::LineChart;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, Hsla, Pixels, Role, SharedString, Window, canvas, div,
    fill, outline, point, px, size,
};
use oxabl_schema_api::{Forecast, Telemetry};

use super::HealthScreen;
use super::series::{self, Point, RATES, Ranked, Rate};
use crate::theme::Look;
use crate::widgets::{caption, count, quiet};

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
                .w(look.grid(28))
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

fn chart(rate: Rate, points: &[Point], cx: &App) -> AnyElement {
    let look = *Look::global(cx);
    let measured: Vec<(String, f64)> = points
        .iter()
        .filter_map(|p| p.value.map(|v| (series::clock(p.at_ms), v)))
        .collect();
    if measured.len() < 2 {
        return quiet("Not measured yet.", cx).into_any_element();
    }
    let latest = measured.last().map_or(0.0, |(_, v)| *v);
    let label = format!("{}, latest {}", rate.title(), series::number(latest));
    div()
        .h(look.grid(36))
        .child(
            LineChart::new(measured)
                .id(SharedString::from(format!("chart-{}", rate.short())))
                .x(|p: &(String, f64)| SharedString::from(p.0.clone()))
                .y(|p: &(String, f64)| p.1)
                .stroke(look.c(|p| p.accent))
                .tick_margin(6)
                .linear()
                .appear(false)
                .name(rate.short())
                .accessibility_label(SharedString::from(label)),
        )
        .into_any_element()
}

fn table(rate: Rate, points: &[Point], cx: &App) -> AnyElement {
    let look = *Look::global(cx);
    let rows = points.iter().rev().take(series::TOP_MAX * 2).map(|p| {
        let value = p
            .value
            .map_or_else(|| "not measured".to_string(), series::number);
        div()
            .id(SharedString::from(format!("{}-{}", rate.short(), p.at_ms)))
            .role(Role::Row)
            .aria_label(SharedString::from(format!(
                "{} {value}",
                series::clock(p.at_ms)
            )))
            .flex()
            .gap(look.grid(4))
            .text_sm()
            .child(
                div()
                    .w(look.grid(20))
                    .child(SharedString::from(series::clock(p.at_ms))),
            )
            .child(SharedString::from(value))
    });
    div()
        .id(SharedString::from(format!("table-{}", rate.short())))
        .test_support()
        .role(Role::Table)
        .aria_label(SharedString::from(rate.title()))
        .max_h(look.grid(36))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .children(rows)
        .into_any_element()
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
    fn rate_card(&self, rate: Rate, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let points = series::rate(&self.history, rate);
        let shows_table = self.as_table.contains(&rate);
        let latest = points.last().and_then(|p| p.value);
        let latest = latest.map_or_else(|| "not measured".to_string(), series::number);
        let body = if shows_table {
            table(rate, &points, cx)
        } else {
            chart(rate, &points, cx)
        };
        div()
            .id(SharedString::from(format!("health-{}", rate.short())))
            .test_support()
            .role(Role::Figure)
            .aria_label(SharedString::from(format!("{}: {latest}", rate.title())))
            .p(look.grid(3))
            .rounded(look.grid(2))
            .border_1()
            .border_color(look.c(|p| p.border))
            .flex()
            .flex_col()
            .gap(look.grid(2))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(look.grid(2))
                    .child(div().flex_1().text_sm().child(rate.title()))
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(SharedString::from(latest)),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "health-as-table-{}",
                            rate.short()
                        )))
                        .small()
                        .ghost()
                        .label(if shows_table { "Chart" } else { "Table" })
                        .accessibility_label(SharedString::from(format!(
                            "Show {} as a {}",
                            rate.short(),
                            if shows_table { "chart" } else { "table" }
                        )))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(at) = this.as_table.iter().position(|r| *r == rate) {
                                this.as_table.remove(at);
                            } else {
                                this.as_table.push(rate);
                            }
                            cx.notify();
                        })),
                    ),
            )
            .child(body)
    }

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
            let value = fraction.map_or_else(
                || "not measured".to_string(),
                |f| format!("{}% full", series::number(f64::from(f) * 100.0)),
            );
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

    pub(super) fn measures_panel(&self, connected: bool, cx: &mut Context<Self>) -> AnyElement {
        let look = *Look::global(cx);
        let note = match (connected, self.history.is_empty()) {
            (true, _) => "Measuring every 5 seconds while this page is open.",
            (false, true) => {
                "Not connected, and nothing measured yet. Connect to a database to measure it."
            }
            (false, false) => "Not connected. These are the stored measurements.",
        };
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
            .child(caption(note, cx))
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
