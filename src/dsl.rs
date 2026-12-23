//! Diagram-as-code. One line per node or connector; containers use braces.
//!
//! ```text
//! direction right
//! aws.vpc vpc "Production" cidr=10.0.0.0/16 {
//!   aws.ec2 web "Web server" instance_type=t3.medium
//! }
//! web -> db "TCP 5432"
//! ```
use crate::catalog;
use crate::layout::{self, Direction};
use crate::model::{Arrow, Edge, Node, Page, Rgb, Routing};
use eframe::egui::Pos2;
use std::collections::HashMap;
use std::fmt::Write;

const ARROWS: &[(&str, Arrow, bool)] = &[
    ("->", Arrow::End, false),
    ("-->", Arrow::End, true),
    ("<->", Arrow::Both, false),
    ("<-->", Arrow::Both, true),
    ("--", Arrow::None, false),
    ("..", Arrow::None, true),
    ("-|>", Arrow::Hollow, false),
    ("--|>", Arrow::Hollow, true),
    ("*->", Arrow::Diamond, false),
    ("-<", Arrow::Many, false),
];

fn tokens(l: &str) -> Result<Vec<(String, bool)>, String> {
    let mut out = vec![];
    let mut it = l.chars().peekable();
    while let Some(&c) = it.peek() {
        if c.is_whitespace() {
            it.next();
            continue;
        }
        if c == '#' {
            break;
        }
        let (mut s, mut quoted) = (String::new(), c == '"');
        while let Some(&c) = it.peek() {
            if c.is_whitespace() {
                break;
            }
            it.next();
            if c != '"' {
                s.push(c);
                continue;
            }
            quoted |= s.is_empty();
            loop {
                match it.next() {
                    Some('"') => break,
                    Some('\\') => match it.next() {
                        Some('n') => s.push('\n'),
                        Some(c) => s.push(c),
                        None => return Err("unfinished text".into()),
                    },
                    Some(c) => s.push(c),
                    None => return Err("missing closing quote".into()),
                }
            }
        }
        out.push((s, quoted));
    }
    Ok(out)
}

/// Parse text into a page. Positions are not set. Errors carry the line number.
pub fn parse(text: &str) -> Result<(Page, Direction), String> {
    let mut page = Page::new("");
    let mut dir = Direction::Right;
    let mut stack: Vec<String> = vec![];
    let mut last: Option<String> = None;
    let mut edges = vec![];
    for (no, raw) in text.lines().enumerate() {
        let no = no + 1;
        let l = raw.trim();
        if let Some(b) = l.strip_prefix('|') {
            let id = last.as_ref().ok_or(format!("Line {no}: a `|` line must follow a component"))?;
            let n = page.node_mut(id).unwrap();
            if !n.body.is_empty() {
                n.body.push('\n');
            }
            n.body.push_str(b.trim());
            continue;
        }
        let t = tokens(l).map_err(|e| format!("Line {no}: {e}"))?;
        if t.is_empty() {
            continue;
        }
        if t.len() == 1 && t[0].0 == "}" {
            stack.pop().ok_or(format!("Line {no}: unexpected `}}`"))?;
            continue;
        }
        if t[0].0 == "direction" && t.len() == 2 {
            dir = match t[1].0.as_str() {
                "down" => Direction::Down,
                "right" => Direction::Right,
                o => return Err(format!("Line {no}: direction is `right` or `down`, not `{o}`")),
            };
            continue;
        }
        if let Some(a) = t.get(1).filter(|t| !t.1).and_then(|t| ARROWS.iter().find(|a| a.0 == t.0)) {
            let to = t.get(2).ok_or(format!("Line {no}: connector has no target"))?;
            let mut e = Edge::new("", &t[0].0, &to.0, "");
            (e.arrow, e.style.dashed) = (a.1, a.2);
            for x in &t[3..] {
                match x.0.split_once('=') {
                    _ if x.1 => e.label = x.0.clone(),
                    Some(("color", v)) => e.style.stroke = Rgb::parse(v),
                    Some(("routing", "straight")) => e.routing = Routing::Straight,
                    Some(("routing", "curved")) => e.routing = Routing::Curved,
                    _ => return Err(format!("Line {no}: put connector labels in quotes, near `{}`", x.0)),
                }
            }
            edges.push((no, e));
            last = None;
            continue;
        }
        let kind = if t[0].0.starts_with("pack:") {
            t[0].0.clone()
        } else {
            catalog::resolve(&t[0].0).ok_or(format!("Line {no}: unknown component `{}`", t[0].0))?.id.to_string()
        };
        let mut rest = &t[1..];
        let id = match rest.first() {
            Some(x) if !x.1 && !x.0.contains('=') && x.0 != "{" => {
                rest = &rest[1..];
                x.0.clone()
            }
            _ => page.fresh_id(&kind),
        };
        if page.node(&id).is_some() {
            return Err(format!("Line {no}: `{id}` is used twice"));
        }
        let mut n = Node::new(&id, &kind, catalog::name_of(&kind), Pos2::ZERO);
        n.parent = stack.last().cloned();
        let mut open = false;
        for x in rest {
            if x.0 == "{" && !x.1 {
                open = true;
            } else if x.1 {
                n.label = x.0.clone();
            } else if let Some((k, v)) = x.0.split_once('=') {
                if k == "color" {
                    n.style.fill = Rgb::parse(v);
                } else {
                    n.props.insert(k.into(), v.into());
                }
            } else {
                return Err(format!("Line {no}: did not understand `{}` (use quotes for names, key=value for properties)", x.0));
            }
        }
        if open {
            if !n.is_box() {
                return Err(format!("Line {no}: `{kind}` cannot contain other components"));
            }
            stack.push(id.clone());
        }
        page.nodes.push(n);
        last = Some(id);
    }
    if let Some(s) = stack.last() {
        return Err(format!("`{s}` is missing its closing `}}`"));
    }
    for (no, mut e) in edges {
        for end in [&e.from, &e.to] {
            if page.node(end).is_none() {
                return Err(format!("Line {no}: `{end}` is not defined"));
            }
        }
        e.id = page.fresh_edge_id();
        page.edges.push(e);
    }
    for n in &mut page.nodes {
        if let Some(h) = layout::table_height(&n.kind, &n.body) {
            n.h = h.max(50.0);
        }
    }
    Ok((page, dir))
}

/// Parse and lay out from scratch.
pub fn build(name: &str, text: &str) -> Result<Page, String> {
    let (mut p, dir) = parse(text)?;
    p.name = name.into();
    p.repair();
    layout::layout(&mut p, dir);
    Ok(p)
}

/// Apply edited text to an existing page, keeping positions and styling of components that remain.
pub fn apply(old: &Page, text: &str) -> Result<Page, String> {
    let (mut p, dir) = parse(text)?;
    p.name = old.name.clone();
    let prev: HashMap<&str, &Node> = old.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut fresh = vec![];
    for n in &mut p.nodes {
        if let Some(o) = prev.get(n.id.as_str()) {
            (n.x, n.y, n.w, n.collapsed, n.locked) = (o.x, o.y, o.w, o.collapsed, o.locked);
            n.h = if o.body == n.body { o.h } else { n.h.max(o.h) };
            let fill = n.style.fill;
            n.style = o.style.clone();
            n.style.fill = fill;
            if o.parent != n.parent {
                fresh.push(n.id.clone());
            }
        } else {
            fresh.push(n.id.clone());
        }
    }
    for e in &mut p.edges {
        if let Some(o) = old.edges.iter().find(|o| o.from == e.from && o.to == e.to && o.label == e.label) {
            e.waypoints = o.waypoints.clone();
            e.style.width = o.style.width;
        }
    }
    p.repair();
    if fresh.len() * 2 > p.nodes.len() {
        layout::layout(&mut p, dir);
    } else {
        for f in fresh {
            layout::place_new(&mut p, &f);
        }
    }
    Ok(p)
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
}

pub fn write(page: &Page) -> String {
    fn node(out: &mut String, page: &Page, n: &Node, depth: usize) {
        let pad = "  ".repeat(depth);
        let _ = write!(out, "{pad}{} {} {}", n.kind, n.id, quote(&n.label));
        for (k, v) in &n.props {
            let plain = !v.is_empty() && !v.contains(|c: char| c.is_whitespace() || c == '"' || c == '#' || c == '\\');
            let _ = write!(out, " {k}={}", if plain { v.clone() } else { quote(v) });
        }
        if let Some(c) = n.style.fill {
            let _ = write!(out, " color=\"{}\"", c.hex());
        }
        let kids: Vec<&Node> = page.nodes.iter().filter(|c| c.parent.as_deref() == Some(&n.id)).collect();
        out.push_str(if kids.is_empty() { "\n" } else { " {\n" });
        for l in n.body.lines() {
            let _ = writeln!(out, "{pad}  | {l}");
        }
        for k in &kids {
            node(out, page, k, depth + 1);
        }
        if !kids.is_empty() {
            let _ = writeln!(out, "{pad}}}");
        }
    }
    let mut out = String::new();
    for n in page.nodes.iter().filter(|n| n.parent.is_none()) {
        node(&mut out, page, n, 0);
    }
    if !page.edges.is_empty() {
        out.push('\n');
    }
    for e in &page.edges {
        let a = ARROWS
            .iter()
            .find(|a| a.1 == e.arrow && a.2 == e.style.dashed)
            .or_else(|| ARROWS.iter().find(|a| a.1 == e.arrow))
            .unwrap()
            .0;
        let _ = write!(out, "{} {a} {}", e.from, e.to);
        if !e.label.is_empty() {
            let _ = write!(out, " {}", quote(&e.label));
        }
        match e.routing {
            Routing::Straight => out.push_str(" routing=straight"),
            Routing::Curved => out.push_str(" routing=curved"),
            Routing::Orthogonal => {}
        }
        if let Some(c) = e.style.stroke {
            let _ = write!(out, " color=\"{}\"", c.hex());
        }
        out.push('\n');
    }
    out
}

/// Turn any name into an id usable in text form.
pub fn clean_id(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
    let t = t.trim_matches(['_', '-']).to_string();
    if t.is_empty() { "item".into() } else { t }
}
