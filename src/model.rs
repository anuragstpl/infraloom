//! The document model: pages of nodes and edges. Coordinates are absolute page units.
use crate::catalog::{self, Shape};
use eframe::egui::{pos2, vec2, Color32, Pos2, Rect, Vec2};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{BTreeMap, HashMap, HashSet};

pub const FORMAT_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn parse(s: &str) -> Option<Self> {
        let h = s.trim().trim_start_matches('#');
        if h.len() != 6 || !h.is_ascii() {
            return None;
        }
        let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
        Some(Rgb(p(0)?, p(2)?, p(4)?))
    }
    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
    pub fn color(self) -> Color32 {
        Color32::from_rgb(self.0, self.1, self.2)
    }
}
impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.hex())
    }
}
impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Rgb::parse(&s).ok_or_else(|| serde::de::Error::custom("expected a #rrggbb colour"))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<Rgb>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke: Option<Rgb>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<Rgb>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(skip_serializing_if = "is_false")]
    pub dashed: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: String,
    pub kind: String,
    pub label: String,
    /// Extra lines: class members, table columns, notes.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub collapsed: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub props: BTreeMap<String, String>,
    #[serde(default)]
    pub style: Style,
}

impl Node {
    pub fn new(id: impl Into<String>, kind: &str, label: impl Into<String>, at: Pos2) -> Self {
        let s = catalog::default_size(kind);
        Node {
            id: id.into(),
            kind: kind.into(),
            label: label.into(),
            body: String::new(),
            x: at.x,
            y: at.y,
            w: s.x,
            h: s.y,
            parent: None,
            collapsed: false,
            locked: false,
            props: BTreeMap::new(),
            style: Style::default(),
        }
    }
    pub fn is_box(&self) -> bool {
        catalog::shape_of(&self.kind) == Shape::Box
    }
    /// The rectangle actually drawn (a collapsed container shrinks to a chip).
    pub fn rect(&self) -> Rect {
        let size = if self.collapsed { vec2(190.0, 58.0) } else { vec2(self.w, self.h) };
        Rect::from_min_size(pos2(self.x, self.y), size)
    }
    /// Rectangle including the caption that icons carry underneath.
    pub fn outer(&self) -> Rect {
        let r = self.rect();
        if catalog::shape_of(&self.kind) == Shape::Icon {
            Rect::from_min_max(pos2(r.center().x - 58.0, r.top()), pos2(r.center().x + 58.0, r.bottom() + 36.0))
        } else {
            r
        }
    }
    pub fn prop(&self, k: &str) -> Option<&str> {
        self.props.get(k).map(|s| s.trim()).filter(|s| !s.is_empty())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Routing {
    #[default]
    Orthogonal,
    Straight,
    Curved,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Arrow {
    None,
    #[default]
    End,
    Both,
    /// Hollow triangle (UML inheritance).
    Hollow,
    /// Filled diamond at the source (UML composition).
    Diamond,
    /// Crow's foot at the target, bar at the source (ER one-to-many).
    Many,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edge {
    pub id: String,
    pub from: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default)]
    pub routing: Routing,
    #[serde(default)]
    pub arrow: Arrow,
    #[serde(default)]
    pub style: Style,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waypoints: Vec<[f32; 2]>,
}

impl Edge {
    pub fn new(id: impl Into<String>, from: &str, to: &str, label: &str) -> Self {
        Edge {
            id: id.into(),
            from: from.into(),
            to: to.into(),
            label: label.into(),
            routing: Routing::default(),
            arrow: Arrow::default(),
            style: Style::default(),
            waypoints: vec![],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub name: String,
    #[serde(default)]
    pub nodes: Vec<Node>,
    #[serde(default)]
    pub edges: Vec<Edge>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub format: u32,
    pub pages: Vec<Page>,
}

impl Default for Document {
    fn default() -> Self {
        Document { format: FORMAT_VERSION, pages: vec![Page::new("Page 1")] }
    }
}

impl Document {
    pub fn from_json(s: &str) -> Result<Self, String> {
        let mut d: Document = serde_json::from_str(s).map_err(|e| format!("Not an InfraLoom diagram: {e}"))?;
        if d.format > FORMAT_VERSION {
            return Err(format!("This file was saved by a newer version (format {}).", d.format));
        }
        if d.pages.is_empty() {
            d.pages.push(Page::new("Page 1"));
        }
        for p in &mut d.pages {
            p.repair();
        }
        Ok(d)
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("document is always serialisable")
    }
}

impl Page {
    pub fn new(name: &str) -> Self {
        Page { name: name.into(), nodes: vec![], edges: vec![] }
    }
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }
    pub fn node_mut(&mut self, id: &str) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }
    pub fn edge_mut(&mut self, id: &str) -> Option<&mut Edge> {
        self.edges.iter_mut().find(|e| e.id == id)
    }
    pub fn index(&self) -> HashMap<&str, usize> {
        self.nodes.iter().enumerate().map(|(i, n)| (n.id.as_str(), i)).collect()
    }

    /// A readable, unused id such as `ec2_3`.
    pub fn fresh_id(&self, kind: &str) -> String {
        let stem = kind.rsplit('.').next().unwrap_or("node");
        let used: HashSet<&str> = self.nodes.iter().map(|n| n.id.as_str()).collect();
        (1..).map(|i| format!("{stem}_{i}")).find(|c| !used.contains(c.as_str())).unwrap()
    }
    pub fn fresh_edge_id(&self) -> String {
        let used: HashSet<&str> = self.edges.iter().map(|e| e.id.as_str()).collect();
        (self.edges.len() + 1..).map(|i| format!("e{i}")).find(|c| !used.contains(c.as_str())).unwrap()
    }
    pub fn connect(&mut self, from: &str, to: &str, label: &str) -> String {
        let id = self.fresh_edge_id();
        self.edges.push(Edge::new(id.clone(), from, to, label));
        id
    }

    /// Drop dangling references, duplicate ids and parent cycles so the rest of the app can trust the page.
    pub fn repair(&mut self) {
        let mut seen = HashSet::new();
        self.nodes.retain(|n| !n.id.is_empty() && seen.insert(n.id.clone()));
        for n in &mut self.nodes {
            for v in [&mut n.x, &mut n.y] {
                if !v.is_finite() {
                    *v = 0.0;
                }
            }
            for v in [&mut n.w, &mut n.h] {
                if !v.is_finite() || *v < 8.0 {
                    *v = 40.0;
                }
            }
        }
        let boxes: HashSet<String> = self.nodes.iter().filter(|n| n.is_box()).map(|n| n.id.clone()).collect();
        for n in &mut self.nodes {
            if n.parent.as_ref().is_some_and(|p| !boxes.contains(p)) {
                n.parent = None;
            }
        }
        let parents: HashMap<String, String> =
            self.nodes.iter().filter_map(|n| Some((n.id.clone(), n.parent.clone()?))).collect();
        for n in &mut self.nodes {
            let (mut cur, mut steps) = (n.parent.clone(), 0);
            while let Some(p) = cur {
                steps += 1;
                if p == n.id || steps > parents.len() {
                    n.parent = None;
                    break;
                }
                cur = parents.get(&p).cloned();
            }
        }
        self.edges.retain(|e| seen.contains(&e.from) && seen.contains(&e.to));
        let mut eids = HashSet::new();
        let mut n = self.edges.len();
        for e in &mut self.edges {
            e.waypoints.retain(|p| p[0].is_finite() && p[1].is_finite());
            while e.id.is_empty() || !eids.insert(e.id.clone()) {
                n += 1;
                e.id = format!("e{n}");
            }
        }
        self.sort_depth();
    }

    pub fn depths(&self) -> HashMap<String, usize> {
        let idx = self.index();
        self.nodes
            .iter()
            .map(|n| {
                let (mut d, mut cur) = (0, n.parent.as_deref());
                while let Some(p) = cur {
                    d += 1;
                    if d > self.nodes.len() {
                        break;
                    }
                    cur = idx.get(p).and_then(|&i| self.nodes[i].parent.as_deref());
                }
                (n.id.clone(), d)
            })
            .collect()
    }

    /// Paint order: containers before their contents, outer before inner. Stable otherwise.
    pub fn sort_depth(&mut self) {
        let d = self.depths();
        self.nodes.sort_by_key(|n| (!n.is_box(), d[&n.id]));
    }

    pub fn descendants(&self, id: &str) -> HashSet<String> {
        let mut kids: HashMap<&str, Vec<&str>> = HashMap::new();
        for n in &self.nodes {
            if let Some(p) = &n.parent {
                kids.entry(p).or_default().push(&n.id);
            }
        }
        let (mut out, mut stack) = (HashSet::new(), vec![id]);
        while let Some(c) = stack.pop() {
            for k in kids.get(c).into_iter().flatten() {
                if out.insert(k.to_string()) {
                    stack.push(k);
                }
            }
        }
        out
    }

    /// For each node, the node that stands in for it on screen: itself, or its outermost collapsed ancestor.
    pub fn stand_ins(&self) -> HashMap<String, String> {
        let idx = self.index();
        self.nodes
            .iter()
            .map(|n| {
                let (mut shown, mut cur, mut steps) = (n.id.as_str(), n.parent.as_deref(), 0);
                while let Some(p) = cur.and_then(|p| idx.get(p)).map(|&i| &self.nodes[i]) {
                    if p.collapsed {
                        shown = &p.id;
                    }
                    cur = p.parent.as_deref();
                    steps += 1;
                    if steps > self.nodes.len() {
                        break;
                    }
                }
                (n.id.clone(), shown.to_string())
            })
            .collect()
    }

    pub fn delete(&mut self, ids: &HashSet<String>) {
        let mut all = ids.clone();
        for i in ids {
            all.extend(self.descendants(i));
        }
        self.nodes.retain(|n| !all.contains(&n.id));
        self.edges.retain(|e| !all.contains(&e.id) && !all.contains(&e.from) && !all.contains(&e.to));
    }

    pub fn translate(&mut self, ids: &HashSet<String>, d: Vec2) {
        let mut all = ids.clone();
        for i in ids {
            all.extend(self.descendants(i));
        }
        for n in self.nodes.iter_mut().filter(|n| all.contains(&n.id)) {
            n.x += d.x;
            n.y += d.y;
        }
        for e in &mut self.edges {
            if all.contains(&e.from) && all.contains(&e.to) {
                for w in &mut e.waypoints {
                    w[0] += d.x;
                    w[1] += d.y;
                }
            }
        }
    }

    /// Deepest expanded container under `p`, ignoring `skip`.
    pub fn container_at(&self, p: Pos2, skip: &HashSet<String>) -> Option<String> {
        let shown = self.stand_ins();
        self.nodes
            .iter()
            .filter(|n| n.is_box() && !n.collapsed && !skip.contains(&n.id) && shown[&n.id] == n.id)
            .filter(|n| n.rect().contains(p))
            .next_back()
            .map(|n| n.id.clone())
    }

    /// Re-attach the given nodes to whatever container they now sit in.
    pub fn reparent(&mut self, ids: &HashSet<String>) {
        for id in ids {
            let Some(n) = self.node(id) else { continue };
            // Children moved together with their selected parent keep that parent.
            if n.parent.as_ref().is_some_and(|p| ids.contains(p)) {
                continue;
            }
            let c = if n.is_box() { n.rect().min + vec2(12.0, 12.0) } else { n.rect().center() };
            let mut skip = self.descendants(id);
            skip.insert(id.clone());
            let p = self.container_at(c, &skip);
            self.node_mut(id).unwrap().parent = p;
        }
        self.sort_depth();
    }

    pub fn bounds(&self) -> Option<Rect> {
        let shown = self.stand_ins();
        let mut r: Option<Rect> = None;
        for n in self.nodes.iter().filter(|n| shown[&n.id] == n.id) {
            r = Some(r.map_or(n.outer(), |a| a.union(n.outer())));
        }
        for w in self.edges.iter().flat_map(|e| &e.waypoints) {
            let p = pos2(w[0], w[1]);
            r = r.map(|a| a.union(Rect::from_min_max(p, p)));
        }
        r
    }

    /// Nearest ancestor of one of the given kinds.
    pub fn ancestor<'a>(&'a self, n: &'a Node, kinds: &[&str]) -> Option<&'a Node> {
        let mut cur = n.parent.as_deref();
        for _ in 0..self.nodes.len() {
            let p = self.node(cur?)?;
            if kinds.contains(&p.kind.as_str()) {
                return Some(p);
            }
            cur = p.parent.as_deref();
        }
        None
    }

    /// Copy the given nodes (with contents and the edges between them) as a standalone page.
    pub fn extract(&self, ids: &HashSet<String>) -> Page {
        let mut all = ids.clone();
        for i in ids {
            all.extend(self.descendants(i));
        }
        let mut p = Page::new("clip");
        p.nodes = self.nodes.iter().filter(|n| all.contains(&n.id)).cloned().collect();
        p.edges = self.edges.iter().filter(|e| all.contains(&e.from) && all.contains(&e.to)).cloned().collect();
        p.repair();
        p
    }

    /// Paste another page into this one with fresh ids. Returns the new top-level node ids.
    pub fn insert(&mut self, clip: &Page, offset: Vec2) -> HashSet<String> {
        let mut map: HashMap<String, String> = HashMap::new();
        let mut top = HashSet::new();
        for n in &clip.nodes {
            let id = if self.node(&n.id).is_some() { self.fresh_id(&n.kind) } else { n.id.clone() };
            map.insert(n.id.clone(), id.clone());
            let mut c = n.clone();
            c.id = id.clone();
            c.x += offset.x;
            c.y += offset.y;
            if c.parent.is_none() {
                top.insert(id);
            }
            self.nodes.push(c);
        }
        for i in 0..clip.nodes.len() {
            let k = self.nodes.len() - clip.nodes.len() + i;
            let p = self.nodes[k].parent.take();
            self.nodes[k].parent = p.and_then(|p| map.get(&p).cloned());
        }
        for e in &clip.edges {
            let mut c = e.clone();
            c.id = self.fresh_edge_id();
            c.from = map[&e.from].clone();
            c.to = map[&e.to].clone();
            for w in &mut c.waypoints {
                w[0] += offset.x;
                w[1] += offset.y;
            }
            self.edges.push(c);
        }
        self.sort_depth();
        top
    }
}

/// Snapshot-based undo. `commit` is called when an interaction ends.
pub struct History {
    past: Vec<Document>,
    future: Vec<Document>,
    current: Document,
}

impl History {
    pub fn new(d: &Document) -> Self {
        History { past: vec![], future: vec![], current: d.clone() }
    }
    pub fn commit(&mut self, d: &Document) -> bool {
        if *d == self.current {
            return false;
        }
        self.past.push(std::mem::replace(&mut self.current, d.clone()));
        if self.past.len() > 200 {
            self.past.remove(0);
        }
        self.future.clear();
        true
    }
    pub fn undo(&mut self, d: &mut Document) -> bool {
        self.commit(d);
        let Some(p) = self.past.pop() else { return false };
        self.future.push(std::mem::replace(&mut self.current, p));
        *d = self.current.clone();
        true
    }
    pub fn redo(&mut self, d: &mut Document) -> bool {
        let Some(f) = self.future.pop() else { return false };
        self.past.push(std::mem::replace(&mut self.current, f));
        *d = self.current.clone();
        true
    }
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
}
