//! SVG, PNG and Mermaid output.
use crate::catalog;
use crate::icons::{self, Packs};
use crate::model::{Page, Rgb};
use crate::route;
use crate::scene::{self, HAlign, Line, Prim, Theme};
use eframe::egui::{Color32, Rect};
use resvg::{tiny_skia, usvg};
use std::fmt::Write;

pub fn esc(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            '\n' => "&#10;".into(),
            c => c.to_string(),
        })
        .collect()
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(data.len() * 4 / 3 + 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            o.push(if i <= c.len() { T[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    o
}

fn hex(c: Color32) -> String {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    Rgb(r, g, b).hex()
}

fn paint(fill: Option<Color32>, line: Option<Line>) -> String {
    let mut s = match fill {
        Some(c) if c.a() < 255 => format!(r#" fill="{}" fill-opacity="{:.2}""#, hex(c), c.a() as f32 / 255.0),
        Some(c) => format!(r#" fill="{}""#, hex(c)),
        None => r#" fill="none""#.into(),
    };
    if let Some(l) = line {
        let _ = write!(s, r#" stroke="{}" stroke-width="{}" stroke-linejoin="round""#, hex(l.color), l.width);
        if l.dashed {
            s.push_str(r#" stroke-dasharray="6 4""#);
        }
    }
    s
}

pub fn svg(page: &Page, theme: Theme, packs: &Packs, background: bool) -> Result<String, String> {
    let routes = route::route_page(page, false);
    let mut b = page.bounds().ok_or("The page is empty.")?;
    for p in routes.iter().flat_map(|r| r.pts.iter().copied().chain([r.label_at])) {
        b = b.union(Rect::from_min_max(p, p));
    }
    let b = b.expand(28.0);
    let mut o = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w:.0}" height="{h:.0}" viewBox="{:.1} {:.1} {w:.1} {h:.1}" font-family="'IBM Plex Sans','Segoe UI',Helvetica,Arial,sans-serif">"#,
        b.left(),
        b.top(),
        w = b.width(),
        h = b.height()
    );
    let _ = write!(o, "<title>{}</title>", esc(&page.name));
    if background {
        let _ = write!(o, r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="{}"/>"#, b.left(), b.top(), b.width(), b.height(), hex(theme.bg));
    }
    for p in scene::build(page, &routes, theme, packs) {
        match p {
            Prim::Rect { rect: r, radius, fill, line } => {
                let _ = write!(o, r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="{radius:.1}"{}/>"#, r.left(), r.top(), r.width(), r.height(), paint(fill, line));
            }
            Prim::Poly { pts, closed, fill, line } => {
                let d: Vec<String> = pts.iter().map(|p| format!("{:.1} {:.1}", p.x, p.y)).collect();
                let _ = write!(o, r#"<path d="M{}{}"{}/>"#, d.join("L"), if closed { "Z" } else { "" }, paint(fill, line));
            }
            Prim::Text { pos, align, size, color, bold, text } => {
                let a = match align {
                    HAlign::Left => "start",
                    HAlign::Center => "middle",
                    HAlign::Right => "end",
                };
                let _ = write!(
                    o,
                    r#"<text x="{:.1}" y="{:.1}" font-size="{size}" text-anchor="{a}" fill="{}"{}>{}</text>"#,
                    pos.x,
                    pos.y + size * 0.35,
                    hex(color),
                    if bold { r#" font-weight="600""# } else { "" },
                    esc(&text)
                );
            }
            Prim::Glyph { rect: r, name, color } => {
                let _ = write!(
                    o,
                    r#"<g transform="translate({:.1} {:.1}) scale({:.3})" fill="none" stroke="{}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{}</g>"#,
                    r.left(),
                    r.top(),
                    r.width() / 24.0,
                    color.hex(),
                    icons::glyph_inner(&name)
                );
            }
            Prim::Pack { rect: r, key } => {
                if let Some(i) = packs.icons.get(&key) {
                    let _ = write!(
                        o,
                        r#"<image x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" href="data:image/svg+xml;base64,{}"/>"#,
                        r.left(),
                        r.top(),
                        r.width(),
                        r.height(),
                        base64(i.svg.as_bytes())
                    );
                }
            }
        }
    }
    o.push_str("</svg>\n");
    Ok(o)
}

pub fn png(page: &Page, theme: Theme, packs: &Packs, background: bool, scale: f32) -> Result<Vec<u8>, String> {
    let s = svg(page, theme, packs, background)?;
    let tree = usvg::Tree::from_str(&s, &icons::text_options()).map_err(|e| e.to_string())?;
    let size = tree.size();
    // Keep very large diagrams inside a bitmap most viewers can open.
    let k = scale.min(16_000.0 / size.width().max(size.height()));
    let mut pm = tiny_skia::Pixmap::new((size.width() * k).ceil() as u32, (size.height() * k).ceil() as u32).ok_or("The diagram is too large for a PNG. Use SVG instead.")?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
    pm.encode_png().map_err(|e| e.to_string())
}

pub fn mermaid(page: &Page) -> String {
    let safe = |s: &str| format!("n_{}", s.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect::<String>());
    let text = |s: &str| s.replace('"', "#quot;").replace('\n', "<br/>");
    let mut o = String::new();
    if page.nodes.iter().any(|n| n.kind == "uml.lifeline") {
        o.push_str("sequenceDiagram\n");
        for n in page.nodes.iter().filter(|n| n.kind == "uml.lifeline") {
            let _ = writeln!(o, "  participant {} as {}", safe(&n.id), text(&n.label));
        }
        for e in &page.edges {
            let _ = writeln!(o, "  {}{}{}: {}", safe(&e.from), if e.style.dashed { "-->>" } else { "->>" }, safe(&e.to), text(if e.label.is_empty() { " " } else { &e.label }));
        }
        return o;
    }
    fn walk(o: &mut String, page: &Page, parent: Option<&str>, depth: usize, safe: &dyn Fn(&str) -> String, text: &dyn Fn(&str) -> String) {
        for n in page.nodes.iter().filter(|n| n.parent.as_deref() == parent) {
            let (pad, id, l) = ("  ".repeat(depth), safe(&n.id), text(&n.label));
            if n.is_box() {
                let _ = writeln!(o, "{pad}subgraph {id}[\"{l}\"]");
                walk(o, page, Some(&n.id), depth + 1, safe, text);
                let _ = writeln!(o, "{pad}end");
                continue;
            }
            let (a, b) = match n.kind.as_str() {
                "flow.decision" | "bpmn.gateway" => ("{", "}"),
                "flow.terminator" => ("([", "])"),
                "flow.connector" | "shape.ellipse" => ("((", "))"),
                "flow.data" => ("[/", "/]"),
                k if catalog::get(k).is_some_and(|k| matches!(k.glyph, "database" | "cylinder" | "database-zap")) || k.ends_with("cylinder") || k.ends_with("database") => ("[(", ")]"),
                _ => ("[", "]"),
            };
            let name = catalog::name_of(&n.kind);
            let sub = if n.kind.starts_with("flow.") || n.kind.starts_with("shape.") || name == n.label { String::new() } else { format!("<br/><small>{}</small>", text(&name)) };
            let _ = writeln!(o, "{pad}{id}{a}\"{l}{sub}\"{b}");
        }
    }
    o.push_str("flowchart LR\n");
    walk(&mut o, page, None, 1, &safe, &text);
    for e in &page.edges {
        use crate::model::Arrow::*;
        let a = match (e.arrow, e.style.dashed) {
            (None, false) => "---",
            (None, true) => "-.-",
            (Both, _) => "<-->",
            (_, false) => "-->",
            (_, true) => "-.->",
        };
        let l = if e.label.is_empty() { String::new() } else { format!("|\"{}\"|", text(&e.label)) };
        let _ = writeln!(o, "  {} {a}{l} {}", safe(&e.from), safe(&e.to));
    }
    o
}
