//! Component library, parsed once from assets/catalog.txt.
use crate::model::Rgb;
use eframe::egui::{vec2, Vec2};
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// Service tile with a caption underneath.
    Icon,
    /// Container that holds other nodes.
    Box,
    /// Geometry with text inside.
    Vector,
}

pub struct Kind {
    pub id: &'static str,
    pub name: &'static str,
    pub glyph: &'static str,
    pub props: Vec<&'static str>,
    pub aliases: Vec<&'static str>,
    pub library: &'static str,
    pub category: &'static str,
    pub color: Rgb,
    pub shape: Shape,
}

pub const LIBRARIES: &[(&str, &str)] = &[
    ("aws", "AWS"),
    ("azure", "Azure"),
    ("gcp", "Google Cloud"),
    ("k8s", "Kubernetes"),
    ("net", "Network & On-prem"),
    ("saas", "Apps & Tools"),
    ("oci", "Oracle Cloud"),
    ("do", "Other clouds"),
    ("host", "Web hosting (cPanel, Plesk)"),
    ("shape", "Basic shapes"),
    ("flow", "Flowchart & BPMN"),
    ("uml", "UML & Sequence"),
    ("data", "ER & Data flow"),
    ("c4", "C4 model"),
];

struct Catalog {
    kinds: Vec<Kind>,
    by_id: HashMap<&'static str, usize>,
}

fn catalog() -> &'static Catalog {
    static C: OnceLock<Catalog> = OnceLock::new();
    C.get_or_init(|| {
        let mut kinds = vec![];
        let (mut lib, mut cat, mut color, mut shape) = ("", "", Rgb(0, 0, 0), Shape::Icon);
        for l in include_str!("../assets/catalog.txt").lines().map(str::trim) {
            if l.is_empty() || l.starts_with('#') {
                continue;
            }
            let p: Vec<&'static str> = l.split('|').collect();
            if let Some(name) = p[0].strip_prefix('@') {
                lib = name;
                cat = p[1];
                color = Rgb::parse(p[2]).expect("catalog colour");
                shape = match p[3] {
                    "box" => Shape::Box,
                    "shape" => Shape::Vector,
                    _ => Shape::Icon,
                };
                continue;
            }
            let list = |i: usize| -> Vec<&'static str> {
                p.get(i).map(|s| s.split(',').filter(|x| !x.is_empty()).collect()).unwrap_or_default()
            };
            kinds.push(Kind {
                id: p[0],
                name: p[1],
                glyph: p.get(2).copied().unwrap_or(""),
                props: list(3),
                aliases: list(4),
                library: lib,
                category: cat,
                color: p.get(5).and_then(|c| Rgb::parse(c)).unwrap_or(color),
                shape,
            });
        }
        let by_id = kinds.iter().enumerate().map(|(i, k)| (k.id, i)).collect();
        Catalog { kinds, by_id }
    })
}

pub fn all() -> &'static [Kind] {
    &catalog().kinds
}
pub fn get(id: &str) -> Option<&'static Kind> {
    catalog().by_id.get(id).map(|&i| &catalog().kinds[i])
}
pub fn shape_of(id: &str) -> Shape {
    // `pack:` kinds come from an imported icon pack.
    get(id).map_or(Shape::Icon, |k| k.shape)
}
pub fn name_of(id: &str) -> String {
    get(id).map(|k| k.name.to_string()).unwrap_or_else(|| id.rsplit('/').next().unwrap_or(id).replace('_', " "))
}
pub fn color_of(id: &str) -> Rgb {
    get(id).map_or(Rgb(71, 85, 105), |k| k.color)
}

pub fn default_size(id: &str) -> Vec2 {
    match shape_of(id) {
        Shape::Icon => vec2(56.0, 56.0),
        Shape::Box if id == "shape.lane" => vec2(640.0, 170.0),
        Shape::Box => vec2(320.0, 220.0),
        Shape::Vector => match id {
            "shape.text" => vec2(160.0, 32.0),
            "shape.note" => vec2(160.0, 110.0),
            "shape.star" | "shape.triangle" | "shape.cube" => vec2(100.0, 90.0),
            "flow.decision" | "er.relationship" => vec2(150.0, 90.0),
            "flow.connector" => vec2(44.0, 44.0),
            "flow.offpage" => vec2(60.0, 60.0),
            "bpmn.start" | "bpmn.end" | "bpmn.intermediate" => vec2(40.0, 40.0),
            "bpmn.gateway" | "bpmn.parallel" => vec2(52.0, 52.0),
            "bpmn.data" => vec2(50.0, 64.0),
            "uml.initial" | "uml.final" => vec2(28.0, 28.0),
            "uml.actor" => vec2(50.0, 84.0),
            "uml.lifeline" => vec2(140.0, 320.0),
            "uml.class" | "uml.interface" | "uml.enum" | "er.entity" => vec2(200.0, 120.0),
            "c4.person" => vec2(180.0, 140.0),
            s if s.starts_with("c4.") => vec2(200.0, 110.0),
            _ => vec2(150.0, 64.0),
        },
    }
}

/// Lower-case words only, with vendor prefixes and pack noise removed.
pub fn normalize(s: &str) -> String {
    let mut spaced = String::new();
    let mut prev = ' ';
    for c in s.chars() {
        if c.is_uppercase() && prev.is_lowercase() {
            spaced.push(' ');
        }
        spaced.push(if c.is_alphanumeric() { c.to_ascii_lowercase() } else { ' ' });
        prev = c;
    }
    const NOISE: &[&str] = &["amazon", "aws", "arch", "res", "icon", "service", "svg", "color", "64", "48", "32", "16"];
    let w: Vec<&str> = spaced
        .split_whitespace()
        .filter(|w| !NOISE.contains(w) && !(w.len() >= 5 && w.chars().all(|c| c.is_ascii_digit())))
        .collect();
    w.join(" ")
}

/// Best-effort lookup for kind names produced by people, LLMs or other tools.
pub fn resolve(s: &str) -> Option<&'static Kind> {
    if let Some(k) = get(s) {
        return Some(k);
    }
    let lower = s.to_lowercase();
    if let Some(k) = get(&lower) {
        return Some(k);
    }
    let (lib, rest) = match lower.split_once(['.', ':', '/']) {
        Some((l, r)) if LIBRARIES.iter().any(|x| x.0 == l) => (Some(l.to_string()), r.to_string()),
        _ => {
            let l = if lower.contains("azure") {
                Some("azure")
            } else if lower.contains("aws") || lower.contains("amazon") {
                Some("aws")
            } else if lower.contains("gcp") || lower.contains("google") {
                Some("gcp")
            } else {
                None
            };
            (l.map(String::from), lower.clone())
        }
    };
    // "Azure Key Vault" and "Key Vault" are the same thing once the provider is known.
    let bare = |s: &str| {
        let n = normalize(s);
        let t = n.split(' ').filter(|w| !matches!(*w, "azure" | "microsoft" | "google" | "cloud" | "gcp")).collect::<Vec<_>>().join(" ");
        if t.is_empty() { n } else { t }
    };
    let want = bare(&rest);
    if want.is_empty() {
        return None;
    }
    let mut best: Option<(i32, &'static Kind)> = None;
    for k in all() {
        if lib.as_deref().is_some_and(|l| l != k.library) {
            continue;
        }
        let mut names = vec![bare(k.name), bare(k.id.split_once('.').unwrap().1)];
        names.extend(k.aliases.iter().map(|a| bare(a)));
        let score = names
            .iter()
            .map(|n| match n {
                n if n.replace(' ', "") == want.replace(' ', "") => 100,
                n if n.len() >= 3 && want.len() >= 3 && (n.starts_with(&want) || want.starts_with(n.as_str())) => {
                    60 - (n.len() as i32 - want.len() as i32).abs().min(40)
                }
                _ => 0,
            })
            .max()
            .unwrap_or(0);
        if score > best.map_or(19, |b| b.0) {
            best = Some((score, k));
        }
    }
    best.map(|b| b.1)
}

pub fn matches(k: &Kind, query: &str) -> bool {
    let hay = format!("{} {} {} {} {}", k.id, k.name, k.category, k.library, k.aliases.join(" ")).to_lowercase();
    query.to_lowercase().split_whitespace().all(|w| hay.contains(w))
}
