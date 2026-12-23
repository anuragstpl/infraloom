//! Turns a page into drawing primitives. The canvas and every image export consume the same list,
//! so what is exported is what is on screen.
use crate::catalog::{self, Shape};
use crate::icons::{Packs, FONT, FONT_BOLD};
use crate::model::{Arrow, Node, Page, Rgb};
use crate::route::Routed;
use eframe::egui::{pos2, vec2, Color32, Pos2, Rect, Vec2};
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub color: Color32,
    pub width: f32,
    pub dashed: bool,
}

#[derive(Clone, Debug)]
pub enum Prim {
    Rect { rect: Rect, radius: f32, fill: Option<Color32>, line: Option<Line> },
    /// Closed shapes are star-shaped around their centroid.
    Poly { pts: Vec<Pos2>, closed: bool, fill: Option<Color32>, line: Option<Line> },
    /// `pos` is the vertical centre of a single line of text.
    Text { pos: Pos2, align: HAlign, size: f32, color: Color32, bold: bool, text: String },
    Glyph { rect: Rect, name: String, color: Rgb },
    Pack { rect: Rect, key: String },
}

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub bg: Color32,
    pub fg: Color32,
    pub muted: Color32,
    pub line: Color32,
    pub surface: Color32,
}

impl Theme {
    pub fn light() -> Self {
        Theme {
            dark: false,
            bg: Color32::from_rgb(252, 253, 254),
            fg: Color32::from_rgb(24, 33, 47),
            muted: Color32::from_rgb(96, 108, 126),
            line: Color32::from_rgb(90, 104, 124),
            surface: Color32::WHITE,
        }
    }
    pub fn dark() -> Self {
        Theme {
            dark: true,
            bg: Color32::from_rgb(20, 24, 31),
            fg: Color32::from_rgb(228, 233, 241),
            muted: Color32::from_rgb(146, 158, 176),
            line: Color32::from_rgb(140, 154, 175),
            surface: Color32::from_rgb(33, 39, 49),
        }
    }
    /// Lighten dark accents on a dark canvas so outlines stay visible.
    fn accent(&self, c: Rgb) -> Color32 {
        if self.dark {
            let m = |v: u8| (v as f32 + (255.0 - v as f32) * 0.35) as u8;
            Color32::from_rgb(m(c.0), m(c.1), m(c.2))
        } else {
            c.color()
        }
    }
    fn mix(&self, c: Color32, k: f32) -> Color32 {
        let m = |a: u8, b: u8| (a as f32 * (1.0 - k) + b as f32 * k).round() as u8;
        Color32::from_rgb(m(self.bg.r(), c.r()), m(self.bg.g(), c.g()), m(self.bg.b(), c.b()))
    }
}

pub fn text_width(s: &str, size: f32, bold: bool) -> f32 {
    type Adv = (HashMap<char, f32>, f32);
    static W: OnceLock<[Adv; 2]> = OnceLock::new();
    let t = W.get_or_init(|| {
        [FONT, FONT_BOLD].map(|data| {
            let f = ttf_parser::Face::parse(data, 0).expect("embedded font");
            let em = f.units_per_em() as f32;
            let map = (32u32..0x250)
                .filter_map(char::from_u32)
                .filter_map(|c| Some((c, f.glyph_hor_advance(f.glyph_index(c)?)? as f32 / em)))
                .collect();
            (map, 0.62)
        })
    });
    let (m, d) = &t[bold as usize];
    s.chars().map(|c| m.get(&c).copied().unwrap_or(if (c as u32) > 0x2E80 { 1.0 } else { *d })).sum::<f32>() * size
}

pub fn wrap(s: &str, size: f32, bold: bool, width: f32, max_lines: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for para in s.lines() {
        let mut cur = String::new();
        for word in para.split_whitespace() {
            let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            if text_width(&cand, size, bold) <= width {
                cur = cand;
                continue;
            }
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            // Break words that are wider than the box (long resource names).
            for c in word.chars() {
                if !cur.is_empty() && text_width(&format!("{cur}{c}"), size, bold) > width {
                    out.push(std::mem::take(&mut cur));
                }
                cur.push(c);
            }
        }
        out.push(cur);
    }
    if out.len() > max_lines {
        out.truncate(max_lines);
        if let Some(l) = out.last_mut() {
            while !l.is_empty() && text_width(&format!("{l}…"), size, bold) > width {
                l.pop();
            }
            l.push('…');
        }
    }
    out
}

fn elide(s: &str, size: f32, bold: bool, width: f32) -> String {
    wrap(s, size, bold, width.max(8.0), 1).pop().unwrap_or_default()
}

fn ellipse(r: Rect) -> Vec<Pos2> {
    arc(r.center(), r.size() / 2.0, 0.0, 360.0, 48)
}
fn arc(c: Pos2, rad: Vec2, from: f32, to: f32, n: usize) -> Vec<Pos2> {
    (0..=n)
        .map(|i| {
            let a = (from + (to - from) * i as f32 / n as f32).to_radians();
            c + vec2(a.cos() * rad.x, a.sin() * rad.y)
        })
        .collect()
}

pub struct Builder<'a> {
    pub theme: Theme,
    pub packs: &'a Packs,
    pub out: Vec<Prim>,
}

/// Property shown as the second caption line, most useful first.
const HEADLINE: &[&str] = &[
    "cidr", "instance_type", "size", "instance_class", "machine_type", "engine", "sku", "private_ip", "runtime", "version", "node_type", "model", "ip",
    "image", "replicas", "address", "role", "mailboxes",
];

/// Caption lines of an icon node, and the smaller line below them.
fn caption(n: &Node) -> (Vec<String>, Option<String>) {
    let size = n.style.font.unwrap_or(12.0);
    let name = catalog::name_of(&n.kind);
    let label = if n.label.trim().is_empty() { &name } else { &n.label };
    let lines = wrap(label, size, true, 116.0, 2);
    let headline = HEADLINE.iter().find_map(|k| {
        n.prop(k).map(|v| match *k {
            "replicas" => format!("{v} replicas"),
            "mailboxes" => format!("{v} mailbox{}", if v == "1" { "" } else { "es" }),
            "version" => format!("v{}", v.trim_start_matches('v')),
            _ => v.to_string(),
        })
    });
    let sub = headline.or_else(|| (name != *label).then(|| name.clone()));
    let sub = sub.filter(|_| lines.len() == 1).map(|s| elide(&s, 10.0, false, 116.0));
    (lines, sub)
}

/// Height of the caption below an icon.
pub fn caption_height(n: &Node) -> f32 {
    if catalog::shape_of(&n.kind) != Shape::Icon {
        return if matches!(n.kind.as_str(), "uml.actor" | "bpmn.start" | "bpmn.end" | "bpmn.intermediate" | "bpmn.gateway" | "bpmn.parallel" | "bpmn.data") && !n.label.is_empty() { 20.0 } else { 0.0 };
    }
    let (l, s) = caption(n);
    let size = n.style.font.unwrap_or(12.0);
    if s.is_some() || l.len() > 1 { size + 21.0 } else { size + 8.0 }
}

/// Secondary text in a container header, unless it repeats the title.
fn box_sub(n: &Node) -> Option<&str> {
    let s = HEADLINE.iter().chain(&["region", "location", "zone"]).find_map(|k| n.prop(k))?;
    (!n.label.contains(s)).then_some(s)
}
pub fn header_width(n: &Node) -> f32 {
    let size = n.style.font.unwrap_or(13.0);
    let label = if n.label.trim().is_empty() { catalog::name_of(&n.kind) } else { n.label.clone() };
    42.0 + text_width(&label, size, true) + box_sub(n).map_or(0.0, |s| 14.0 + text_width(s, 11.0, false))
}

impl Builder<'_> {
    fn rect(&mut self, rect: Rect, radius: f32, fill: Option<Color32>, line: Option<Line>) {
        self.out.push(Prim::Rect { rect, radius, fill, line });
    }
    fn poly(&mut self, pts: Vec<Pos2>, fill: Option<Color32>, line: Option<Line>) {
        self.out.push(Prim::Poly { pts, closed: true, fill, line });
    }
    fn path(&mut self, pts: Vec<Pos2>, line: Line) {
        self.out.push(Prim::Poly { pts, closed: false, fill: None, line: Some(line) });
    }
    fn text(&mut self, pos: Pos2, align: HAlign, size: f32, color: Color32, bold: bool, text: impl Into<String>) {
        let text = text.into();
        if !text.is_empty() {
            self.out.push(Prim::Text { pos, align, size, color, bold, text });
        }
    }
    fn block(&mut self, r: Rect, size: f32, color: Color32, bold: bool, s: &str) {
        let lh = size * 1.28;
        let lines = wrap(s, size, bold, r.width().max(10.0), ((r.height() / lh).floor() as usize).max(1));
        let top = r.center().y - lh * (lines.len() as f32 - 1.0) / 2.0;
        for (i, l) in lines.into_iter().enumerate() {
            self.text(pos2(r.center().x, top + i as f32 * lh), HAlign::Center, size, color, bold, l);
        }
    }
    fn icon(&mut self, kind: &str, r: Rect) {
        let c = catalog::color_of(kind);
        if let Some(key) = self.packs.key_for(kind) {
            // AWS resource icons are dark line art without a tile; give them a light plate on dark canvases.
            if self.theme.dark && self.packs.icons.get(key).is_some_and(|i| i.svg.contains("Res_")) {
                self.rect(r, r.width() * 0.12, Some(Color32::from_rgb(232, 236, 243)), None);
            }
            self.out.push(Prim::Pack { rect: r, key: key.to_string() });
            return;
        }
        let glyph = catalog::get(kind).map_or("image", |k| k.glyph);
        self.rect(r, r.width() * 0.2, Some(c.color()), None);
        self.out.push(Prim::Glyph { rect: r.shrink(r.width() * 0.2), name: glyph.into(), color: Rgb(255, 255, 255) });
    }

    /// Small preview used by the component library.
    pub fn preview(&mut self, kind: &str, r: Rect) {
        match catalog::shape_of(kind) {
            Shape::Vector => {
                let d = catalog::default_size(kind);
                let (w, h) = (d.x, if kind == "uml.lifeline" { 150.0 } else { d.y });
                let k = (r.width() / w).min(r.height() / h);
                let mut n = Node::new("p", kind, "", r.min);
                (n.w, n.h) = (w * k, h * k);
                n.x = r.center().x - n.w / 2.0;
                n.y = r.center().y - n.h / 2.0;
                self.vector(&n, true);
            }
            Shape::Box => {
                let c = catalog::color_of(kind);
                let line = Line { color: self.theme.accent(c), width: 1.4, dashed: true };
                let fill = self.theme.mix(c.color(), 0.1);
                self.rect(r, 4.0, Some(fill), Some(line));
                let g = Rect::from_center_size(r.center(), r.size() * 0.58);
                self.box_glyph(kind, g);
            }
            Shape::Icon => self.icon(kind, r),
        }
    }

    fn box_glyph(&mut self, kind: &str, r: Rect) {
        if let Some(key) = self.packs.key_for(kind) {
            self.out.push(Prim::Pack { rect: r, key: key.to_string() });
        } else if let Some(k) = catalog::get(kind).filter(|k| !k.glyph.is_empty()) {
            let a = self.theme.accent(k.color);
            self.out.push(Prim::Glyph { rect: r, name: k.glyph.into(), color: Rgb(a.r(), a.g(), a.b()) });
        }
    }

    pub fn node(&mut self, n: &Node, hidden: usize) {
        match catalog::shape_of(&n.kind) {
            Shape::Icon => {
                let r = n.rect();
                if let Some(f) = n.style.fill {
                    self.rect(r.expand(5.0), 12.0, Some(f.color()), None);
                }
                if let Some(s) = n.style.stroke {
                    self.rect(r.expand(5.0), 12.0, None, Some(Line { color: s.color(), width: n.style.width.unwrap_or(1.5), dashed: n.style.dashed }));
                }
                self.icon(&n.kind, r);
                let size = n.style.font.unwrap_or(12.0);
                let fg = n.style.text.map_or(self.theme.fg, Rgb::color);
                let (lines, sub) = caption(n);
                let k = lines.len() as f32;
                for (i, l) in lines.into_iter().enumerate() {
                    self.text(pos2(r.center().x, r.bottom() + 11.0 + i as f32 * (size + 2.0)), HAlign::Center, size, fg, true, l);
                }
                if let Some(s) = sub {
                    self.text(pos2(r.center().x, r.bottom() + 12.0 + size * k), HAlign::Center, 10.0, self.theme.muted, false, s);
                }
            }
            Shape::Box => self.container(n, hidden),
            Shape::Vector => self.vector(n, false),
        }
    }

    fn container(&mut self, n: &Node, hidden: usize) {
        let r = n.rect();
        let c = n.style.stroke.unwrap_or(catalog::color_of(&n.kind));
        let accent = if n.style.stroke.is_some() { c.color() } else { self.theme.accent(c) };
        let tail = n.kind.rsplit('.').next().unwrap_or("");
        let dashed = n.style.dashed || matches!(tail, "az" | "region" | "security_group" | "asg" | "avset" | "zone" | "boundary" | "namespace" | "dmz");
        let fill = n.style.fill.map_or(self.theme.mix(c.color(), if self.theme.dark { 0.12 } else { 0.055 }), Rgb::color);
        let line = Line { color: accent, width: n.style.width.unwrap_or(1.3), dashed };
        let square = n.kind.starts_with("aws.");
        let fg = n.style.text.map_or(self.theme.fg, Rgb::color);
        let size = n.style.font.unwrap_or(13.0);
        let name = catalog::name_of(&n.kind);
        let label = if n.label.trim().is_empty() { name.as_str() } else { &n.label };
        let sub = box_sub(n);
        if n.collapsed {
            self.rect(r.translate(vec2(5.0, 5.0)), 8.0, Some(fill), Some(line));
            self.rect(r, 8.0, Some(self.theme.mix(c.color(), 0.14)), Some(line));
            self.box_glyph(&n.kind, Rect::from_min_size(r.min + vec2(12.0, 16.0), vec2(26.0, 26.0)));
            let t = elide(label, 13.0, true, 135.0);
            self.text(r.min + vec2(48.0, 21.0), HAlign::Left, 13.0, fg, true, t);
            self.text(r.min + vec2(48.0, 39.0), HAlign::Left, 10.5, self.theme.muted, false, format!("{hidden} items hidden"));
            return;
        }
        self.rect(r, if square { 0.0 } else { 6.0 }, Some(fill), Some(line));
        if n.kind == "shape.lane" {
            self.path(vec![pos2(r.left() + 34.0, r.top()), pos2(r.left() + 34.0, r.bottom())], line);
            // No rotated text primitive: lanes put the title along the top of the lane body.
            let t = elide(label, size, true, r.width() - 60.0);
            self.box_glyph(&n.kind, Rect::from_center_size(pos2(r.left() + 17.0, r.center().y), vec2(18.0, 18.0)));
            self.text(r.min + vec2(44.0, 16.0), HAlign::Left, size, fg, true, t);
            return;
        }
        // AWS group icons are square tiles that sit in the corner of the frame.
        let corner = n.kind.starts_with("aws.") && self.packs.key_for(&n.kind).is_some();
        self.box_glyph(&n.kind, if corner { Rect::from_min_size(r.min, vec2(26.0, 26.0)) } else { Rect::from_min_size(r.min + vec2(9.0, 7.0), vec2(18.0, 18.0)) });
        let room = r.width() - 44.0;
        let t = elide(label, size, true, room);
        let used = text_width(&t, size, true);
        self.text(r.min + vec2(33.0, 16.5), HAlign::Left, size, fg, true, t);
        if let Some(s) = sub.filter(|s| used + 12.0 + text_width(s, 11.0, false) < room) {
            self.text(r.min + vec2(33.0 + used + 9.0, 17.0), HAlign::Left, 11.0, self.theme.muted, false, s.to_string());
        }
    }

    fn vector(&mut self, n: &Node, preview: bool) {
        let r = n.rect();
        let kc = catalog::color_of(&n.kind);
        let accent = n.style.stroke.map_or(self.theme.accent(kc), Rgb::color);
        let line = Line { color: accent, width: n.style.width.unwrap_or(1.4), dashed: n.style.dashed };
        let l = Some(line);
        let tint = if n.kind.starts_with("shape.") { self.theme.surface } else { self.theme.mix(kc.color(), if self.theme.dark { 0.24 } else { 0.09 }) };
        let fill = Some(n.style.fill.map_or(tint, Rgb::color));
        let fg = n.style.text.map_or(self.theme.fg, Rgb::color);
        let size = n.style.font.unwrap_or(13.0);
        let mut inner = r.shrink(8.0);
        let (lt, rt, tp, bt, c) = (r.left(), r.right(), r.top(), r.bottom(), r.center());
        let (w, h) = (r.width(), r.height());
        let solid = Some(accent);
        match n.kind.as_str() {
            "shape.text" => inner = r,
            "shape.ellipse" | "uml.usecase" | "er.attribute" | "dfd.process" => {
                self.poly(ellipse(r), fill, l);
                inner = r.shrink2(vec2(w * 0.13, h * 0.13));
            }
            "shape.note" => {
                let f = n.style.fill.map_or(if self.theme.dark { Color32::from_rgb(92, 80, 36) } else { Color32::from_rgb(255, 243, 191) }, Rgb::color);
                let k = 16.0f32.min(w * 0.25);
                self.poly(vec![pos2(lt, tp), pos2(rt - k, tp), pos2(rt, tp + k), pos2(rt, bt), pos2(lt, bt)], Some(f), l);
                self.path(vec![pos2(rt - k, tp), pos2(rt - k, tp + k), pos2(rt, tp + k)], line);
            }
            "shape.cloud" => {
                let mut p = vec![];
                for (cx, cy, rx, ry, a, b) in [
                    (0.24, 0.62, 0.2, 0.28, 100.0, 235.0),
                    (0.36, 0.36, 0.18, 0.28, 185.0, 300.0),
                    (0.61, 0.33, 0.2, 0.3, 215.0, 345.0),
                    (0.79, 0.6, 0.19, 0.28, 285.0, 440.0),
                ] {
                    p.extend(arc(pos2(lt + w * cx, tp + h * cy), vec2(w * rx, h * ry), a, b, 12));
                }
                self.poly(p, fill, l);
                inner = r.shrink2(vec2(w * 0.18, h * 0.25));
            }
            "shape.hexagon" => {
                let k = w * 0.2;
                self.poly(vec![pos2(lt + k, tp), pos2(rt - k, tp), pos2(rt, c.y), pos2(rt - k, bt), pos2(lt + k, bt), pos2(lt, c.y)], fill, l);
                inner = r.shrink2(vec2(k * 0.7, 6.0));
            }
            "shape.triangle" => {
                self.poly(vec![pos2(c.x, tp), pos2(rt, bt), pos2(lt, bt)], fill, l);
                inner = Rect::from_min_max(pos2(lt + w * 0.22, tp + h * 0.45), pos2(rt - w * 0.22, bt - 4.0));
            }
            "shape.star" => {
                let p = (0..10)
                    .map(|i| {
                        let (a, k) = ((i as f32 * 36.0 - 90.0).to_radians(), if i % 2 == 0 { 0.5 } else { 0.22 });
                        c + vec2(a.cos() * w * k, a.sin() * h * k)
                    })
                    .collect();
                self.poly(p, fill, l);
                inner = r.shrink2(vec2(w * 0.28, h * 0.3));
            }
            "shape.arrow" => {
                let k = rt - (h * 0.6).min(w * 0.5);
                let (a, b) = (tp + h * 0.24, bt - h * 0.24);
                // Two convex parts so the fill is correct, then one outline.
                self.poly(vec![pos2(lt, a), pos2(k + 0.5, a), pos2(k + 0.5, b), pos2(lt, b)], fill, None);
                self.poly(vec![pos2(k, tp), pos2(rt, c.y), pos2(k, bt)], fill, None);
                self.poly(vec![pos2(lt, a), pos2(k, a), pos2(k, tp), pos2(rt, c.y), pos2(k, bt), pos2(k, b), pos2(lt, b)], None, l);
            }
            "shape.cube" | "uml.node" => {
                let k = 12.0f32.min(w * 0.2);
                self.poly(vec![pos2(lt + k, tp), pos2(rt, tp), pos2(rt, bt - k), pos2(rt - k, bt), pos2(lt, bt), pos2(lt, tp + k)], fill, l);
                self.path(vec![pos2(lt, tp + k), pos2(rt - k, tp + k), pos2(rt - k, bt)], line);
                self.path(vec![pos2(rt - k, tp + k), pos2(rt, tp)], line);
                inner = Rect::from_min_max(pos2(lt + 6.0, tp + k + 4.0), pos2(rt - k - 6.0, bt - 4.0));
            }
            "shape.cylinder" | "flow.database" | "c4.database" => {
                let f = if n.kind == "c4.database" { Some(n.style.fill.unwrap_or(kc).color()) } else { fill };
                let k = (h * 0.13).min(14.0);
                let mut p = arc(pos2(c.x, tp + k), vec2(w / 2.0, k), 180.0, 360.0, 20);
                p.extend(arc(pos2(c.x, bt - k), vec2(w / 2.0, k), 0.0, 180.0, 20));
                self.poly(p, f, l);
                let rim = if n.kind == "c4.database" { Line { color: Color32::WHITE, ..line } } else { line };
                self.path(arc(pos2(c.x, tp + k), vec2(w / 2.0, k), 0.0, 180.0, 20), rim);
                inner = Rect::from_min_max(pos2(lt + 6.0, tp + 2.0 * k), pos2(rt - 6.0, bt - 4.0));
                if n.kind == "c4.database" {
                    return self.c4_text(n, inner, preview);
                }
            }
            "flow.decision" | "er.relationship" | "bpmn.gateway" | "bpmn.parallel" => {
                self.poly(vec![pos2(c.x, tp), pos2(rt, c.y), pos2(c.x, bt), pos2(lt, c.y)], fill, l);
                inner = r.shrink2(vec2(w * 0.2, h * 0.22));
                let k = w * 0.17;
                let heavy = Line { width: 2.6, ..line };
                match n.kind.as_str() {
                    "bpmn.gateway" => {
                        self.path(vec![c - vec2(k, k), c + vec2(k, k)], heavy);
                        self.path(vec![c + vec2(k, -k), c + vec2(-k, k)], heavy);
                    }
                    "bpmn.parallel" => {
                        self.path(vec![c - vec2(k * 1.3, 0.0), c + vec2(k * 1.3, 0.0)], heavy);
                        self.path(vec![c - vec2(0.0, k * 1.3), c + vec2(0.0, k * 1.3)], heavy);
                    }
                    _ => {}
                }
                if n.kind.starts_with("bpmn") {
                    self.text(pos2(c.x, bt + 11.0), HAlign::Center, 11.0, fg, false, n.label.clone());
                    return;
                }
            }
            "flow.terminator" | "uml.state" => self.rect(r, if n.kind == "uml.state" { 14.0 } else { h / 2.0 }, fill, l),
            "flow.data" => {
                let k = w * 0.14;
                self.poly(vec![pos2(lt + k, tp), pos2(rt, tp), pos2(rt - k, bt), pos2(lt, bt)], fill, l);
                inner = r.shrink2(vec2(k, 4.0));
            }
            "flow.manual" => self.poly(vec![pos2(lt, tp + h * 0.25), pos2(rt, tp), pos2(rt, bt), pos2(lt, bt)], fill, l),
            "flow.document" => {
                let k = h * 0.1;
                let mut p = vec![pos2(lt, tp), pos2(rt, tp)];
                p.extend((0..=24).map(|i| {
                    let t = i as f32 / 24.0;
                    pos2(rt - w * t, bt - k + (t * std::f32::consts::TAU).sin() * k)
                }));
                self.poly(p, fill, l);
                inner = Rect::from_min_max(r.min + vec2(8.0, 4.0), pos2(rt - 8.0, bt - 2.0 * k));
            }
            "flow.predefined" => {
                self.rect(r, 2.0, fill, l);
                for x in [lt + 10.0, rt - 10.0] {
                    self.path(vec![pos2(x, tp), pos2(x, bt)], line);
                }
                inner = r.shrink2(vec2(16.0, 4.0));
            }
            "flow.delay" => {
                let k = h / 2.0;
                let mut p = vec![pos2(lt, bt), pos2(lt, tp)];
                p.extend(arc(pos2(rt - k, c.y), vec2(k, k), -90.0, 90.0, 20));
                self.poly(p, fill, l);
            }
            "flow.offpage" => self.poly(vec![pos2(lt, tp), pos2(rt, tp), pos2(rt, tp + h * 0.6), pos2(c.x, bt), pos2(lt, tp + h * 0.6)], fill, l),
            "flow.connector" => self.poly(ellipse(r), fill, l),
            "bpmn.start" | "bpmn.end" | "bpmn.intermediate" => {
                self.poly(ellipse(r), fill, Some(Line { width: if n.kind == "bpmn.end" { 3.5 } else { 1.5 }, ..line }));
                if n.kind == "bpmn.intermediate" {
                    self.poly(ellipse(r.shrink(3.5)), None, l);
                }
                self.text(pos2(c.x, bt + 11.0), HAlign::Center, 11.0, fg, false, n.label.clone());
                return;
            }
            "bpmn.data" => {
                let k = w * 0.3;
                self.poly(vec![pos2(lt, tp), pos2(rt - k, tp), pos2(rt, tp + k), pos2(rt, bt), pos2(lt, bt)], fill, l);
                self.path(vec![pos2(rt - k, tp), pos2(rt - k, tp + k), pos2(rt, tp + k)], line);
                self.text(pos2(c.x, bt + 11.0), HAlign::Center, 11.0, fg, false, n.label.clone());
                return;
            }
            "uml.initial" => return self.poly(ellipse(r), solid, None),
            "uml.final" => {
                self.poly(ellipse(r), fill, l);
                return self.poly(ellipse(r.shrink(w * 0.22)), solid, None);
            }
            "uml.actor" => {
                let head = Rect::from_center_size(pos2(c.x, tp + h * 0.13), Vec2::splat(h * 0.24));
                self.poly(ellipse(head), fill, l);
                let (neck, hip) = (tp + h * 0.25, tp + h * 0.6);
                self.path(vec![pos2(c.x, neck), pos2(c.x, hip)], line);
                self.path(vec![pos2(lt + w * 0.1, tp + h * 0.38), pos2(rt - w * 0.1, tp + h * 0.38)], line);
                self.path(vec![pos2(lt + w * 0.15, bt), pos2(c.x, hip), pos2(rt - w * 0.15, bt)], line);
                self.text(pos2(c.x, bt + 10.0), HAlign::Center, 12.0, fg, true, n.label.clone());
                return;
            }
            "uml.component" => {
                self.rect(r, 4.0, fill, l);
                for y in [tp + h * 0.28, tp + h * 0.58] {
                    let tab = Rect::from_min_size(pos2(lt - 7.0, y), vec2(14.0, (h * 0.14).min(9.0)));
                    self.rect(tab, 1.0, Some(self.theme.surface), l);
                }
                inner = r.shrink2(vec2(12.0, 6.0));
            }
            "uml.lifeline" => {
                let hd = 40.0f32.min(h * 0.4);
                self.path(vec![pos2(c.x, tp + hd), pos2(c.x, bt)], Line { dashed: true, ..line });
                let head = Rect::from_min_size(r.min, vec2(w, hd));
                self.rect(head, 5.0, fill, l);
                return self.block(head.shrink(4.0), 12.5, fg, true, &n.label);
            }
            "uml.class" | "uml.interface" | "uml.enum" | "er.entity" => return self.table(n, preview, line, fill, fg),
            "dfd.store" => {
                self.rect(r, 0.0, fill, None);
                self.path(vec![pos2(rt, tp), pos2(lt, tp)], line);
                self.path(vec![pos2(rt, bt), pos2(lt, bt)], line);
                self.path(vec![pos2(lt + 14.0, tp), pos2(lt + 14.0, bt)], line);
                inner = Rect::from_min_max(pos2(lt + 18.0, tp + 4.0), pos2(rt - 4.0, bt - 4.0));
            }
            k if k.starts_with("c4.") => {
                let base = if k == "c4.external" { Rgb(107, 114, 128) } else if k == "c4.person" { Rgb(18, 66, 122) } else if k == "c4.component" { Rgb(74, 136, 196) } else { kc };
                let f = Some(n.style.fill.unwrap_or(base).color());
                if k == "c4.person" {
                    let d = h * 0.36;
                    let head = Rect::from_center_size(pos2(c.x, tp + d / 2.0), Vec2::splat(d));
                    let bodyr = Rect::from_min_max(pos2(lt, tp + d * 0.8), r.max);
                    self.rect(bodyr, (h * 0.13).min(18.0), f, None);
                    self.poly(ellipse(head), f, Some(Line { color: self.theme.bg, width: 2.0, dashed: false }));
                    return self.c4_text(n, bodyr.shrink2(vec2(8.0, 6.0)), preview);
                }
                self.rect(r, 6.0, f, None);
                return self.c4_text(n, r.shrink(8.0), preview);
            }
            "shape.rounded" | "bpmn.task" => self.rect(r, 12.0f32.min(h / 3.0), fill, l),
            _ => self.rect(r, 2.0, fill, l),
        }
        if preview {
            if n.kind == "shape.text" {
                self.text(c, HAlign::Center, 17.0, fg, true, "Aa");
            }
            return;
        }
        if n.body.trim().is_empty() {
            self.block(inner, size, fg, n.kind == "shape.text" && size > 15.0, &n.label);
        } else {
            let top = Rect::from_min_max(inner.min, pos2(inner.right(), inner.top() + size * 1.5));
            self.block(top, size, fg, true, &n.label);
            self.block(Rect::from_min_max(pos2(inner.left(), top.bottom()), inner.max), size - 1.5, fg, false, &n.body);
        }
    }

    fn c4_text(&mut self, n: &Node, r: Rect, preview: bool) {
        if preview {
            return;
        }
        let white = n.style.text.map_or(Color32::WHITE, Rgb::color);
        let soft = Color32::from_rgb(222, 232, 243);
        let tech = n.prop("technology").map(|t| format!(": {t}")).unwrap_or_default();
        let kind = catalog::name_of(&n.kind).replace("Container: ", "");
        let title = wrap(&n.label, 13.5, true, r.width(), 2);
        let desc = wrap(&n.body, 11.0, false, r.width(), 3);
        let total = title.len() as f32 * 17.0 + 14.0 + desc.len() as f32 * 14.0;
        let mut y = r.center().y - total / 2.0 + 8.0;
        for t in title {
            self.text(pos2(r.center().x, y), HAlign::Center, 13.5, white, true, t);
            y += 17.0;
        }
        self.text(pos2(r.center().x, y - 2.0), HAlign::Center, 10.0, soft, false, format!("[{kind}{tech}]"));
        y += 14.0;
        for t in desc {
            self.text(pos2(r.center().x, y), HAlign::Center, 11.0, white, false, t);
            y += 14.0;
        }
    }

    fn table(&mut self, n: &Node, preview: bool, line: Line, fill: Option<Color32>, fg: Color32) {
        let r = n.rect();
        let stereo = match n.kind.as_str() {
            "uml.interface" => "«interface»",
            "uml.enum" => "«enumeration»",
            _ => "",
        };
        let hd = if preview { r.height() * 0.28 } else if stereo.is_empty() { 28.0 } else { 40.0 };
        self.rect(r, 3.0, Some(self.theme.surface), Some(line));
        let head = Rect::from_min_size(r.min, vec2(r.width(), hd));
        self.rect(head, 3.0, fill, Some(line));
        if preview {
            for i in 1..4 {
                let y = r.top() + hd + i as f32 * (r.height() - hd) / 4.0;
                self.path(vec![pos2(r.left() + 4.0, y), pos2(r.right() - 6.0, y)], Line { width: 1.0, ..line });
            }
            return;
        }
        if !stereo.is_empty() {
            self.text(pos2(r.center().x, r.top() + 11.0), HAlign::Center, 10.0, self.theme.muted, false, stereo);
        }
        let t = elide(&n.label, 13.0, true, r.width() - 10.0);
        self.text(pos2(r.center().x, head.bottom() - 14.0), HAlign::Center, 13.0, fg, true, t);
        let mut y = head.bottom() + 11.0;
        for l in n.body.lines() {
            if y > r.bottom() - 4.0 {
                break;
            }
            if l.trim().starts_with("---") {
                self.path(vec![pos2(r.left(), y - 5.0), pos2(r.right(), y - 5.0)], line);
                y += 5.0;
                continue;
            }
            let key = ["PK", "FK", "UK"].iter().find(|k| n.kind == "er.entity" && l.trim_start().starts_with(&format!("{k} ")));
            let mut x = r.left() + 8.0;
            let mut rest = l.trim();
            if n.kind == "er.entity" {
                if let Some(k) = key {
                    self.text(pos2(x, y), HAlign::Left, 9.5, line.color, true, *k);
                    rest = rest[2..].trim();
                }
                x += 22.0;
            }
            let s = elide(rest, 11.5, false, r.right() - x - 6.0);
            self.text(pos2(x, y), HAlign::Left, 11.5, fg, key == Some(&"PK"), s);
            y += 16.0;
        }
    }

    pub fn edge_line(&mut self, page: &Page, r: &Routed) {
        let e = &page.edges[r.edge];
        let color = e.style.stroke.map_or(self.theme.line, Rgb::color);
        let width = e.style.width.unwrap_or(1.6);
        let mut pts = r.pts.clone();
        if pts.len() < 2 {
            return;
        }
        let head = 8.0 + width;
        let tip = |a: Pos2, b: Pos2| {
            let d = (b - a).normalized();
            (b, d, vec2(-d.y, d.x))
        };
        let n = pts.len();
        let (end, d, nrm) = tip(pts[n - 2], pts[n - 1]);
        let (st, sd, sn) = tip(pts[1], pts[0]);
        let solid = Line { color, width, dashed: false };
        let mut heads: Vec<Prim> = vec![];
        let tri = |p: Pos2, d: Vec2, n: Vec2| vec![p, p - d * head + n * head * 0.42, p - d * head - n * head * 0.42];
        let filled = |pts: Vec<Pos2>, f: Color32| Prim::Poly { pts, closed: true, fill: Some(f), line: Some(Line { width: 1.0, ..solid }) };
        match e.arrow {
            Arrow::None => {}
            Arrow::End | Arrow::Both | Arrow::Diamond => {
                heads.push(filled(tri(end, d, nrm), color));
                pts[n - 1] = end - d * head * 0.8;
                if e.arrow == Arrow::Both {
                    heads.push(filled(tri(st, sd, sn), color));
                    pts[0] = st - sd * head * 0.8;
                }
                if e.arrow == Arrow::Diamond {
                    heads.push(filled(vec![st, st - sd * 8.0 + sn * 5.0, st - sd * 16.0, st - sd * 8.0 - sn * 5.0], color));
                    pts[0] = st - sd * 15.0;
                }
            }
            Arrow::Hollow => {
                let k = 13.0;
                heads.push(filled(vec![end, end - d * k + nrm * 7.0, end - d * k - nrm * 7.0], self.theme.bg));
                pts[n - 1] = end - d * k;
            }
            Arrow::Many => {
                for s in [-6.0, 6.0] {
                    heads.push(Prim::Poly { pts: vec![end - d * 11.0, end + nrm * s], closed: false, fill: None, line: Some(solid) });
                }
                let b = st - sd * 7.0;
                heads.push(Prim::Poly { pts: vec![b + sn * 6.0, b - sn * 6.0], closed: false, fill: None, line: Some(solid) });
            }
        }
        self.path(round_corners(&pts, 7.0), Line { dashed: e.style.dashed, ..solid });
        self.out.append(&mut heads);
    }

    pub fn edge_label(&mut self, page: &Page, r: &Routed) {
        let e = &page.edges[r.edge];
        if e.label.trim().is_empty() {
            return;
        }
        let size = e.style.font.unwrap_or(11.0);
        let lines = wrap(&e.label, size, false, 170.0, 3);
        let lh = size * 1.25;
        let w = lines.iter().map(|l| text_width(l, size, false)).fold(0.0, f32::max);
        let plate = Rect::from_center_size(r.label_at, vec2(w + 8.0, lh * lines.len() as f32 + 2.0));
        self.rect(plate, 3.0, Some(self.theme.bg.gamma_multiply(0.92)), None);
        let fg = e.style.text.map_or(self.theme.fg, Rgb::color);
        let top = r.label_at.y - lh * (lines.len() as f32 - 1.0) / 2.0;
        for (i, l) in lines.into_iter().enumerate() {
            self.text(pos2(r.label_at.x, top + i as f32 * lh), HAlign::Center, size, fg, false, l);
        }
    }
}

fn round_corners(p: &[Pos2], rad: f32) -> Vec<Pos2> {
    if p.len() < 3 || p.len() > 12 {
        return p.to_vec();
    }
    let mut o = vec![p[0]];
    for w in p.windows(3) {
        let (a, b, c) = (w[0], w[1], w[2]);
        let k = rad.min(a.distance(b) / 2.0).min(b.distance(c) / 2.0);
        let (s, t) = (b + (a - b).normalized() * k, b + (c - b).normalized() * k);
        for i in 0..=5 {
            let u = i as f32 / 5.0;
            let v = 1.0 - u;
            o.push((s.to_vec2() * (v * v) + b.to_vec2() * (2.0 * u * v) + t.to_vec2() * (u * u)).to_pos2());
        }
    }
    o.push(p[p.len() - 1]);
    o
}

/// Everything on a page, back to front: containers, connectors, nodes, connector labels.
pub fn build(page: &Page, routes: &[Routed], theme: Theme, packs: &Packs) -> Vec<Prim> {
    let shown = page.stand_ins();
    let mut b = Builder { theme, packs, out: vec![] };
    let vis: Vec<&Node> = page.nodes.iter().filter(|n| shown[&n.id] == n.id).collect();
    for n in vis.iter().filter(|n| n.is_box()) {
        let hidden = if n.collapsed { page.descendants(&n.id).len() } else { 0 };
        b.node(n, hidden);
    }
    // Lifelines sit under their messages.
    for n in vis.iter().filter(|n| n.kind == "uml.lifeline") {
        b.node(n, 0);
    }
    for r in routes {
        b.edge_line(page, r);
    }
    for n in vis.iter().filter(|n| !n.is_box() && n.kind != "uml.lifeline") {
        b.node(n, 0);
    }
    for r in routes {
        b.edge_label(page, r);
    }
    b.out
}
