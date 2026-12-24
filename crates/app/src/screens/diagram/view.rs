//! The drawing: lines and boxes on a canvas, and the tables in view as
//! elements a person can click and a screen reader can name.

use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, Context, ElementId, FocusHandle, Hsla, MouseButton, PathBuilder, Pixels, Point,
    Role, ScrollDelta, SharedString, Window, canvas, div, fill, outline, point, px, size,
};

use super::layout::{Layout, NODE_H, NODE_W};
use super::{DiagramScreen, ZOOM_STEP, joins};
use crate::actions::{CellEdit, DATA};
use crate::theme::Look;

/// Below this zoom the tables are boxes on the canvas with no text.
const ZOOM_TEXT: f32 = 0.45;
/// The most tables drawn as elements; past it the canvas draws boxes.
const ELEMENTS_MAX: usize = 400;
/// How far the pointer moves before a press becomes a drag.
const DRAG_PX: f32 = 3.0;

#[derive(Clone, Copy)]
struct Frame {
    offset: Point<Pixels>,
    zoom: f32,
}

impl Frame {
    fn place(&self, origin: Point<Pixels>, x: f32, y: f32) -> Point<Pixels> {
        origin + self.offset + point(px(x * self.zoom), px(y * self.zoom))
    }
}

/// The tables whose box meets the view, at most `limit`.
fn visible(layout: &Layout, frame: Frame, view: (f32, f32), limit: usize) -> Vec<usize> {
    let (w, h) = view;
    let left = -f32::from(frame.offset.x) / frame.zoom;
    let top = -f32::from(frame.offset.y) / frame.zoom;
    let right = left + w / frame.zoom;
    let bottom = top + h / frame.zoom;
    layout
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| {
            n.x + NODE_W >= left && n.x <= right && n.y + NODE_H >= top && n.y <= bottom
        })
        .map(|(at, _)| at)
        .take(limit)
        .collect()
}

struct Paint {
    layout: Rc<Layout>,
    frame: Frame,
    boxes: bool,
    /// Lines drawn in the accent: the one under the pointer, or those of the table in focus.
    marked: Vec<usize>,
    line: Hsla,
    accent: Hsla,
    node: Hsla,
    border: Hsla,
}

fn paint(bounds: Bounds<Pixels>, p: &Paint, window: &mut Window) {
    let origin = bounds.origin;
    let view = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let shown = visible(&p.layout, p.frame, view, usize::MAX);
    let mut seen = vec![false; p.layout.nodes.len()];
    for at in &shown {
        seen[*at] = true;
    }
    let mut lines = PathBuilder::stroke(px(1.));
    let mut marked = PathBuilder::stroke(px(2.));
    let (mut any, mut any_marked) = (false, false);
    for (index, edge) in p.layout.edges.iter().enumerate() {
        if !seen[edge.parent] && !seen[edge.child] {
            continue;
        }
        let Some([from, a, b, to]) =
            joins::curve(&p.layout, edge, origin + p.frame.offset, p.frame.zoom)
        else {
            continue;
        };
        let path = if p.marked.contains(&index) {
            any_marked = true;
            &mut marked
        } else {
            any = true;
            &mut lines
        };
        path.move_to(from);
        path.cubic_bezier_to(to, a, b);
    }
    if any {
        if let Ok(path) = lines.build() {
            window.paint_path(path, p.line);
        }
    }
    if any_marked {
        if let Ok(path) = marked.build() {
            window.paint_path(path, p.accent);
        }
    }
    if p.boxes {
        let size = size(px(NODE_W * p.frame.zoom), px(NODE_H * p.frame.zoom));
        for at in shown {
            let n = &p.layout.nodes[at];
            let b = Bounds::new(p.frame.place(origin, n.x, n.y), size);
            window.paint_quad(fill(b, p.node));
            window.paint_quad(outline(b, p.border, gpui_kit::BorderStyle::Solid));
        }
    }
}

impl DiagramScreen {
    fn mouse_down(&mut self, position: Point<Pixels>) {
        self.drag = Some(position);
        self.dragged = false;
    }

    fn mouse_move(&mut self, position: Point<Pixels>, pressed: bool, cx: &mut Context<Self>) {
        let Some(last) = self.drag else {
            self.hover(position, cx);
            return;
        };
        if !pressed {
            self.drag = None;
            return;
        }
        let delta = position - last;
        if !self.dragged && f32::from(delta.x).abs() + f32::from(delta.y).abs() < DRAG_PX {
            return;
        }
        self.dragged = true;
        self.offset += delta;
        self.drag = Some(position);
        cx.notify();
    }

    /// Finds the line under the pointer.
    fn hover(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(layout) = self.layout.clone() else {
            return;
        };
        let local = position - self.bounds.get().origin;
        let frame = Frame {
            offset: self.offset,
            zoom: self.zoom,
        };
        let mut seen = vec![false; layout.nodes.len()];
        for at in visible(&layout, frame, self.view_size(), usize::MAX) {
            seen[at] = true;
        }
        let found = joins::near(&layout, &seen, (self.offset, self.zoom), local);
        if found != self.hovered_edge {
            self.hovered_edge = found;
            self.pointer = local;
            cx.notify();
        }
    }

    /// A click on the canvas when the tables are only boxes.
    fn mouse_up(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.drag = None;
        if self.dragged {
            return;
        }
        let Some(layout) = self.layout.clone() else {
            return;
        };
        let local = position - self.bounds.get().origin - self.offset;
        let x = f32::from(local.x) / self.zoom;
        let y = f32::from(local.y) / self.zoom;
        let hit = layout
            .nodes
            .iter()
            .find(|n| x >= n.x && x <= n.x + NODE_W && y >= n.y && y <= n.y + NODE_H);
        if let Some(node) = hit {
            let name = node.name.clone();
            self.open(&name, window, cx);
        }
    }

    fn scroll(
        &mut self,
        delta: ScrollDelta,
        position: Point<Pixels>,
        zoom: bool,
        cx: &mut Context<Self>,
    ) {
        let step = delta.pixel_delta(px(20.));
        if zoom {
            let factor = if step.y > px(0.) {
                ZOOM_STEP
            } else {
                1.0 / ZOOM_STEP
            };
            let at = position - self.bounds.get().origin;
            self.zoom_by(factor, Some(at), cx);
        } else {
            self.offset += step;
            cx.notify();
        }
    }

    fn node_focus(&self, at: usize, cx: &mut Context<Self>) -> FocusHandle {
        let mut handles = self.node_focus.borrow_mut();
        if handles.len() > ELEMENTS_MAX * 4 {
            handles.clear();
        }
        handles
            .entry(at)
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// "Order, 15 fields, joins Customer by CustNum, …".
    fn node_label(&self, at: usize) -> String {
        let Some(layout) = &self.layout else {
            return String::new();
        };
        let Some(node) = layout.nodes.get(at) else {
            return String::new();
        };
        format!(
            "{}, {} fields, {}",
            node.name,
            node.fields,
            joins::joins_of(layout, at)
        )
    }

    fn node(&self, at: usize, frame: Frame, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let Some(node) = self.layout.as_ref().and_then(|l| l.nodes.get(at)).cloned() else {
            return div().into_any_element();
        };
        let centered = self
            .center
            .as_ref()
            .is_some_and(|c| c.eq_ignore_ascii_case(&node.name));
        let place = frame.place(point(px(0.), px(0.)), node.x, node.y);
        let small = frame.zoom < 0.8;
        let label = self.node_label(at);
        let name = node.name.clone();
        let enter = node.name.clone();
        let focus = self.node_focus(at, cx);
        div()
            .id(ElementId::NamedInteger("diagram-node".into(), at as u64))
            .test_support()
            .key_context(DATA)
            .track_focus(&focus)
            .on_action(cx.listener(move |this, _: &CellEdit, window, cx| {
                this.dragged = false;
                this.open(&enter, window, cx);
            }))
            .focus(|s| s.border_color(look.c(|p| p.accent)))
            .role(Role::Button)
            .aria_label(SharedString::from(label))
            .absolute()
            .left(place.x)
            .top(place.y)
            .w(px(NODE_W * frame.zoom))
            .h(px(NODE_H * frame.zoom))
            .overflow_hidden()
            .px(look.grid(2))
            .flex()
            .items_center()
            .gap(look.grid(2))
            .rounded(look.grid(1))
            .border_1()
            .border_color(if centered {
                look.c(|p| p.accent)
            } else {
                look.c(|p| p.border_strong)
            })
            .when(centered, |d| d.border_2())
            .bg(look.c(|p| p.raised))
            .cursor_pointer()
            .hover(|s| s.bg(look.c(|p| p.hover)))
            .when(small, |d| d.text_xs())
            .when(!small, |d| d.text_sm())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(SharedString::from(node.name.clone())),
            )
            .when(!small, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(look.c(|p| p.text_muted))
                        .child(SharedString::from(format!("{} fields", node.fields))),
                )
            })
            .on_click(cx.listener(move |this, _, window, cx| this.open(&name, window, cx)))
            .into_any_element()
    }

    /// The table whose element has the focus, among those drawn.
    fn focused_node(&self, window: &Window) -> Option<usize> {
        self.node_focus
            .borrow()
            .iter()
            .find(|(_, handle)| handle.is_focused(window))
            .map(|(at, _)| *at)
    }

    /// The label of the line under the pointer.
    fn join_label(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let look = *Look::global(cx);
        let layout = self.layout.as_ref()?;
        let edge = layout.edges.get(self.hovered_edge?)?;
        let text = joins::edge_text(layout, edge);
        Some(
            div()
                .id("diagram-join")
                .test_support()
                .role(Role::Tooltip)
                .aria_label(SharedString::from(text.clone()))
                .absolute()
                .left(self.pointer.x + px(12.))
                .top(self.pointer.y + px(12.))
                .px(look.grid(2))
                .py(look.grid(1))
                .rounded(look.grid(1))
                .border_1()
                .border_color(look.c(|p| p.border_strong))
                .bg(look.c(|p| p.raised))
                .shadow_md()
                .text_sm()
                .child(SharedString::from(text)),
        )
    }

    pub(super) fn canvas(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let look = *Look::global(cx);
        let Some(layout) = self.layout.clone() else {
            return div().into_any_element();
        };
        let frame = Frame {
            offset: self.offset,
            zoom: self.zoom,
        };
        let (w, h) = self.view_size();
        let shown = visible(&layout, frame, (w, h), ELEMENTS_MAX + 1);
        let boxes = frame.zoom < ZOOM_TEXT || shown.len() > ELEMENTS_MAX;
        let nodes: Vec<_> = if boxes {
            Vec::new()
        } else {
            shown.iter().map(|at| self.node(*at, frame, cx)).collect()
        };
        let marked: Vec<usize> = match (self.hovered_edge, self.focused_node(window)) {
            (Some(edge), _) => vec![edge],
            (None, Some(node)) => layout
                .edges
                .iter()
                .enumerate()
                .filter(|(_, e)| e.parent == node || e.child == node)
                .map(|(i, _)| i)
                .collect(),
            (None, None) => Vec::new(),
        };
        let label = self.join_label(cx);
        let p = Paint {
            layout,
            frame,
            boxes,
            marked,
            accent: look.c(|p| p.accent),
            line: look.c(|p| p.text_faint),
            node: look.c(|p| p.raised),
            border: look.c(|p| p.border_strong),
        };
        let bounds = self.bounds.clone();
        div()
            .id("diagram-canvas")
            .test_support()
            .role(Role::Group)
            .aria_label("Tables and relations")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(look.c(|p| p.background))
            .map(|d| pointer(d, boxes, cx))
            .child(
                canvas(
                    move |b, window, _| {
                        if bounds.get() != b {
                            bounds.set(b);
                            window.refresh();
                        }
                    },
                    move |b, (), window, _: &mut App| paint(b, &p, window),
                )
                .absolute()
                .size_full(),
            )
            .children(nodes)
            .children(label)
            .into_any_element()
    }
}

fn pointer<E: InteractiveElement>(element: E, boxes: bool, cx: &mut Context<DiagramScreen>) -> E {
    element
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, e: &gpui_kit::MouseDownEvent, _, _| {
                this.mouse_down(e.position);
            }),
        )
        .on_mouse_move(cx.listener(|this, e: &gpui_kit::MouseMoveEvent, _, cx| {
            this.mouse_move(e.position, e.dragging(), cx);
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, e: &gpui_kit::MouseUpEvent, w, cx| {
                if boxes {
                    this.mouse_up(e.position, w, cx);
                } else {
                    this.drag = None;
                }
            }),
        )
        .on_scroll(cx.listener(|this, e: &gpui_kit::ScrollEvent, _, cx| {
            this.scroll(
                e.delta,
                e.position,
                e.modifiers.control || e.modifiers.platform,
                cx,
            );
        }))
}
