//! Automatic layout: each container is laid out as a layered graph, innermost first.
use crate::catalog::{self, Shape};
use crate::model::{Node, Page};
use crate::route::{SEQ_STEP, SEQ_TOP};
use eframe::egui::{pos2, vec2, Rect, Vec2};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    #[default]
    Right,
    Down,
}

const PAD: f32 = 24.0;
const HEADER: f32 = 42.0;
const GAP: f32 = 30.0;

/// Size of the slot a node needs, and where the node sits inside it.
fn slot(n: &Node) -> (Vec2, Vec2) {
    let o = n.outer();
    let r = n.rect();
    (o.size(), r.min - o.min)
}

pub fn layout(page: &mut Page, dir: Direction) {
    if page.nodes.is_empty() {
        return;
    }
    for e in &mut page.edges {
        e.waypoints.clear();
    }
    if page.nodes.iter().filter(|n| !n.is_box()).all(|n| n.kind == "uml.lifeline" || n.kind == "shape.note" || n.kind == "shape.text")
        && page.nodes.iter().any(|n| n.kind == "uml.lifeline")
    {
        return sequence(page);
    }
    let idx: HashMap<String, usize> = page.nodes.iter().enumerate().map(|(i, n)| (n.id.clone(), i)).collect();
    let parent: Vec<Option<usize>> = page.nodes.iter().map(|n| n.parent.as_ref().and_then(|p| idx.get(p).copied())).collect();
    let mut kids: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (i, p) in parent.iter().enumerate() {
        kids.entry(*p).or_default().push(i);
    }
    let chain = |mut i: usize| {
        let mut v = vec![i];
        while let Some(p) = parent[i] {
            v.push(p);
            i = p;
        }
        v
    };
    // Lift every edge to the pair of siblings below its endpoints' common ancestor.
    let mut links: HashMap<Option<usize>, Vec<(usize, usize, bool)>> = HashMap::new();
    for e in &page.edges {
        let (a, b) = (chain(idx[&e.from]), chain(idx[&e.to]));
        let common = a.iter().find(|x| b.contains(x)).copied();
        let below = |c: &[usize]| c.iter().take_while(|x| Some(**x) != common).last().copied();
        if let (Some(x), Some(y)) = (below(&a), below(&b)) {
            if x != y {
                // Inheritance points at the parent, which is drawn first.
                let (x, y) = if e.arrow == crate::model::Arrow::Hollow { (y, x) } else { (x, y) };
                links.entry(common).or_default().push((x, y, !e.label.is_empty()));
            }
        }
    }
    let mut rel: Vec<Vec2> = vec![Vec2::ZERO; page.nodes.len()];
    arrange(page, None, &kids, &links, &mut rel, dir);
    fn place(page: &mut Page, at: Vec2, who: Option<usize>, kids: &HashMap<Option<usize>, Vec<usize>>, rel: &[Vec2]) {
        for &k in kids.get(&who).into_iter().flatten() {
            let p = at + rel[k];
            (page.nodes[k].x, page.nodes[k].y) = (p.x.round(), p.y.round());
            place(page, p, Some(k), kids, rel);
        }
    }
    place(page, vec2(40.0, 40.0), None, &kids, &rel);
}

fn arrange(page: &mut Page, who: Option<usize>, kids: &HashMap<Option<usize>, Vec<usize>>, links: &HashMap<Option<usize>, Vec<(usize, usize, bool)>>, rel: &mut [Vec2], dir: Direction) {
    let Some(ch) = kids.get(&who) else { return };
    for &c in ch {
        if page.nodes[c].is_box() {
            arrange(page, Some(c), kids, links, rel, dir);
        }
    }
    let empty = vec![];
    let ls = links.get(&who).unwrap_or(&empty);
    let origin = if who.is_some() { vec2(PAD, HEADER) } else { Vec2::ZERO };
    let linked: HashSet<usize> = ls.iter().flat_map(|l| [l.0, l.1]).collect();
    let (conn, free): (Vec<usize>, Vec<usize>) = ch.iter().partition(|c| linked.contains(c));
    let mut extent = Vec2::ZERO;

    if !conn.is_empty() {
        // Longest-path layering with back edges ignored.
        let mut succ: HashMap<usize, Vec<usize>> = HashMap::new();
        // Siblings linked both ways (peer zones, active/active pairs) belong side by side, not in sequence.
        for l in ls.iter().filter(|l| !ls.iter().any(|m| m.0 == l.1 && m.1 == l.0)) {
            let v = succ.entry(l.0).or_default();
            if !v.contains(&l.1) {
                v.push(l.1);
            }
        }
        let mut state: HashMap<usize, u8> = HashMap::new();
        let mut order: Vec<usize> = vec![];
        let mut dag: Vec<(usize, usize)> = vec![];
        let indeg = |x: usize| ls.iter().filter(|l| l.1 == x).count();
        let mut roots = conn.clone();
        roots.sort_by_key(|&x| (indeg(x) > 0, ls.iter().position(|l| l.0 == x).unwrap_or(usize::MAX)));
        for r in roots {
            if state.contains_key(&r) {
                continue;
            }
            let mut stack = vec![(r, 0usize)];
            state.insert(r, 1);
            while let Some((x, i)) = stack.pop() {
                if let Some(&y) = succ.get(&x).and_then(|s| s.get(i)) {
                    stack.push((x, i + 1));
                    match state.get(&y) {
                        Some(1) => {}
                        Some(_) => dag.push((x, y)),
                        None => {
                            dag.push((x, y));
                            state.insert(y, 1);
                            stack.push((y, 0));
                        }
                    }
                } else {
                    state.insert(x, 2);
                    order.push(x);
                }
            }
        }
        order.reverse();
        let mut layer: HashMap<usize, usize> = conn.iter().map(|&c| (c, 0)).collect();
        for &x in &order {
            for (_, y) in dag.iter().filter(|d| d.0 == x) {
                let v = layer[&x] + 1;
                if layer[y] < v {
                    layer.insert(*y, v);
                }
            }
        }
        // Pull pure sources next to their first consumer.
        for &x in &order {
            if !dag.iter().any(|d| d.1 == x) {
                if let Some(m) = dag.iter().filter(|d| d.0 == x).map(|d| layer[&d.1]).min() {
                    layer.insert(x, m.saturating_sub(1));
                }
            }
        }
        let depth = layer.values().max().unwrap() + 1;
        let mut rows: Vec<Vec<usize>> = vec![vec![]; depth];
        for &c in &conn {
            rows[layer[&c]].push(c);
        }
        rows.retain(|r| !r.is_empty());
        for sweep in 0..6 {
            let pos: HashMap<usize, f32> = rows.iter().flat_map(|r| r.iter().enumerate().map(|(i, &c)| (c, (i as f32 + 0.5) / r.len() as f32))).collect();
            for r in rows.iter_mut() {
                let key = |c: usize| {
                    let v: Vec<f32> = ls
                        .iter()
                        .filter_map(|l| match sweep % 2 {
                            0 if l.1 == c => Some(pos[&l.0]),
                            1 if l.0 == c => Some(pos[&l.1]),
                            _ => None,
                        })
                        .collect();
                    if v.is_empty() { pos[&c] } else { v.iter().sum::<f32>() / v.len() as f32 }
                };
                let mut k: Vec<(f32, usize)> = r.iter().map(|&c| (key(c), c)).collect();
                k.sort_by(|a, b| a.0.total_cmp(&b.0));
                *r = k.into_iter().map(|x| x.1).collect();
            }
        }
        let main = |v: Vec2| if dir == Direction::Right { v.x } else { v.y };
        let cross = |v: Vec2| if dir == Direction::Right { v.y } else { v.x };
        let make = |m: f32, c: f32| if dir == Direction::Right { vec2(m, c) } else { vec2(c, m) };
        let size: HashMap<usize, Vec2> = conn.iter().map(|&c| (c, slot(&page.nodes[c]).0)).collect();
        let span = |r: &Vec<usize>| r.iter().map(|c| cross(size[c])).sum::<f32>() + GAP * (r.len() as f32 - 1.0);
        let widest = rows.iter().map(&span).fold(0.0, f32::max);
        // Cross coordinates: start centred, then drift towards neighbours without overlapping.
        let mut at: HashMap<usize, f32> = HashMap::new();
        for r in &rows {
            let mut c = (widest - span(r)) / 2.0;
            for x in r {
                at.insert(*x, c + cross(size[x]) / 2.0);
                c += cross(size[x]) + GAP;
            }
        }
        for _ in 0..8 {
            for r in &rows {
                for (i, x) in r.iter().enumerate() {
                    let v: Vec<f32> = ls.iter().filter_map(|l| if l.0 == *x { Some(at[&l.1]) } else if l.1 == *x { Some(at[&l.0]) } else { None }).collect();
                    let half = cross(size[x]) / 2.0;
                    let lo = if i > 0 { at[&r[i - 1]] + cross(size[&r[i - 1]]) / 2.0 + GAP + half } else { half };
                    let hi = if i + 1 < r.len() { at[&r[i + 1]] - cross(size[&r[i + 1]]) / 2.0 - GAP - half } else { widest - half };
                    if lo <= hi {
                        at.insert(*x, (v.iter().sum::<f32>() / v.len() as f32).clamp(lo, hi));
                    }
                }
            }
        }
        let low = conn.iter().map(|c| at[c] - cross(size[c]) / 2.0).fold(f32::MAX, f32::min);
        let mut m = 0.0;
        for (i, r) in rows.iter().enumerate() {
            let thick = r.iter().map(|c| main(size[c])).fold(0.0, f32::max);
            for c in r {
                let p = make(m + (thick - main(size[c])) / 2.0, at[c] - low - cross(size[c]) / 2.0);
                rel[*c] = origin + p + slot(&page.nodes[*c]).1;
                extent = extent.max(p + size[c]);
            }
            let labelled = ls.iter().any(|l| l.2 && (r.contains(&l.0) != r.contains(&l.1)));
            let fan = ls.iter().filter(|l| r.contains(&l.0) != r.contains(&l.1)).count().min(8) as f32;
            if i + 1 < rows.len() {
                m += thick + if labelled && dir == Direction::Right { 118.0 } else { 58.0 } + fan * 4.0;
            }
        }
    }

    if !free.is_empty() {
        // Unconnected siblings: a compact grid, containers first.
        let mut f = free;
        f.sort_by_key(|&c| !page.nodes[c].is_box());
        let boxes = f.iter().filter(|&&c| page.nodes[c].is_box()).count();
        let mut y = if extent.y > 0.0 { extent.y + GAP } else { 0.0 };
        for group in [f[..boxes].to_vec(), f[boxes..].to_vec()] {
            if group.is_empty() {
                continue;
            }
            let area_w = extent.x;
            let sizes: Vec<Vec2> = group.iter().map(|&c| slot(&page.nodes[c]).0).collect();
            let cols = (group.len() as f32).sqrt().ceil();
            let avg = sizes.iter().map(|s| s.x).sum::<f32>() / sizes.len() as f32;
            let limit = (cols * (avg + GAP)).max(area_w + 1.0);
            let (mut x, mut row) = (0.0, 0.0f32);
            for (&c, s) in group.iter().zip(&sizes) {
                if x > 0.0 && x + s.x > limit {
                    x = 0.0;
                    y += row + GAP;
                    row = 0.0;
                }
                rel[c] = origin + vec2(x, y) + slot(&page.nodes[c]).1;
                extent = extent.max(vec2(x + s.x, y + s.y));
                x += s.x + GAP;
                row = row.max(s.y);
            }
            y += row + GAP;
        }
    }
    if let Some(w) = who {
        let title = crate::scene::header_width(&page.nodes[w]) + 14.0;
        page.nodes[w].w = (extent.x + 2.0 * PAD).max(title.min(420.0)).max(150.0).ceil();
        page.nodes[w].h = (extent.y + HEADER + PAD).ceil();
    }
}

fn sequence(page: &mut Page) {
    let n = page.edges.len() as f32;
    let mut x = 40.0;
    let widest = page.edges.iter().map(|e| crate::scene::text_width(&e.label, 11.0, false).min(170.0)).fold(0.0, f32::max);
    for l in page.nodes.iter_mut().filter(|n| n.kind == "uml.lifeline") {
        (l.x, l.y, l.h) = (x, 60.0, SEQ_TOP + n * SEQ_STEP + 16.0);
        x += (l.w + 50.0).max(widest + 50.0);
    }
    let mut y = 60.0;
    for o in page.nodes.iter_mut().filter(|n| !n.is_box() && n.kind != "uml.lifeline") {
        (o.x, o.y) = (x, y);
        y += o.h + GAP;
    }
    fit_parents(page);
}

/// Grow (never shrink) containers so they enclose their contents.
pub fn fit_parents(page: &mut Page) {
    let d = page.depths();
    let mut order: Vec<usize> = (0..page.nodes.len()).filter(|&i| page.nodes[i].is_box()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(d[&page.nodes[i].id]));
    for i in order {
        let id = page.nodes[i].id.clone();
        let inner = page
            .nodes
            .iter()
            .filter(|n| n.parent.as_deref() == Some(&id))
            .map(|n| if n.is_box() { Rect::from_min_size(pos2(n.x, n.y), vec2(n.w, n.h)) } else { n.outer() })
            .reduce(|a, b| a.union(b));
        if let Some(r) = inner {
            let n = &mut page.nodes[i];
            let own = Rect::from_min_size(pos2(n.x, n.y), vec2(n.w, n.h));
            let want = own.union(Rect::from_min_max(r.min - vec2(PAD / 2.0, HEADER - 6.0), r.max + Vec2::splat(PAD / 2.0)));
            (n.x, n.y, n.w, n.h) = (want.left(), want.top(), want.width(), want.height());
        }
    }
}

/// Put a newly added node in the first free spot of its parent (or beside the drawing).
pub fn place_new(page: &mut Page, id: &str) {
    let Some(n) = page.node(id).cloned() else { return };
    let (size, off) = slot(&n);
    let taken: Vec<Rect> = page.nodes.iter().filter(|o| o.id != id && o.parent == n.parent).map(|o| o.outer().expand(10.0)).collect();
    let (origin, width) = match n.parent.as_ref().and_then(|p| page.node(p)) {
        Some(p) => (pos2(p.x + PAD, p.y + HEADER), p.w - 2.0 * PAD),
        None => {
            let b = taken.iter().copied().reduce(|a, b| a.union(b));
            b.map_or((pos2(40.0, 40.0), 900.0), |b| (pos2(b.left() + 10.0, b.top() + 10.0), (b.width() + 160.0).max(900.0)))
        }
    };
    let mut at = origin;
    'search: for row in 0..400 {
        let mut x = 0.0;
        while x == 0.0 || x + size.x <= width {
            let r = Rect::from_min_size(origin + vec2(x, row as f32 * 20.0), size);
            if !taken.iter().any(|t| t.intersects(r)) {
                at = r.min;
                break 'search;
            }
            x += 20.0;
        }
    }
    let node = page.node_mut(id).unwrap();
    (node.x, node.y) = (at.x + off.x, at.y + off.y);
    make_room(page, id);
}

/// Grow the containers around a node just enough to hold it, sliding neighbours aside instead of covering them.
fn make_room(page: &mut Page, id: &str) {
    let mut inner = id.to_string();
    let Some(mut need) = page.node(id).map(|n| if n.is_box() { n.rect() } else { n.outer() }) else { return };
    while let Some(pid) = page.node(&inner).and_then(|n| n.parent.clone()) {
        let b = page.node(&pid).unwrap();
        let old = Rect::from_min_size(pos2(b.x, b.y), vec2(b.w, b.h));
        let new = old.union(Rect::from_min_max(need.min - vec2(PAD / 2.0, HEADER - 6.0), need.max + Vec2::splat(PAD / 2.0)));
        if new == old {
            return;
        }
        let siblings: Vec<(String, Rect)> = page.nodes.iter().filter(|n| n.id != pid && n.parent == b.parent).map(|n| (n.id.clone(), n.outer())).collect();
        let grow = new.max - old.max;
        let hit = |s: &Rect| s.intersects(new.expand(8.0));
        // Everything below (or to the right) moves together, which keeps the drawing's rows and columns.
        let below = siblings.iter().any(|(_, r)| r.top() >= old.bottom() - 1.0 && hit(r));
        let right = siblings.iter().any(|(_, r)| r.left() >= old.right() - 1.0 && hit(r));
        for (sid, r) in &siblings {
            let d = vec2(if right && r.left() >= old.right() - 1.0 { grow.x } else { 0.0 }, if below && r.top() >= old.bottom() - 1.0 { grow.y } else { 0.0 });
            if d != Vec2::ZERO {
                page.translate(&HashSet::from([sid.clone()]), d);
            }
        }
        let b = page.node_mut(&pid).unwrap();
        (b.x, b.y, b.w, b.h) = (new.left(), new.top(), new.width(), new.height());
        // The next container out must hold this one and every neighbour that slid.
        need = siblings.iter().filter_map(|(s, r)| page.node(s).map(|n| n.outer()).filter(|o| o != r)).fold(new, |a, r| a.union(r));
        inner = pid;
    }
}

/// Sensible box height for a class or table with this many body lines.
pub fn table_height(kind: &str, body: &str) -> Option<f32> {
    let tabular = matches!(kind, "uml.class" | "uml.interface" | "uml.enum" | "er.entity");
    (tabular && catalog::shape_of(kind) == Shape::Vector).then(|| {
        let seps = body.lines().filter(|l| l.trim().starts_with("---")).count() as f32;
        let rows = body.lines().count() as f32 - seps;
        (if kind == "uml.interface" || kind == "uml.enum" { 40.0 } else { 28.0 }) + rows * 16.0 + seps * 5.0 + 12.0
    })
}
