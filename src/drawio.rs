//! draw.io (.drawio / .xml) export and import.
use crate::catalog::{self, Shape};
use crate::dsl::clean_id;
use crate::export::{base64, esc};
use crate::icons::{self, Packs};
use crate::model::{Arrow, Document, Edge, Node, Page, Rgb, Routing};
use eframe::egui::{pos2, vec2, Pos2, Vec2};
use std::collections::HashMap;
use std::fmt::Write;
use std::io::Read;

pub fn write(doc: &Document, packs: &Packs) -> String {
    let mut o = String::from("<mxfile host=\"InfraLoom\">\n");
    for (pi, page) in doc.pages.iter().enumerate() {
        let _ = write!(
            o,
            "<diagram id=\"p{pi}\" name=\"{}\"><mxGraphModel dx=\"1000\" dy=\"800\" grid=\"1\" gridSize=\"10\" page=\"0\"><root><mxCell id=\"0\"/><mxCell id=\"1\" parent=\"0\"/>\n",
            esc(&page.name)
        );
        for n in &page.nodes {
            let (px, py) = n.parent.as_ref().and_then(|p| page.node(p)).map_or((0.0, 0.0), |p| (p.x, p.y));
            let _ = write!(o, "<object label=\"{}\" infraloomKind=\"{}\"", esc(&html(n)), esc(&n.kind));
            if !n.body.is_empty() {
                let _ = write!(o, " infraloomLabel=\"{}\" infraloomBody=\"{}\"", esc(&n.label), esc(&n.body));
            }
            for (k, v) in &n.props {
                let _ = write!(o, " p_{}=\"{}\"", clean_id(k), esc(v));
            }
            let _ = write!(
                o,
                " id=\"{}\"><mxCell style=\"{}\" vertex=\"1\" parent=\"{}\"><mxGeometry x=\"{:.0}\" y=\"{:.0}\" width=\"{:.0}\" height=\"{:.0}\" as=\"geometry\"/></mxCell></object>\n",
                esc(&format!("n-{}", n.id)),
                esc(&style(n, packs)),
                esc(&n.parent.as_ref().map_or("1".into(), |p| format!("n-{p}"))),
                n.x - px,
                n.y - py,
                n.w,
                n.h
            );
        }
        for e in &page.edges {
            let mut s = String::from(match e.routing {
                Routing::Orthogonal => "edgeStyle=orthogonalEdgeStyle;rounded=1;",
                Routing::Straight => "edgeStyle=none;",
                Routing::Curved => "edgeStyle=orthogonalEdgeStyle;curved=1;",
            });
            s.push_str("html=1;fontSize=11;");
            s.push_str(match e.arrow {
                Arrow::None => "endArrow=none;",
                Arrow::End => "endArrow=block;",
                Arrow::Both => "startArrow=block;endArrow=block;",
                Arrow::Hollow => "endArrow=block;endFill=0;endSize=12;",
                Arrow::Diamond => "startArrow=diamond;startFill=1;endArrow=block;",
                Arrow::Many => "startArrow=ERone;endArrow=ERmany;",
            });
            if e.style.dashed {
                s.push_str("dashed=1;");
            }
            let _ = write!(s, "strokeColor={};strokeWidth={};", e.style.stroke.unwrap_or(Rgb(90, 104, 124)).hex(), e.style.width.unwrap_or(1.6));
            let _ = write!(
                o,
                "<mxCell id=\"{}\" value=\"{}\" style=\"{}\" edge=\"1\" parent=\"1\" source=\"{}\" target=\"{}\"><mxGeometry relative=\"1\" as=\"geometry\">",
                esc(&format!("e-{}", e.id)),
                esc(&esc(&e.label)),
                s,
                esc(&format!("n-{}", e.from)),
                esc(&format!("n-{}", e.to))
            );
            if !e.waypoints.is_empty() {
                o.push_str("<Array as=\"points\">");
                for w in &e.waypoints {
                    let _ = write!(o, "<mxPoint x=\"{:.0}\" y=\"{:.0}\"/>", w[0], w[1]);
                }
                o.push_str("</Array>");
            }
            o.push_str("</mxGeometry></mxCell>\n");
        }
        o.push_str("</root></mxGraphModel></diagram>\n");
    }
    o.push_str("</mxfile>\n");
    o
}

fn html(n: &Node) -> String {
    let l = esc(&n.label);
    if n.body.is_empty() {
        l.replace("&#10;", "<br>")
    } else {
        let lines: Vec<String> = n.body.lines().map(|l| if l.trim().starts_with("---") { "<hr>".into() } else { esc(l) + "<br>" }).collect();
        format!("<b>{l}</b><hr>{}", lines.concat())
    }
}

fn style(n: &Node, packs: &Packs) -> String {
    let c = catalog::color_of(&n.kind);
    match catalog::shape_of(&n.kind) {
        Shape::Icon => {
            let svg = match packs.key_for(&n.kind).and_then(|k| packs.icons.get(k)) {
                Some(i) => i.svg.clone(),
                None => format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 40 40"><rect width="40" height="40" rx="8" fill="{}"/><g transform="translate(8 8)" fill="none" stroke="{}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{}</g></svg>"#,
                    c.hex(),
                    "#ffffff",
                    icons::glyph_inner(catalog::get(&n.kind).map_or("image", |k| k.glyph))
                ),
            };
            format!("shape=image;html=1;verticalLabelPosition=bottom;verticalAlign=top;aspect=fixed;imageAspect=0;fontSize=12;image=data:image/svg+xml,{};", base64(svg.as_bytes()))
        }
        Shape::Box => format!(
            "rounded=1;arcSize=2;absoluteArcSize=0;container=1;collapsible=1;recursiveResize=0;html=1;whiteSpace=wrap;verticalAlign=top;align=left;spacingLeft=10;spacingTop=4;fontStyle=1;fillColor={};fillOpacity=8;strokeColor={};{}",
            n.style.fill.unwrap_or(c).hex(),
            n.style.stroke.unwrap_or(c).hex(),
            if n.style.dashed { "dashed=1;" } else { "" }
        ),
        Shape::Vector => {
            let base = match n.kind.as_str() {
                "shape.text" => "text;",
                "shape.ellipse" | "uml.usecase" | "er.attribute" | "dfd.process" | "flow.connector" | "bpmn.start" | "bpmn.intermediate" | "uml.initial" => "ellipse;",
                "bpmn.end" | "uml.final" => "ellipse;shape=endState;",
                "flow.decision" | "er.relationship" | "bpmn.gateway" | "bpmn.parallel" => "rhombus;",
                "shape.cylinder" | "flow.database" | "c4.database" => "shape=cylinder3;boundedLbl=1;size=12;",
                "shape.cloud" => "ellipse;shape=cloud;",
                "shape.hexagon" => "shape=hexagon;perimeter=hexagonPerimeter2;",
                "shape.triangle" => "triangle;direction=north;",
                "shape.note" => "shape=note;size=14;",
                "shape.cube" | "uml.node" => "shape=cube;size=12;",
                "shape.arrow" => "shape=singleArrow;",
                "flow.data" => "shape=parallelogram;perimeter=parallelogramPerimeter;",
                "flow.document" => "shape=document;",
                "flow.manual" => "shape=manualInput;",
                "flow.predefined" => "shape=process;",
                "flow.delay" => "shape=delay;",
                "flow.offpage" => "shape=offPageConnector;",
                "flow.terminator" => "rounded=1;arcSize=50;",
                "uml.actor" => "shape=umlActor;verticalLabelPosition=bottom;verticalAlign=top;",
                "uml.component" => "shape=component;",
                "uml.lifeline" => "shape=umlLifeline;perimeter=lifelinePerimeter;size=40;",
                "shape.rounded" | "uml.state" | "bpmn.task" | "c4.person" => "rounded=1;",
                _ => "rounded=0;",
            };
            let c4 = n.kind.starts_with("c4.");
            let mut s = format!("{base}html=1;whiteSpace=wrap;fontSize={};", n.style.font.unwrap_or(13.0));
            if n.kind != "shape.text" {
                let _ = write!(s, "strokeColor={};", n.style.stroke.unwrap_or(c).hex());
                match n.style.fill {
                    Some(f) => { let _ = write!(s, "fillColor={};", f.hex()); }
                    None if c4 => { let _ = write!(s, "fillColor={};fontColor=#ffffff;", c.hex()); }
                    None => {}
                }
            }
            if n.style.dashed {
                s.push_str("dashed=1;");
            }
            if matches!(n.kind.as_str(), "uml.class" | "uml.interface" | "uml.enum" | "er.entity") {
                s.push_str("align=left;verticalAlign=top;spacingLeft=6;");
            }
            s
        }
    }
}

pub fn unbase64(s: &str) -> Option<Vec<u8>> {
    let (mut o, mut acc, mut bits) = (vec![], 0u32, 0);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6 | v as u32) & 0xff_ffff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            o.push((acc >> bits) as u8);
        }
    }
    Some(o)
}

pub fn unpercent(s: &[u8]) -> String {
    let (mut o, mut i) = (vec![], 0);
    while i < s.len() {
        let hex = (s[i] == b'%').then(|| s.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        if let Some(b) = hex {
            o.push(b);
            i += 3;
        } else {
            o.push(s[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&o).into_owned()
}

/// draw.io stores pages either as plain XML or as base64(deflate(percent-encoded XML)).
fn inflate(s: &str) -> Result<String, String> {
    let raw = unbase64(s.trim()).ok_or("Unrecognised draw.io page data")?;
    let mut out = vec![];
    flate2::read::DeflateDecoder::new(&raw[..]).take(64 << 20).read_to_end(&mut out).map_err(|e| e.to_string())?;
    Ok(unpercent(&out))
}

fn plain(html: &str) -> String {
    let mut s = html.replace("<br>", "\n").replace("<br/>", "\n").replace("<br />", "\n").replace("</div><div>", "\n").replace("<hr>", "\n");
    while let Some(a) = s.find('<') {
        match s[a..].find('>') {
            Some(b) => s.replace_range(a..=a + b, ""),
            None => break,
        }
    }
    let s = s.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&#10;", "\n").replace("&amp;", "&");
    s.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

fn guess_kind(st: &HashMap<&str, &str>, raw: &str, has_kids: bool) -> String {
    let get = |k: &str| st.get(k).copied().unwrap_or("");
    let shape = get("shape");
    let res = if !get("resIcon").is_empty() { get("resIcon") } else if !get("grIcon").is_empty() { get("grIcon") } else if !get("prIcon").is_empty() { get("prIcon") } else { shape };
    let tail = res.rsplit('.').next().unwrap_or("").trim_start_matches("group_");
    if has_kids || get("container") == "1" || raw.starts_with("swimlane") || raw.starts_with("group") {
        let k = match tail {
            "vpc" | "vpc2" => "aws.vpc",
            "region" => "aws.region",
            "account" => "aws.account",
            "aws_cloud" | "aws_cloud_alt" => "aws.cloud",
            "auto_scaling_group" => "aws.asg",
            "security_group" if raw.contains("Public") => "aws.public_subnet",
            _ if raw.contains("group_security_group") => "aws.private_subnet",
            _ => "shape.group",
        };
        return k.into();
    }
    let by = |lib: &str, name: &str| catalog::resolve(&format!("{lib}.{name}")).filter(|k| k.shape == Shape::Icon).map(|k| k.id.to_string());
    if res.contains("mxgraph.aws") {
        return by("aws", tail).unwrap_or_else(|| "app.service".into());
    }
    if res.contains("mxgraph.gcp") {
        return by("gcp", tail).unwrap_or_else(|| "app.service".into());
    }
    if res.contains("mxgraph.kubernetes") {
        return by("k8s", tail).unwrap_or_else(|| "k8s.pod".into());
    }
    if res.contains("mxgraph.azure") {
        return by("azure", tail).unwrap_or_else(|| "app.service".into());
    }
    if res.contains("mxgraph.cisco") || res.contains("mxgraph.networks") {
        return by("net", tail).unwrap_or_else(|| "net.server".into());
    }
    let image = get("image");
    if image.contains("img/lib/") {
        let file = image.rsplit('/').next().unwrap_or("").trim_end_matches(".svg").trim_end_matches(".png");
        return by(if image.contains("azure") { "azure" } else { "aws" }, file).unwrap_or_else(|| "app.service".into());
    }
    let first = raw.split(';').next().unwrap_or("");
    match (first, shape) {
        (_, "image") => "app.service",
        (_, s) if s.starts_with("cylinder") => "shape.cylinder",
        (_, "cloud") => "shape.cloud",
        (_, "note") => "shape.note",
        (_, "hexagon") => "shape.hexagon",
        (_, "cube") => "shape.cube",
        (_, "document") => "flow.document",
        (_, "parallelogram") => "flow.data",
        (_, "process") => "flow.predefined",
        (_, "umlActor") => "uml.actor",
        (_, "umlLifeline") => "uml.lifeline",
        ("rhombus", _) => "flow.decision",
        ("ellipse", _) => "shape.ellipse",
        ("triangle", _) => "shape.triangle",
        ("text", _) => "shape.text",
        _ if get("rounded") == "1" => "shape.rounded",
        _ => "shape.rect",
    }
    .into()
}

pub fn read(xml: &str) -> Result<Document, String> {
    let opt = roxmltree::ParsingOptions { allow_dtd: false, nodes_limit: 2_000_000, ..Default::default() };
    let tree = roxmltree::Document::parse_with_options(xml, opt).map_err(|e| format!("Not a readable draw.io file: {e}"))?;
    let mut doc = Document { format: crate::model::FORMAT_VERSION, pages: vec![] };
    let root = tree.root_element();
    if root.has_tag_name("mxGraphModel") {
        doc.pages.push(read_model(root, "Page 1"));
    }
    for (i, d) in tree.descendants().filter(|n| n.has_tag_name("diagram")).enumerate() {
        let name = d.attribute("name").map(String::from).unwrap_or(format!("Page {}", i + 1));
        if let Some(m) = d.children().find(|c| c.has_tag_name("mxGraphModel")) {
            doc.pages.push(read_model(m, &name));
        } else if let Some(t) = d.text().filter(|t| !t.trim().is_empty()) {
            let x = inflate(t)?;
            let inner = roxmltree::Document::parse(&x).map_err(|e| e.to_string())?;
            doc.pages.push(read_model(inner.root_element(), &name));
        }
    }
    if doc.pages.is_empty() {
        return Err("No diagram pages found in this file.".into());
    }
    Ok(doc)
}

fn read_model<'t>(m: roxmltree::Node<'t, 't>, name: &str) -> Page {
    struct Cell<'a> {
        id: String,
        parent: String,
        cell: roxmltree::Node<'a, 'a>,
        holder: roxmltree::Node<'a, 'a>,
        at: Pos2,
        size: Vec2,
        vertex: bool,
    }
    let mut cells: Vec<Cell> = vec![];
    for c in m.descendants().filter(|n| n.has_tag_name("mxCell")) {
        let p = c.parent().filter(|p| p.has_tag_name("object") || p.has_tag_name("UserObject"));
        let holder = p.unwrap_or(c);
        let g = c.children().find(|g| g.has_tag_name("mxGeometry"));
        let num = |k: &str| g.and_then(|g| g.attribute(k)).and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(0.0);
        cells.push(Cell {
            id: holder.attribute("id").unwrap_or("").to_string(),
            parent: c.attribute("parent").unwrap_or("").to_string(),
            cell: c,
            holder,
            at: pos2(num("x"), num("y")),
            size: vec2(num("width"), num("height")),
            vertex: c.attribute("vertex") == Some("1"),
        });
    }
    let at: HashMap<&str, usize> = cells.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
    let abs = |mut i: usize| {
        let mut p = cells[i].at;
        for _ in 0..64 {
            match at.get(cells[i].parent.as_str()) {
                Some(&k) if cells[k].vertex => {
                    p += cells[k].at.to_vec2();
                    i = k;
                }
                _ => break,
            }
        }
        p
    };
    let mut page = Page::new(name);
    let mut ids: HashMap<&str, String> = HashMap::new();
    let mut late_labels: Vec<(String, String)> = vec![];
    for (i, c) in cells.iter().enumerate().filter(|(_, c)| c.vertex) {
        let raw = c.cell.attribute("style").unwrap_or("");
        let text = plain(c.holder.attribute("label").or(c.cell.attribute("value")).unwrap_or(""));
        if raw.contains("edgeLabel") {
            late_labels.push((c.parent.clone(), text));
            continue;
        }
        let st: HashMap<&str, &str> = raw.split(';').filter_map(|p| p.split_once('=')).collect();
        let kids = cells.iter().any(|k| k.vertex && k.parent == c.id);
        let own = c.holder.attribute("infraloomKind").filter(|k| catalog::get(k).is_some() || k.starts_with("pack:"));
        let kind = own.map(String::from).unwrap_or_else(|| guess_kind(&st, raw, kids));
        let mut id = clean_id(c.id.strip_prefix("n-").unwrap_or(&c.id));
        if own.is_none() || page.node(&id).is_some() {
            id = page.fresh_id(&kind);
        }
        let mut n = Node::new(&id, &kind, text, abs(i));
        if c.size.x > 4.0 && c.size.y > 4.0 {
            (n.w, n.h) = (c.size.x, c.size.y);
        }
        if let Some(l) = c.holder.attribute("infraloomLabel") {
            n.label = l.into();
        }
        n.body = c.holder.attribute("infraloomBody").unwrap_or("").into();
        for a in c.holder.attributes() {
            if let Some(k) = a.name().strip_prefix("p_") {
                n.props.insert(k.into(), a.value().into());
            }
        }
        if own.is_none() && catalog::shape_of(&kind) == Shape::Vector {
            n.style.fill = st.get("fillColor").and_then(|c| Rgb::parse(c)).filter(|c| *c != Rgb(255, 255, 255));
            n.style.stroke = st.get("strokeColor").and_then(|c| Rgb::parse(c)).filter(|c| *c != Rgb(0, 0, 0));
            n.style.text = st.get("fontColor").and_then(|c| Rgb::parse(c)).filter(|c| *c != Rgb(0, 0, 0));
        }
        n.style.dashed = st.get("dashed") == Some(&"1");
        ids.insert(&c.id, id);
        page.nodes.push(n);
    }
    for c in cells.iter().filter(|c| c.vertex) {
        if let (Some(me), Some(p)) = (ids.get(c.id.as_str()), ids.get(c.parent.as_str())) {
            let p = p.clone();
            page.node_mut(me).unwrap().parent = Some(p);
        }
    }
    for c in cells.iter().filter(|c| c.cell.attribute("edge") == Some("1")) {
        let end = |k: &str| c.cell.attribute(k).and_then(|s| ids.get(s));
        let (Some(a), Some(b)) = (end("source"), end("target")) else { continue };
        let mut e = Edge::new(page.fresh_edge_id(), a, b, &plain(c.holder.attribute("label").or(c.cell.attribute("value")).unwrap_or("")));
        if let Some(l) = late_labels.iter().find(|l| l.0 == c.id).filter(|_| e.label.is_empty()) {
            e.label = l.1.clone();
        }
        let s = c.cell.attribute("style").unwrap_or("");
        let st: HashMap<&str, &str> = s.split(';').filter_map(|p| p.split_once('=')).collect();
        e.routing = if s.contains("curved=1") { Routing::Curved } else if s.contains("orthogonalEdgeStyle") || s.contains("elbowEdgeStyle") { Routing::Orthogonal } else { Routing::Straight };
        let has = |k: &str| st.get(k).is_some_and(|v| *v != "none");
        e.arrow = match (has("startArrow"), st.get("endArrow") != Some(&"none")) {
            _ if st.get("endArrow") == Some(&"ERmany") => Arrow::Many,
            _ if st.get("startArrow") == Some(&"diamond") => Arrow::Diamond,
            (_, true) if st.get("endFill") == Some(&"0") && st.get("endArrow") == Some(&"block") => Arrow::Hollow,
            (true, true) => Arrow::Both,
            (_, false) => Arrow::None,
            _ => Arrow::End,
        };
        e.style.dashed = st.get("dashed") == Some(&"1");
        e.style.stroke = st.get("strokeColor").and_then(|c| Rgb::parse(c)).filter(|c| *c != Rgb(0, 0, 0) && *c != Rgb(90, 104, 124));
        let off = at.get(c.parent.as_str()).filter(|&&k| cells[k].vertex).map_or(Vec2::ZERO, |&k| abs(k).to_vec2());
        e.waypoints = c
            .cell
            .descendants()
            .filter(|p| p.has_tag_name("mxPoint") && !p.has_attribute("as"))
            .filter_map(|p| Some([p.attribute("x")?.parse::<f32>().ok()? + off.x, p.attribute("y")?.parse::<f32>().ok()? + off.y]))
            .collect();
        page.edges.push(e);
    }
    page.repair();
    page
}
