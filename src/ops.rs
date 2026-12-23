//! Structured edits proposed by a language model, reviewed by the user before they are applied.
use crate::catalog;
use crate::checks::Level;
use crate::cloud::{self, Inventory};
use crate::dsl::clean_id;
use crate::layout::{self, Direction};
use crate::model::{Arrow, Node, Page, Rgb};
use eframe::egui::Pos2;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    AddNode { id: String, kind: String, label: String, parent: Option<String>, props: BTreeMap<String, String>, body: String },
    UpdateNode { id: String, label: Option<String>, kind: Option<String>, parent: Option<String>, props: BTreeMap<String, String>, body: Option<String>, color: Option<Rgb> },
    DeleteNode { id: String },
    AddEdge { from: String, to: String, label: String, dashed: bool, both: bool },
    UpdateEdge { id: String, label: Option<String>, dashed: Option<bool> },
    DeleteEdge { id: String },
    Layout { dir: Direction },
    /// Draw resources from the last scan. `None` means everything.
    AddLive { items: Option<Vec<usize>> },
    /// A drawn component stands for this scanned resource.
    Match { id: String, item: usize },
    /// A remark shown on the diagram; it does not change the page.
    Finding { id: Option<String>, level: Level, title: String, detail: String },
}

/// `L12` -> 12
fn live_ref(s: &str) -> Option<usize> {
    s.trim().strip_prefix('L')?.parse().ok()
}

fn text(v: &Value, k: &str) -> Option<String> {
    match &v[k] {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn props(v: &Value) -> BTreeMap<String, String> {
    v["props"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| {
            let s = match v {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                Value::Array(a) => a.iter().map(|x| x.as_str().map(String::from).unwrap_or(x.to_string())).collect::<Vec<_>>().join(", "),
                o => o.to_string(),
            };
            let k = k.split_whitespace().collect::<Vec<_>>().join("_");
            (!k.is_empty()).then_some((k, s))
        })
        .collect()
}

/// Parse a JSON array of operations. Bad entries are reported, not fatal.
pub fn parse(v: &Value) -> (Vec<Op>, Vec<String>) {
    let (mut ops, mut bad) = (vec![], vec![]);
    let empty = vec![];
    for o in v.as_array().or(v["ops"].as_array()).or(v["operations"].as_array()).unwrap_or(&empty) {
        let name = o["op"].as_str().or(o["type"].as_str()).unwrap_or("");
        let id = || text(o, "id").ok_or("missing id");
        let r: Result<Op, &str> = (|| {
            Ok(match name {
                "add_node" => {
                    let k = text(o, "kind").ok_or("missing kind")?;
                    let kind = if k.starts_with("pack:") { k.clone() } else { catalog::resolve(&k).map_or("shape.rounded", |k| k.id).to_string() };
                    Op::AddNode {
                        id: clean_id(&id()?),
                        label: text(o, "label").unwrap_or_else(|| catalog::name_of(&kind)),
                        kind,
                        parent: text(o, "parent").filter(|p| !p.is_empty()),
                        props: props(o),
                        body: text(o, "body").unwrap_or_default(),
                    }
                }
                "update_node" => Op::UpdateNode {
                    id: id()?,
                    label: text(o, "label"),
                    kind: text(o, "kind").and_then(|k| catalog::resolve(&k)).map(|k| k.id.into()),
                    parent: text(o, "parent"),
                    props: props(o),
                    body: text(o, "body"),
                    color: text(o, "color").and_then(|c| Rgb::parse(&c)),
                },
                "delete_node" => Op::DeleteNode { id: id()? },
                "add_edge" => Op::AddEdge {
                    from: text(o, "from").ok_or("missing from")?,
                    to: text(o, "to").ok_or("missing to")?,
                    label: text(o, "label").unwrap_or_default(),
                    dashed: o["dashed"].as_bool().unwrap_or(false),
                    both: o["bidirectional"].as_bool().unwrap_or(false),
                },
                "update_edge" => Op::UpdateEdge { id: id()?, label: text(o, "label"), dashed: o["dashed"].as_bool() },
                "delete_edge" => Op::DeleteEdge { id: id()? },
                "layout" => Op::Layout { dir: if o["direction"] == "down" { Direction::Down } else { Direction::Right } },
                "add_live" => Op::AddLive {
                    items: match &o["items"] {
                        Value::Array(a) => Some(a.iter().filter_map(|x| x.as_str().and_then(live_ref).or(x.as_u64().map(|n| n as usize))).collect()),
                        _ => None,
                    },
                },
                "match" => Op::Match { id: id()?, item: text(o, "live").and_then(|l| live_ref(&l)).ok_or("missing live")? },
                "finding" => Op::Finding {
                    id: text(o, "id").filter(|i| !i.is_empty()),
                    level: match o["level"].as_str().unwrap_or("") {
                        "error" => Level::Error,
                        "warning" => Level::Warning,
                        _ => Level::Tip,
                    },
                    title: text(o, "title").ok_or("missing title")?,
                    detail: text(o, "detail").unwrap_or_default(),
                },
                _ => return Err("unknown operation"),
            })
        })();
        match r {
            Ok(x) => ops.push(x),
            Err(e) => bad.push(format!("Skipped `{name}`: {e}")),
        }
    }
    (ops, bad)
}

/// One line per change, for the review list.
pub fn describe(op: &Op, page: &Page, live: Option<&Inventory>) -> String {
    let real = |i: usize| live.and_then(|l| l.items.get(i)).map_or(format!("L{i}"), |r| r.name.clone());
    let name = |id: &str| match page.node(id) {
        Some(n) => n.label.replace('\n', " "),
        None => live_ref(id).map_or(id.to_string(), real),
    };
    match op {
        Op::AddNode { label, kind, parent, .. } => {
            let at = parent.as_ref().map(|p| format!(" in {}", name(p))).unwrap_or_default();
            format!("Add {} “{label}”{at}", catalog::name_of(kind))
        }
        Op::UpdateNode { id, label, kind, parent, props, body, color } => {
            let mut v = vec![];
            if let Some(l) = label {
                v.push(format!("name → “{l}”"));
            }
            if let Some(k) = kind {
                v.push(format!("type → {}", catalog::name_of(k)));
            }
            if let Some(p) = parent {
                v.push(if p.is_empty() { "move out of its container".into() } else { format!("move into {}", name(p)) });
            }
            v.extend(props.iter().map(|(k, x)| if x.is_empty() { format!("clear {k}") } else { format!("{k} = {x}") }));
            if body.is_some() {
                v.push("details".into());
            }
            if color.is_some() {
                v.push("colour".into());
            }
            format!("Change {}: {}", name(id), v.join(", "))
        }
        Op::DeleteNode { id } => {
            let n = page.descendants(id).len();
            format!("Delete {}{}", name(id), if n > 0 { format!(" and the {n} items inside it") } else { String::new() })
        }
        Op::AddEdge { from, to, label, .. } => format!("Connect {} → {}{}", name(from), name(to), if label.is_empty() { String::new() } else { format!(" ({label})") }),
        Op::UpdateEdge { id, .. } | Op::DeleteEdge { id } => {
            let e = page.edges.iter().find(|e| e.id == *id).map_or(id.clone(), |e| format!("{} → {}", name(&e.from), name(&e.to)));
            format!("{} connector {e}", if matches!(op, Op::DeleteEdge { .. }) { "Delete" } else { "Change" })
        }
        Op::Layout { .. } => "Re-arrange the diagram".into(),
        Op::AddLive { items: None } => format!("Draw all {} running resources", live.map_or(0, |l| l.items.len())),
        Op::AddLive { items: Some(v) } => {
            let names: Vec<String> = v.iter().take(12).map(|i| real(*i)).collect();
            format!("Draw {} running resources: {}{}", v.len(), names.join(", "), if v.len() > 12 { "…" } else { "" })
        }
        Op::Match { id, item } => format!("Link {} to the running resource {}", name(id), real(*item)),
        Op::Finding { title, .. } => format!("Note: {title}"),
    }
}

/// Apply operations in order. Returns the ids touched and any that could not be applied.
pub fn apply(page: &mut Page, ops: &[Op]) -> (HashSet<String>, Vec<String>) {
    apply_live(page, ops, None)
}

/// Like `apply`, with the last scan at hand for operations that refer to running resources.
pub fn apply_live(page: &mut Page, ops: &[Op], live: Option<&Inventory>) -> (HashSet<String>, Vec<String>) {
    let mut rep = live.map(|inv| cloud::compare(page, inv, cloud::cloud_of(inv)));
    let mut adopted = 0;
    let mut touched = HashSet::new();
    let mut bad = vec![];
    let mut fresh: Vec<String> = vec![];
    let mut relayout = None;
    let had = page.nodes.len();
    for op in ops {
        // `L12` may be used wherever a component id is expected, once that resource is drawn.
        let op = &translate(op.clone(), page, rep.as_ref());
        match op {
            Op::Finding { .. } => {}
            Op::AddLive { items } => {
                let (Some(inv), Some(r)) = (live, rep.as_mut()) else {
                    bad.push("There is no scan to draw from. Connect an account in the Cloud tab first.".into());
                    continue;
                };
                let all: Vec<usize> = items.clone().unwrap_or_else(|| (0..inv.items.len()).collect());
                let (good, wrong): (Vec<usize>, Vec<usize>) = all.into_iter().partition(|i| *i < inv.items.len());
                if !wrong.is_empty() {
                    bad.push(format!("{} references did not match any scanned resource", wrong.len()));
                }
                if page.nodes.is_empty() {
                    let p = cloud::to_page(&cloud::select(inv, &good), &page.name, false);
                    (page.nodes, page.edges) = (p.nodes, p.edges);
                    *r = cloud::compare(page, inv, cloud::cloud_of(inv));
                    touched.extend(page.nodes.iter().map(|n| n.id.clone()));
                } else {
                    for i in good {
                        let before = page.nodes.len();
                        touched.insert(cloud::adopt(page, inv, r, i));
                        adopted += page.nodes.len() - before;
                    }
                }
            }
            Op::Match { id, item } => {
                let key = live.and_then(|l| l.items.get(*item)).map(|r| r.key.clone());
                match (key, page.node_mut(id)) {
                    (Some(k), Some(n)) => {
                        n.props.insert(cloud::CLOUD_ID.into(), k);
                        touched.insert(id.clone());
                        if let Some(r) = rep.as_mut() {
                            r.matched.insert(id.clone(), *item);
                        }
                    }
                    _ => bad.push(format!("Could not link {id} to L{item}: one of them does not exist")),
                }
            }
            Op::AddNode { id, kind, label, parent, props, body } => {
                if page.node(id).is_some() {
                    bad.push(format!("“{label}” was not added: id {id} already exists"));
                    continue;
                }
                let mut n = Node::new(id, kind, label.clone(), Pos2::ZERO);
                n.parent = parent.clone().filter(|p| page.node(p).is_some_and(|p| p.is_box()));
                if parent.is_some() && n.parent.is_none() {
                    bad.push(format!("“{label}” was added outside its container: {} not found", parent.as_ref().unwrap()));
                }
                n.props = props.clone();
                n.body = body.clone();
                if let Some(h) = layout::table_height(kind, body) {
                    n.h = h.max(50.0);
                }
                if n.is_box() {
                    (n.w, n.h) = (180.0, 150.0); // grows with its contents
                }
                page.nodes.push(n);
                fresh.push(id.clone());
                touched.insert(id.clone());
            }
            Op::UpdateNode { id, label, kind, parent, props, body, color } => {
                let target = parent.as_ref().filter(|p| !p.is_empty());
                let ok = target.is_none_or(|p| p != id && page.node(p).is_some_and(|n| n.is_box()) && !page.descendants(id).contains(p));
                let Some(n) = page.node_mut(id) else {
                    bad.push(format!("Nothing to change: {id} is not on this page"));
                    continue;
                };
                if let Some(l) = label {
                    n.label = l.clone();
                }
                if let Some(k) = kind {
                    if catalog::shape_of(k) == catalog::shape_of(&n.kind) {
                        n.kind = k.clone();
                    } else {
                        bad.push(format!("{id} kept its type: containers and components cannot be swapped"));
                    }
                }
                for (k, v) in props {
                    if v.is_empty() {
                        n.props.remove(k);
                    } else {
                        n.props.insert(k.clone(), v.clone());
                    }
                }
                if let Some(b) = body {
                    n.body = b.clone();
                }
                if color.is_some() {
                    n.style.fill = *color;
                }
                if parent.is_some() {
                    if ok {
                        let p = target.cloned();
                        if n.parent != p {
                            n.parent = p;
                            fresh.push(id.clone());
                        }
                    } else {
                        bad.push(format!("{id} was not moved: invalid container"));
                    }
                }
                touched.insert(id.clone());
            }
            Op::DeleteNode { id } => {
                if page.node(id).is_some() {
                    page.delete(&HashSet::from([id.clone()]));
                } else {
                    bad.push(format!("Nothing to delete: {id} is not on this page"));
                }
            }
            Op::AddEdge { from, to, label, dashed, both } => {
                if page.node(from).is_none() || page.node(to).is_none() {
                    bad.push(format!("Connector {from} → {to} skipped: an end is missing"));
                    continue;
                }
                let id = page.connect(from, to, label);
                let e = page.edge_mut(&id).unwrap();
                e.style.dashed = *dashed;
                e.arrow = if *both { Arrow::Both } else { Arrow::End };
                touched.insert(id);
            }
            Op::UpdateEdge { id, label, dashed } => match page.edge_mut(id) {
                Some(e) => {
                    if let Some(l) = label {
                        e.label = l.clone();
                    }
                    if let Some(d) = dashed {
                        e.style.dashed = *d;
                    }
                    touched.insert(id.clone());
                }
                None => bad.push(format!("Connector {id} is not on this page")),
            },
            Op::DeleteEdge { id } => {
                let n = page.edges.len();
                page.edges.retain(|e| e.id != *id);
                if n == page.edges.len() {
                    bad.push(format!("Connector {id} is not on this page"));
                }
            }
            Op::Layout { dir } => relayout = Some(*dir),
        }
    }
    page.repair();
    fresh.retain(|f| page.node(f).is_some());
    let new = fresh.len() + adopted;
    if relayout.is_some() || (new > 2 && new >= had) {
        layout::layout(page, relayout.unwrap_or_default());
    } else {
        // Outer containers first, so contents land inside them.
        let d = page.depths();
        fresh.sort_by_key(|f| d[f]);
        for f in &fresh {
            layout::place_new(page, f);
        }
    }
    (touched, bad)
}

fn translate(op: Op, page: &Page, rep: Option<&cloud::Report>) -> Op {
    let fix = |s: String| -> String {
        if page.node(&s).is_some() {
            return s;
        }
        let hit = live_ref(&s).and_then(|i| rep?.matched.iter().find(|m| *m.1 == i).map(|m| m.0.clone()));
        hit.unwrap_or(s)
    };
    match op {
        Op::AddEdge { from, to, label, dashed, both } => Op::AddEdge { from: fix(from), to: fix(to), label, dashed, both },
        Op::AddNode { id, kind, label, parent, props, body } => Op::AddNode { id, kind, label, parent: parent.map(fix), props, body },
        Op::UpdateNode { id, label, kind, parent, props, body, color } => Op::UpdateNode { id: fix(id), label, kind, parent: parent.map(fix), props, body, color },
        Op::DeleteNode { id } => Op::DeleteNode { id: fix(id) },
        o => o,
    }
}
