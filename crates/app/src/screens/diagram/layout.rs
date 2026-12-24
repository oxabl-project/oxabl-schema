//! Where each table goes. The same tables and relations give the same places.
//!
//! Tables that relate are laid out in columns, parents left of children;
//! groups of related tables are packed in shelves; tables with no relation
//! fill a block at the end.

use std::collections::{HashMap, VecDeque};

use oxabl_schema_api::Relation;

pub const NODE_W: f32 = 200.0;
pub const NODE_H: f32 = 44.0;
const GAP_X: f32 = 80.0;
const GAP_Y: f32 = 20.0;
const GROUP_GAP: f32 = 120.0;
/// The most tables that a layout places.
pub const TABLES_MAX: usize = 20_000;
/// The most relations that a layout draws.
pub const RELATIONS_MAX: usize = 100_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub name: String,
    pub fields: u32,
    pub relations: u32,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    pub parent: usize,
    pub child: usize,
    pub fields: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layout {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub width: f32,
    pub height: f32,
}

impl Layout {
    #[must_use]
    pub fn find(&self, name: &str) -> Option<usize> {
        self.nodes
            .iter()
            .position(|n| n.name.eq_ignore_ascii_case(name))
    }
}

struct Graph {
    names: Vec<(String, u32)>,
    edges: Vec<Edge>,
    children: Vec<Vec<usize>>,
    parents: Vec<Vec<usize>>,
}

fn graph(tables: &[(String, u32)], relations: &[Relation]) -> Graph {
    let mut names: Vec<(String, u32)> = tables.iter().take(TABLES_MAX).cloned().collect();
    names.sort_by_key(|a| a.0.to_lowercase());
    let index: HashMap<String, usize> = names
        .iter()
        .enumerate()
        .map(|(at, (name, _))| (name.to_lowercase(), at))
        .collect();
    let mut edges = Vec::new();
    let mut children = vec![Vec::new(); names.len()];
    let mut parents = vec![Vec::new(); names.len()];
    for relation in relations.iter().take(RELATIONS_MAX) {
        let parent = index.get(&relation.parent.to_lowercase());
        let child = index.get(&relation.child.to_lowercase());
        if let (Some(&parent), Some(&child)) = (parent, child) {
            if parent == child || children[parent].contains(&child) {
                continue;
            }
            children[parent].push(child);
            parents[child].push(parent);
            edges.push(Edge {
                parent,
                child,
                fields: relation.fields.clone(),
            });
        }
    }
    Graph {
        names,
        edges,
        children,
        parents,
    }
}

/// The groups of related tables, the largest first, then the tables alone.
fn groups(g: &Graph) -> (Vec<Vec<usize>>, Vec<usize>) {
    let mut seen = vec![false; g.names.len()];
    let mut found = Vec::new();
    let mut alone = Vec::new();
    for start in 0..g.names.len() {
        if seen[start] {
            continue;
        }
        seen[start] = true;
        let mut members = vec![start];
        let mut queue = VecDeque::from([start]);
        while let Some(at) = queue.pop_front() {
            for &next in g.children[at].iter().chain(&g.parents[at]) {
                if !seen[next] {
                    seen[next] = true;
                    members.push(next);
                    queue.push_back(next);
                }
            }
        }
        if members.len() == 1 {
            alone.push(start);
        } else {
            found.push(members);
        }
    }
    found.sort_by(|a, b| b.len().cmp(&a.len()).then(a[0].cmp(&b[0])));
    (found, alone)
}

/// Columns of one group: a table is one column right of its farthest parent,
/// so every relation points right, but the ones of a cycle.
fn columns(g: &Graph, members: &[usize]) -> Vec<Vec<usize>> {
    let inside: HashMap<usize, ()> = members.iter().map(|m| (*m, ())).collect();
    let mut waiting: HashMap<usize, usize> = members
        .iter()
        .map(|m| {
            (
                *m,
                g.parents[*m]
                    .iter()
                    .filter(|p| inside.contains_key(p))
                    .count(),
            )
        })
        .collect();
    let mut depth: HashMap<usize, usize> = HashMap::with_capacity(members.len());
    let mut queue: VecDeque<usize> = members
        .iter()
        .copied()
        .filter(|m| waiting.get(m) == Some(&0))
        .collect();
    for _ in 0..members.len() {
        let at = match queue.pop_front() {
            Some(at) => at,
            None => match members.iter().copied().find(|m| !depth.contains_key(m)) {
                Some(stuck) => stuck,
                None => break,
            },
        };
        if depth.contains_key(&at) {
            continue;
        }
        let d = g.parents[at]
            .iter()
            .filter_map(|p| depth.get(p))
            .map(|d| d + 1)
            .max()
            .unwrap_or(0);
        depth.insert(at, d);
        for &child in &g.children[at] {
            if let Some(count) = waiting.get_mut(&child) {
                *count = count.saturating_sub(1);
                if *count == 0 && !depth.contains_key(&child) {
                    queue.push_back(child);
                }
            }
        }
    }
    let deepest = depth.values().copied().max().unwrap_or(0);
    let mut cols = vec![Vec::new(); deepest + 1];
    for &member in members {
        cols[depth.get(&member).copied().unwrap_or(0)].push(member);
    }
    order_columns(g, &mut cols);
    cols.retain(|c| !c.is_empty());
    cols
}

/// Orders each column by where its parents sit, for fewer crossings.
fn order_columns(g: &Graph, cols: &mut [Vec<usize>]) {
    let mut place: HashMap<usize, usize> = HashMap::new();
    for col in cols.iter_mut() {
        let key = |m: &usize| {
            let at: Vec<usize> = g.parents[*m]
                .iter()
                .filter_map(|p| place.get(p))
                .copied()
                .collect();
            let mean = if at.is_empty() {
                usize::MAX
            } else {
                at.iter().sum::<usize>() / at.len()
            };
            (mean, *m)
        };
        col.sort_by_key(key);
        for (row, member) in col.iter().enumerate() {
            place.insert(*member, row);
        }
    }
}

struct Shelf {
    x: f32,
    y: f32,
    height: f32,
    width_max: f32,
}

impl Shelf {
    /// The top left corner of a box of `w` by `h`, on this shelf or the next.
    fn place(&mut self, w: f32, h: f32) -> (f32, f32) {
        if self.x > 0.0 && self.x + w > self.width_max {
            self.y += self.height + GROUP_GAP;
            self.x = 0.0;
            self.height = 0.0;
        }
        let at = (self.x, self.y);
        self.x += w + GROUP_GAP;
        self.height = self.height.max(h);
        at
    }
}

/// Places every table. It may take a while for many tables: run it off the window's thread.
#[must_use]
pub fn layout(tables: &[(String, u32)], relations: &[Relation]) -> Layout {
    let g = graph(tables, relations);
    let (found, alone) = groups(&g);
    let mut nodes: Vec<Node> = g
        .names
        .iter()
        .enumerate()
        .map(|(at, (name, fields))| Node {
            name: name.clone(),
            fields: *fields,
            relations: u32::try_from(g.children[at].len() + g.parents[at].len())
                .unwrap_or(u32::MAX),
            x: 0.0,
            y: 0.0,
        })
        .collect();
    let area = nodes.len() as f32 * (NODE_W + GAP_X) * (NODE_H + GAP_Y);
    let mut shelf = Shelf {
        x: 0.0,
        y: 0.0,
        height: 0.0,
        width_max: (area.sqrt() * 1.6).max(NODE_W * 4.0),
    };
    for members in &found {
        let cols = columns(&g, members);
        let tallest = cols.iter().map(Vec::len).max().unwrap_or(1) as f32;
        let w = cols.len() as f32 * (NODE_W + GAP_X) - GAP_X;
        let h = tallest * (NODE_H + GAP_Y) - GAP_Y;
        let (x0, y0) = shelf.place(w, h);
        for (c, col) in cols.iter().enumerate() {
            for (r, member) in col.iter().enumerate() {
                nodes[*member].x = x0 + c as f32 * (NODE_W + GAP_X);
                nodes[*member].y = y0 + r as f32 * (NODE_H + GAP_Y);
            }
        }
    }
    if !alone.is_empty() {
        let root = alone.len().isqrt();
        let per_row = if root * root < alone.len() {
            root + 1
        } else {
            root
        }
        .max(1);
        let rows = alone.len().div_ceil(per_row);
        let w = per_row as f32 * (NODE_W + GAP_Y) - GAP_Y;
        let h = rows as f32 * (NODE_H + GAP_Y) - GAP_Y;
        let (x0, y0) = shelf.place(w, h);
        for (k, member) in alone.iter().enumerate() {
            nodes[*member].x = x0 + (k % per_row) as f32 * (NODE_W + GAP_Y);
            nodes[*member].y = y0 + (k / per_row) as f32 * (NODE_H + GAP_Y);
        }
    }
    finish(nodes, g.edges)
}

fn finish(nodes: Vec<Node>, edges: Vec<Edge>) -> Layout {
    let width = nodes.iter().map(|n| n.x + NODE_W).fold(0.0, f32::max);
    let height = nodes.iter().map(|n| n.y + NODE_H).fold(0.0, f32::max);
    Layout {
        nodes,
        edges,
        width,
        height,
    }
}

/// One table with its parents on the left and its children on the right.
#[must_use]
pub fn neighbours(tables: &[(String, u32)], relations: &[Relation], center: &str) -> Layout {
    let near: Vec<&Relation> = relations
        .iter()
        .take(RELATIONS_MAX)
        .filter(|r| r.parent.eq_ignore_ascii_case(center) || r.child.eq_ignore_ascii_case(center))
        .collect();
    let mut wanted: Vec<String> = vec![center.to_lowercase()];
    for relation in &near {
        wanted.push(relation.parent.to_lowercase());
        wanted.push(relation.child.to_lowercase());
    }
    let some: Vec<(String, u32)> = tables
        .iter()
        .filter(|(name, _)| wanted.contains(&name.to_lowercase()))
        .cloned()
        .collect();
    let near: Vec<Relation> = near.into_iter().cloned().collect();
    let g = graph(&some, &near);
    let mut nodes: Vec<Node> = Vec::with_capacity(g.names.len());
    let mut cols: [Vec<usize>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for (at, (name, _)) in g.names.iter().enumerate() {
        let col = if name.eq_ignore_ascii_case(center) {
            1
        } else if g.children[at]
            .iter()
            .any(|c| g.names[*c].0.eq_ignore_ascii_case(center))
        {
            0
        } else {
            2
        };
        cols[col].push(at);
    }
    let tallest = cols.iter().map(Vec::len).max().unwrap_or(1) as f32;
    for (at, (name, fields)) in g.names.iter().enumerate() {
        let col = cols.iter().position(|c| c.contains(&at)).unwrap_or(1);
        let row = cols[col].iter().position(|m| *m == at).unwrap_or(0);
        let offset = (tallest - cols[col].len() as f32) * (NODE_H + GAP_Y) / 2.0;
        nodes.push(Node {
            name: name.clone(),
            fields: *fields,
            relations: u32::try_from(g.children[at].len() + g.parents[at].len())
                .unwrap_or(u32::MAX),
            x: col as f32 * (NODE_W + GAP_X * 2.0),
            y: offset + row as f32 * (NODE_H + GAP_Y),
        });
    }
    finish(nodes, g.edges)
}
