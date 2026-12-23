//! Connector routing: picks sides, spreads ports, and scores a handful of elbow paths against obstacles.
use crate::model::{Page, Routing};
use eframe::egui::{pos2, vec2, Pos2, Rect, Vec2};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct Routed {
    pub edge: usize,
    pub pts: Vec<Pos2>,
    pub label_at: Pos2,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Side {
    L,
    R,
    T,
    B,
}
use Side::*;

impl Side {
    fn dir(self) -> Vec2 {
        match self {
            L => vec2(-1.0, 0.0),
            R => vec2(1.0, 0.0),
            T => vec2(0.0, -1.0),
            B => vec2(0.0, 1.0),
        }
    }
    fn horizontal(self) -> bool {
        matches!(self, L | R)
    }
}

struct End {
    rect: Rect,
    outer: Rect,
}

impl End {
    fn port(&self, s: Side, frac: f32) -> Pos2 {
        let r = self.rect;
        match s {
            L => pos2(r.left(), r.top() + r.height() * frac),
            R => pos2(r.right(), r.top() + r.height() * frac),
            T => pos2(r.left() + r.width() * frac, r.top()),
            B => pos2(r.left() + r.width() * frac, self.outer.bottom()),
        }
    }
}

const STUB: f32 = 18.0;

/// Candidate orthogonal paths between two ports.
fn paths(p: Pos2, a: Side, q: Pos2, b: Side, quick: bool) -> Vec<Vec<Pos2>> {
    // Work with the leaving axis horizontal; flip back at the end.
    let flip = !a.horizontal();
    let f = |v: Pos2| if flip { pos2(v.y, v.x) } else { v };
    let sgn = |s: Side| if flip { s.dir().y } else { s.dir().x };
    let (p1, q1) = (f(p), f(q));
    let sa = sgn(a);
    let mut out: Vec<Vec<Pos2>> = vec![];
    if a.horizontal() == b.horizontal() {
        let sb = sgn(b);
        let (x1, x2) = (p1.x + sa * STUB, q1.x + sb * STUB);
        if sa != sb {
            if (x2 - x1) * sa >= -STUB {
                if (p1.y - q1.y).abs() < 1.0 {
                    out.push(vec![p1, q1]);
                }
                let fr: &[f32] = if quick { &[0.5] } else { &[0.5, 0.3, 0.7, 0.12, 0.88] };
                for t in fr {
                    let x = p1.x + (q1.x - p1.x) * t;
                    out.push(vec![p1, pos2(x, p1.y), pos2(x, q1.y), q1]);
                }
            }
            if !quick {
                let mid = (p1.y + q1.y) / 2.0;
                for y in [mid, p1.y.min(q1.y) - 70.0, p1.y.max(q1.y) + 70.0] {
                    out.push(vec![p1, pos2(x1, p1.y), pos2(x1, y), pos2(x2, y), pos2(x2, q1.y), q1]);
                }
            }
        } else {
            for d in [0.0, 24.0] {
                let x = if sa > 0.0 { x1.max(x2) + d } else { x1.min(x2) - d };
                out.push(vec![p1, pos2(x, p1.y), pos2(x, q1.y), q1]);
            }
        }
    } else {
        // Perpendicular: an L if both ends face the corner.
        let sb = if flip { b.dir().x } else { b.dir().y };
        let c = pos2(q1.x, p1.y);
        if (c.x - p1.x) * sa > 4.0 && (c.y - q1.y) * sb > 4.0 {
            out.push(vec![p1, c, q1]);
        } else if !quick {
            let (x, y) = (p1.x + sa * STUB, q1.y + sb * STUB);
            out.push(vec![p1, pos2(x, p1.y), pos2(x, y), pos2(q1.x, y), q1]);
        }
    }
    for v in &mut out {
        for c in v.iter_mut() {
            *c = f(*c);
        }
    }
    out
}

fn seg_hits(a: Pos2, b: Pos2, r: &Rect) -> bool {
    a.x.min(b.x) < r.right() && a.x.max(b.x) > r.left() && a.y.min(b.y) < r.bottom() && a.y.max(b.y) > r.top()
}

fn overlap(a: Pos2, b: Pos2, c: Pos2, d: Pos2) -> f32 {
    let vert = |p: Pos2, q: Pos2| (p.x - q.x).abs() < 0.5;
    if vert(a, b) && vert(c, d) && (a.x - c.x).abs() < 5.0 {
        (a.y.max(b.y).min(c.y.max(d.y)) - a.y.min(b.y).max(c.y.min(d.y))).max(0.0)
    } else if !vert(a, b) && !vert(c, d) && (a.y - c.y).abs() < 5.0 {
        (a.x.max(b.x).min(c.x.max(d.x)) - a.x.min(b.x).max(c.x.min(d.x))).max(0.0)
    } else {
        0.0
    }
}

fn length(p: &[Pos2]) -> f32 {
    p.windows(2).map(|w| w[0].distance(w[1])).sum()
}

fn border_point(r: Rect, toward: Pos2) -> Pos2 {
    let (c, d) = (r.center(), toward - r.center());
    if d.length() < 0.01 {
        return c;
    }
    let t = (r.width() / 2.0 / d.x.abs().max(1e-3)).min(r.height() / 2.0 / d.y.abs().max(1e-3));
    c + d * t.min(1.0)
}

fn natural_sides(a: &End, b: &End) -> (Side, Side) {
    let dx = (b.rect.left() - a.rect.right()).max(a.rect.left() - b.rect.right());
    let dy = (b.rect.top() - a.outer.bottom()).max(a.rect.top() - b.outer.bottom());
    if dx >= dy {
        if b.rect.center().x >= a.rect.center().x { (R, L) } else { (L, R) }
    } else if b.rect.center().y >= a.rect.center().y {
        (B, T)
    } else {
        (T, B)
    }
}

fn mid_label(pts: &[Pos2]) -> Pos2 {
    // Centre of the longest segment, with a preference for horizontal ones so text sits along the line.
    let score = |w: &[Pos2]| w[0].distance(w[1]) * if (w[0].y - w[1].y).abs() < 1.0 { 1.6 } else { 1.0 };
    pts.windows(2)
        .max_by(|a, b| score(a).total_cmp(&score(b)))
        .map(|w| w[0] + (w[1] - w[0]) * 0.5)
        .unwrap_or(pts[0])
}

pub const SEQ_TOP: f32 = 84.0;
pub const SEQ_STEP: f32 = 44.0;

/// Route every visible edge. `quick` trades quality for speed while something large is being dragged.
pub fn route_page(page: &Page, quick: bool) -> Vec<Routed> {
    let shown = page.stand_ins();
    let idx = page.index();
    let ends: Vec<End> = page.nodes.iter().map(|n| {
        let (rect, mut outer) = (n.rect(), n.outer());
        outer.max.y = rect.bottom() + crate::scene::caption_height(n);
        End { rect, outer }
    }).collect();
    let mut chain: Vec<Vec<usize>> = vec![vec![]; page.nodes.len()];
    for (i, n) in page.nodes.iter().enumerate() {
        let mut cur = n.parent.as_deref();
        while let Some(&p) = cur.and_then(|p| idx.get(p)) {
            chain[i].push(p);
            cur = page.nodes[p].parent.as_deref();
            if chain[i].len() > page.nodes.len() {
                break;
            }
        }
    }

    struct Job {
        edge: usize,
        a: usize,
        b: usize,
        sides: (Side, Side),
    }
    let mut out = vec![];
    let mut jobs: Vec<Job> = vec![];
    let mut seq = 0;
    for (i, e) in page.edges.iter().enumerate() {
        let (Some(a), Some(b)) = (shown.get(&e.from), shown.get(&e.to)) else { continue };
        let (a, b) = (idx[a.as_str()], idx[b.as_str()]);
        if a == b && e.from != e.to {
            continue;
        }
        let (ra, rb) = (ends[a].rect, ends[b].rect);
        if page.nodes[a].kind == "uml.lifeline" && page.nodes[b].kind == "uml.lifeline" {
            let y = ra.top().min(rb.top()) + SEQ_TOP + seq as f32 * SEQ_STEP;
            seq += 1;
            let (x1, x2) = (ra.center().x, rb.center().x);
            let pts = if a == b {
                vec![pos2(x1, y - 8.0), pos2(x1 + 46.0, y - 8.0), pos2(x1 + 46.0, y + 10.0), pos2(x1, y + 10.0)]
            } else {
                vec![pos2(x1, y), pos2(x2, y)]
            };
            let label_at = if a == b { pos2(x1 + 50.0 + e.label.len() as f32 * 3.0, y - 18.0) } else { pos2((x1 + x2) / 2.0, y - 10.0) };
            out.push(Routed { edge: i, pts, label_at });
            continue;
        }
        if a == b {
            let r = ra;
            let pts = vec![
                pos2(r.right(), r.center().y - 10.0),
                pos2(r.right() + 30.0, r.center().y - 10.0),
                pos2(r.right() + 30.0, r.top() - 22.0),
                pos2(r.center().x, r.top() - 22.0),
                pos2(r.center().x, r.top()),
            ];
            out.push(Routed { edge: i, label_at: mid_label(&pts), pts });
            continue;
        }
        if !e.waypoints.is_empty() {
            let w: Vec<Pos2> = e.waypoints.iter().map(|p| pos2(p[0], p[1])).collect();
            let mut pts = vec![border_point(ra, w[0])];
            let end = border_point(rb, *w.last().unwrap());
            for p in w.iter().copied().chain([end]) {
                let last = *pts.last().unwrap();
                if e.routing == Routing::Orthogonal && (last.x - p.x).abs() > 1.0 && (last.y - p.y).abs() > 1.0 {
                    // Keep going straight where possible, then turn.
                    let horiz = pts.len() < 2 || (pts[pts.len() - 2].y - last.y).abs() < 1.0;
                    pts.push(if horiz { pos2(p.x, last.y) } else { pos2(last.x, p.y) });
                }
                pts.push(p);
            }
            out.push(Routed { edge: i, label_at: mid_label(&pts), pts });
            continue;
        }
        if chain[b].contains(&a) || chain[a].contains(&b) {
            // Container to its own content: come in from the nearest border.
            let (outer, inner, rev) = if chain[b].contains(&a) { (ra, rb, false) } else { (rb, ra, true) };
            let y = inner.center().y;
            let mut pts = if inner.left() - outer.left() <= outer.right() - inner.right() {
                vec![pos2(outer.left(), y), pos2(inner.left(), y)]
            } else {
                vec![pos2(outer.right(), y), pos2(inner.right(), y)]
            };
            if rev {
                pts.reverse();
            }
            out.push(Routed { edge: i, label_at: mid_label(&pts), pts });
            continue;
        }
        if e.routing == Routing::Straight {
            let pts = vec![border_point(ra, rb.center()), border_point(rb, ra.center())];
            out.push(Routed { edge: i, label_at: mid_label(&pts), pts });
            continue;
        }
        jobs.push(Job { edge: i, a, b, sides: natural_sides(&ends[a], &ends[b]) });
    }

    let boxes: Vec<bool> = page.nodes.iter().map(|n| n.is_box() && !n.collapsed).collect();
    let visible: Vec<bool> = page.nodes.iter().map(|n| shown[&n.id] == n.id).collect();
    let headers: Vec<Rect> = page.nodes.iter().map(|n| Rect::from_min_size(n.rect().min + vec2(6.0, 5.0), vec2(crate::scene::header_width(n).min(n.rect().width()) - 10.0, 22.0))).collect();
    let obstacles = |a: usize, b: usize| -> Vec<(Rect, f32)> {
        let zone = ends[a].outer.union(ends[b].outer).expand(110.0);
        let mut v = vec![];
        for k in (0..page.nodes.len()).filter(|&k| visible[k] && zone.intersects(ends[k].outer)) {
            let o = &ends[k];
            if boxes[k] {
                if !chain[a].contains(&k) && !chain[b].contains(&k) && k != a && k != b {
                    v.push((o.outer.shrink(3.0), 50.0));
                }
                v.push((headers[k], 60.0));
            } else if k == a || k == b {
                // The tile itself, then its caption, so lines may still leave sideways.
                v.push((o.rect.shrink(3.0), 420.0));
                v.push((Rect::from_min_max(pos2(o.outer.left(), o.rect.bottom()), o.outer.max).shrink(4.0), 200.0));
            } else {
                v.push((o.outer.shrink(3.0), 420.0));
            }
        }
        v
    };
    let cost = |p: &[Pos2], obs: &[(Rect, f32)], used: &[(Pos2, Pos2)]| -> f32 {
        let mut c = length(p) + 45.0 * p.len() as f32;
        for w in p.windows(2) {
            c += obs.iter().filter(|o| seg_hits(w[0], w[1], &o.0)).map(|o| o.1).sum::<f32>();
            c += used.iter().map(|u| overlap(w[0], w[1], u.0, u.1) * 2.5).sum::<f32>();
        }
        c
    };

    let obs: Vec<Vec<(Rect, f32)>> = jobs.iter().map(|j| if quick { vec![] } else { obstacles(j.a, j.b) }).collect();
    if !quick {
        for (j, o) in jobs.iter_mut().zip(&obs) {
            let mut best = (f32::MAX, j.sides);
            let natural = j.sides;
            for s in [R, L, T, B] {
                for t in [L, R, T, B] {
                    let (p, q) = (ends[j.a].port(s, 0.5), ends[j.b].port(t, 0.5));
                    let bias = if (s, t) == natural { 0.0 } else { 120.0 };
                    for path in paths(p, s, q, t, false) {
                        let c = cost(&path, o, &[]) + bias;
                        if c < best.0 {
                            best = (c, (s, t));
                        }
                    }
                }
            }
            j.sides = best.1;
        }
    }

    // Spread connectors that share a side, ordered by where they are heading.
    let mut groups: HashMap<(usize, Side), Vec<(f32, usize, bool)>> = HashMap::new();
    for (k, j) in jobs.iter().enumerate() {
        let key = |s: Side, c: Pos2| if s.horizontal() { c.y } else { c.x };
        groups.entry((j.a, j.sides.0)).or_default().push((key(j.sides.0, ends[j.b].rect.center()), k, true));
        groups.entry((j.b, j.sides.1)).or_default().push((key(j.sides.1, ends[j.a].rect.center()), k, false));
    }
    let mut frac = vec![(0.5f32, 0.5f32); jobs.len()];
    for ((node, side), mut v) in groups {
        v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let len = if side.horizontal() { ends[node].rect.height() } else { ends[node].rect.width() };
        let n = v.len() as f32;
        let gap = (len / (n + 1.0)).min(26.0);
        for (i, (_, k, from)) in v.iter().enumerate() {
            let f = 0.5 + (i as f32 - (n - 1.0) / 2.0) * gap / len.max(1.0);
            if *from { frac[*k].0 = f } else { frac[*k].1 = f }
        }
    }

    let mut used: Vec<(Pos2, Pos2)> = vec![];
    for (k, j) in jobs.iter().enumerate() {
        let (mut p, mut q) = (ends[j.a].port(j.sides.0, frac[k].0), ends[j.b].port(j.sides.1, frac[k].1));
        // Straighten connectors that are nearly aligned.
        let facing = j.sides.0.dir() == -j.sides.1.dir();
        if facing && j.sides.0.horizontal() && (p.y - q.y).abs() < 15.0 {
            let y = (p.y + q.y) / 2.0;
            (p.y, q.y) = (y, y);
        } else if facing && !j.sides.0.horizontal() && (p.x - q.x).abs() < 15.0 {
            let x = (p.x + q.x) / 2.0;
            (p.x, q.x) = (x, x);
        }
        if page.edges[j.edge].routing == Routing::Curved {
            let reach = (p.distance(q) * 0.45).clamp(30.0, 220.0);
            let (c1, c2) = (p + j.sides.0.dir() * reach, q + j.sides.1.dir() * reach);
            let pts: Vec<Pos2> = (0..=24)
                .map(|i| {
                    let t = i as f32 / 24.0;
                    let u = 1.0 - t;
                    let v = p.to_vec2() * (u * u * u) + c1.to_vec2() * (3.0 * u * u * t) + c2.to_vec2() * (3.0 * u * t * t) + q.to_vec2() * (t * t * t);
                    v.to_pos2()
                })
                .collect();
            out.push(Routed { edge: j.edge, label_at: pts[12], pts });
            continue;
        }
        let best = paths(p, j.sides.0, q, j.sides.1, quick)
            .into_iter()
            .map(|path| (cost(&path, &obs[k], if quick { &[] } else { &used }), path))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let pts = simplify(best.map(|b| b.1).unwrap_or_else(|| vec![p, pos2(q.x, p.y), q]));
        if !quick {
            used.extend(pts.windows(2).map(|w| (w[0], w[1])));
        }
        out.push(Routed { edge: j.edge, label_at: mid_label(&pts), pts });
    }
    out.sort_by_key(|r| r.edge);
    if !quick {
        spread_labels(page, &mut out, &ends, &boxes, &visible);
    }
    out
}

/// Slide connector labels along their line until they stop covering each other, tiles or captions.
fn spread_labels(page: &Page, out: &mut [Routed], ends: &[End], boxes: &[bool], visible: &[bool]) {
    let solid: Vec<Rect> = (0..ends.len()).filter(|&i| visible[i] && !boxes[i] && page.nodes[i].kind != "uml.lifeline").map(|i| ends[i].rect.union(Rect::from_min_max(ends[i].rect.min, pos2(ends[i].rect.right(), ends[i].outer.bottom())))).collect();
    let mut placed: Vec<Rect> = vec![];
    for r in out.iter_mut() {
        let e = &page.edges[r.edge];
        if e.label.trim().is_empty() || r.pts.len() < 2 || page.nodes.iter().any(|n| n.id == e.from && n.kind == "uml.lifeline") {
            continue;
        }
        let w = crate::scene::text_width(&e.label, 11.0, false);
        let size = vec2(w.min(170.0) + 8.0, 16.0 * (w / 170.0).ceil().max(1.0));
        let score = |p: Pos2| {
            let q = Rect::from_center_size(p, size);
            placed.iter().filter(|x| x.intersects(q)).count() * 3 + solid.iter().filter(|x| x.intersects(q)).count() * 2
        };
        let mut best = (score(r.label_at), r.label_at);
        if best.0 > 0 {
            let mut segs: Vec<(Pos2, Pos2)> = r.pts.windows(2).map(|w| (w[0], w[1])).collect();
            segs.sort_by(|a, b| b.0.distance(b.1).total_cmp(&a.0.distance(a.1)));
            for (a, b) in segs.into_iter().take(3) {
                for t in [0.5, 0.35, 0.65, 0.2, 0.8, 0.1, 0.9] {
                    let p = a + (b - a) * t;
                    let s = score(p);
                    if s < best.0 {
                        best = (s, p);
                    }
                }
            }
        }
        r.label_at = best.1;
        placed.push(Rect::from_center_size(best.1, size));
    }
}

fn simplify(p: Vec<Pos2>) -> Vec<Pos2> {
    let mut o: Vec<Pos2> = Vec::with_capacity(p.len());
    for c in p {
        if o.last().is_some_and(|l| l.distance(c) < 0.5) {
            continue;
        }
        if o.len() >= 2 {
            let (a, b) = (o[o.len() - 2], o[o.len() - 1]);
            if ((b - a).normalized() - (c - b).normalized()).length() < 0.01 {
                o.pop();
            }
        }
        o.push(c);
    }
    o
}

/// Distance from a point to a routed line.
pub fn distance(pts: &[Pos2], p: Pos2) -> f32 {
    pts.windows(2)
        .map(|w| {
            let d = w[1] - w[0];
            let t = if d.length_sq() < 1e-6 { 0.0 } else { ((p - w[0]).dot(d) / d.length_sq()).clamp(0.0, 1.0) };
            p.distance(w[0] + d * t)
        })
        .fold(f32::MAX, f32::min)
}
