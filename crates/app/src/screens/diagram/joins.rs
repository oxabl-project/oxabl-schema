//! The fields that join two tables: found under the pointer, or listed for a table.

use gpui_kit::{Pixels, Point, point, px};

use super::layout::{Edge, Layout, NODE_H, NODE_W};

/// Points sampled along each line to find the one under the pointer.
const SAMPLES: u16 = 16;
/// How near the pointer comes to a line to point at it, in pixels.
const NEAR_PX: f32 = 6.0;
/// The most joins that the text of one table lists.
const LISTED_MAX: usize = 6;

/// The two ends of a line and its two control points, in the view.
pub(super) fn curve(
    layout: &Layout,
    edge: &Edge,
    offset: Point<Pixels>,
    zoom: f32,
) -> Option<[Point<Pixels>; 4]> {
    let a = layout.nodes.get(edge.parent)?;
    let b = layout.nodes.get(edge.child)?;
    let place = |x: f32, y: f32| offset + point(px(x * zoom), px(y * zoom));
    let from = place(a.x + NODE_W, a.y + NODE_H / 2.0);
    let to = place(b.x, b.y + NODE_H / 2.0);
    let bend = px((f32::from(to.x - from.x).abs() / 2.0).max(20.0));
    Some([
        from,
        point(from.x + bend, from.y),
        point(to.x - bend, to.y),
        to,
    ])
}

fn at(c: &[Point<Pixels>; 4], t: f32) -> (f32, f32) {
    let u = 1.0 - t;
    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    let x = c.iter().zip(w).map(|(p, w)| f32::from(p.x) * w).sum();
    let y = c.iter().zip(w).map(|(p, w)| f32::from(p.y) * w).sum();
    (x, y)
}

/// The line nearest to `pointer`, in the view, if it is near enough.
pub(super) fn near(
    layout: &Layout,
    shown: &[bool],
    (offset, zoom): (Point<Pixels>, f32),
    pointer: Point<Pixels>,
) -> Option<usize> {
    let (px_, py_) = (f32::from(pointer.x), f32::from(pointer.y));
    let mut best: Option<(usize, f32)> = None;
    for (index, edge) in layout.edges.iter().enumerate() {
        let seen = shown.get(edge.parent).copied().unwrap_or(false)
            || shown.get(edge.child).copied().unwrap_or(false);
        let Some(c) = curve(layout, edge, offset, zoom).filter(|_| seen) else {
            continue;
        };
        for step in 0..=SAMPLES {
            let (x, y) = at(&c, f32::from(step) / f32::from(SAMPLES));
            let d = ((x - px_).powi(2) + (y - py_).powi(2)).sqrt();
            if d <= NEAR_PX && best.is_none_or(|(_, b)| d < b) {
                best = Some((index, d));
            }
        }
    }
    best.map(|(index, _)| index)
}

/// "Customer to Order by CustNum".
pub(super) fn edge_text(layout: &Layout, edge: &Edge) -> String {
    let name = |at: usize| layout.nodes.get(at).map_or("", |n| n.name.as_str());
    format!(
        "{} to {} by {}",
        name(edge.parent),
        name(edge.child),
        edge.fields.join(", ")
    )
}

/// "joins Customer by CustNum, OrderLine by Order-num".
pub(super) fn joins_of(layout: &Layout, node: usize) -> String {
    let mut parts = Vec::new();
    let mut total = 0;
    for edge in &layout.edges {
        let other = if edge.parent == node {
            edge.child
        } else if edge.child == node {
            edge.parent
        } else {
            continue;
        };
        total += 1;
        if parts.len() < LISTED_MAX {
            let name = layout.nodes.get(other).map_or("", |n| n.name.as_str());
            parts.push(format!("{name} by {}", edge.fields.join(", ")));
        }
    }
    if total == 0 {
        return "joins no table".to_string();
    }
    let more = total - parts.len();
    let mut text = format!("joins {}", parts.join(", "));
    if more > 0 {
        text.push_str(&format!(", and {more} more"));
    }
    text
}
