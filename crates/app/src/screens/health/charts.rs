//! A chart of each rate, with its scale, a table view, and a point that the
//! arrow keys move and a screen reader reads.

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::chart::LineChart;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Role, SharedString, div};

use super::HealthScreen;
use super::series::{self, Point, RATES, Rate};
use crate::actions::{CellLeft, CellRight, DATA};
use crate::theme::Look;
use crate::widgets::{caption, quiet};

/// The rows that the table view of a chart shows, newest first.
const TABLE_ROWS_MAX: usize = 20;

fn at(rate: Rate) -> usize {
    RATES.iter().position(|r| *r == rate).unwrap_or(0)
}

/// A hit ratio with no reads in its interval has no value, and is not "not measured".
fn value_text(rate: Rate, value: Option<f64>) -> String {
    match (rate, value) {
        (_, Some(value)) => series::number(value),
        (Rate::HitRatio, None) => "no reads".to_string(),
        (_, None) => "not measured".to_string(),
    }
}

/// The newest value that the chart draws, or why there is none.
fn latest(rate: Rate, points: &[Point]) -> String {
    let drawn = points.iter().filter(|p| p.value.is_some()).count() >= 2;
    if drawn {
        value_text(rate, points.iter().rev().find_map(|p| p.value))
    } else {
        value_text(rate, points.last().and_then(|p| p.value))
    }
}

fn chart(rate: Rate, points: &[Point], pointed: Option<&Point>, cx: &App) -> AnyElement {
    let look = *Look::global(cx);
    let measured: Vec<(String, f64)> = points
        .iter()
        .filter_map(|p| p.value.map(|v| (series::clock(p.at_ms), v)))
        .collect();
    if measured.len() < 2 {
        return quiet("Not measured yet.", cx).into_any_element();
    }
    let top = match rate {
        Rate::HitRatio => 100.0,
        _ => measured
            .iter()
            .map(|(_, v)| *v)
            .fold(0.0, f64::max)
            .max(1.0),
    };
    let mut line = LineChart::new(measured)
        .id(SharedString::from(format!("chart-{}", rate.short())))
        .x(|p: &(String, f64)| SharedString::from(p.0.clone()))
        .y(|p: &(String, f64)| p.1)
        .y_domain(0.0, top)
        .y_padding(0.0, 0.0)
        .y_axis(true)
        .y_tick_count(2)
        .y_tick_format(series::number)
        .x_tick_count(2)
        .stroke(look.c(|p| p.accent))
        .linear()
        .appear(false)
        .name(rate.short())
        .tooltip_title(|p: &(String, f64)| SharedString::from(p.0.clone()))
        .tooltip_value(|_, v| SharedString::from(series::number(v)))
        .accessibility_label(SharedString::from(rate.title()));
    if let Some(value) = pointed.and_then(|p| p.value) {
        line = line.reference_line(value);
    }
    div().h(gpui_kit::px(160.)).child(line).into_any_element()
}

fn table(rate: Rate, points: &[Point], cx: &App) -> AnyElement {
    let look = *Look::global(cx);
    let rows = points.iter().rev().take(TABLE_ROWS_MAX).map(|p| {
        let value = value_text(rate, p.value);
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
        .h(gpui_kit::px(160.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .children(rows)
        .into_any_element()
}

impl HealthScreen {
    fn move_point(&mut self, rate: Rate, delta: isize, cx: &mut Context<Self>) {
        let count = series::rate(&self.history, rate).len();
        if count == 0 {
            return;
        }
        let slot = &mut self.pointed[at(rate)];
        *slot = Some(match *slot {
            None => count - 1,
            Some(p) => p.saturating_add_signed(delta).min(count - 1),
        });
        cx.notify();
    }

    fn toggle_table(&mut self, rate: Rate, cx: &mut Context<Self>) {
        if let Some(at) = self.as_table.iter().position(|r| *r == rate) {
            self.as_table.remove(at);
        } else {
            self.as_table.push(rate);
        }
        cx.notify();
    }

    pub(super) fn rate_card(&self, rate: Rate, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let points = series::rate(&self.history, rate);
        let shows_table = self.as_table.contains(&rate);
        let latest = latest(rate, &points);
        let pointed = self.pointed[at(rate)].and_then(|i| points.get(i));
        let reading = pointed.map(|p| {
            format!(
                "At {}: {}",
                series::clock(p.at_ms),
                value_text(rate, p.value)
            )
        });
        let body = if shows_table {
            table(rate, &points, cx)
        } else {
            chart(rate, &points, pointed, cx)
        };
        let label = match &reading {
            Some(reading) => format!("{}: {latest}. {reading}", rate.title()),
            None => format!(
                "{}: {latest}. Left and right read the points.",
                rate.title()
            ),
        };
        div()
            .id(SharedString::from(format!("health-{}", rate.short())))
            .test_support()
            .key_context(DATA)
            .track_focus(&self.chart_focus[at(rate)])
            .role(Role::Figure)
            .aria_label(SharedString::from(label))
            .on_action(cx.listener(move |this, _: &CellLeft, _, cx| this.move_point(rate, -1, cx)))
            .on_action(cx.listener(move |this, _: &CellRight, _, cx| this.move_point(rate, 1, cx)))
            .p(look.grid(3))
            .rounded(look.grid(2))
            .border_1()
            .border_color(look.c(|p| p.border))
            .focus(|s| s.border_color(look.c(|p| p.accent)))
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
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_table(rate, cx))),
                    ),
            )
            .child(body)
            .children(reading.map(|r| caption(r, cx)))
    }
}
