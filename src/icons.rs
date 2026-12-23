//! Built-in glyphs (Lucide, ISC) and user-imported vendor icon packs.
use crate::catalog;
use crate::model::Rgb;
use resvg::{tiny_skia, usvg};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

pub const AWS_ICONS_URL: &str = "https://aws.amazon.com/architecture/icons/";
pub const AZURE_ICONS_URL: &str = "https://learn.microsoft.com/azure/architecture/icons/";
pub const GCP_ICONS_URL: &str = "https://cloud.google.com/icons";

fn glyphs() -> &'static HashMap<String, String> {
    static G: OnceLock<HashMap<String, String>> = OnceLock::new();
    G.get_or_init(|| serde_json::from_str(include_str!("../assets/glyphs.json")).expect("glyphs.json"))
}
pub fn has_glyph(name: &str) -> bool {
    glyphs().contains_key(name)
}
/// SVG markup of a glyph on its 24x24 grid, without the outer element.
pub fn glyph_inner(name: &str) -> &'static str {
    glyphs().get(name).map(String::as_str).unwrap_or(r#"<rect x="4" y="4" width="16" height="16" rx="2"/>"#)
}
pub fn glyph_svg(name: &str, c: Rgb) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="{}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#,
        c.hex(),
        glyph_inner(name)
    )
}

#[derive(Clone, Serialize, Deserialize)]
pub struct PackIcon {
    pub name: String,
    pub category: String,
    pub svg: String,
}

/// Icons imported by the user. Keys look like `pack:aws/route_53`.
#[derive(Default, Clone)]
pub struct Packs {
    pub icons: BTreeMap<String, PackIcon>,
    /// catalog kind -> pack key
    pub matched: HashMap<&'static str, String>,
}

const VENDOR: &[(&str, &[u8])] = &[
    ("aws", include_bytes!("../assets/vendor/aws.zip")),
    ("k8s", include_bytes!("../assets/vendor/k8s.zip")),
];

fn pack_key(lib: &str, name: &str) -> String {
    format!("pack:{lib}/{}", catalog::normalize(name).replace(' ', "_"))
}

impl Packs {
    /// The official AWS and Kubernetes icons that ship with the app. Microsoft asks each person to accept its terms,
    /// so the Azure icons are fetched from Microsoft on request instead.
    pub fn bundled() -> Self {
        let mut p = Packs::default();
        for (lib, data) in VENDOR {
            let mut z = zip::ZipArchive::new(std::io::Cursor::new(*data)).expect("bundled icons");
            for i in 0..z.len() {
                let mut e = z.by_index(i).expect("bundled icons");
                let path = e.name().trim_end_matches(".svg").to_string();
                let (category, name) = path.split_once('/').expect("bundled icon path");
                let mut svg = String::new();
                e.read_to_string(&mut svg).expect("bundled icon is text");
                p.icons.entry(pack_key(lib, name)).or_insert(PackIcon { name: name.into(), category: category.into(), svg });
            }
        }
        p.rematch();
        p
    }

    /// Bundled icons plus anything the user imported, which wins.
    pub fn load(dir: &Path) -> Self {
        let mut p = Packs::bundled();
        for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if f.path().extension().is_some_and(|e| e == "json") {
                if let Some(m) = std::fs::read_to_string(f.path()).ok().and_then(|s| serde_json::from_str::<BTreeMap<String, PackIcon>>(&s).ok()) {
                    p.icons.extend(m);
                }
            }
        }
        p.rematch();
        p
    }

    pub fn has(&self, lib: &str) -> bool {
        let p = format!("pack:{lib}/");
        self.icons.range(p.clone()..).next().is_some_and(|(k, _)| k.starts_with(&p))
    }

    fn rematch(&mut self) {
        let mut by_name: HashMap<(&str, String), &String> = HashMap::new();
        for (key, i) in &self.icons {
            let lib = key.trim_start_matches("pack:").split('/').next().unwrap_or("");
            by_name.entry((lib, catalog::normalize(&i.name).replace(' ', ""))).or_insert(key);
        }
        self.matched = catalog::all()
            .iter()
            .filter(|k| k.shape != catalog::Shape::Vector)
            .filter_map(|k| {
                let (preferred, others): (Vec<&str>, Vec<&str>) = k.aliases.iter().partition(|a| a.starts_with('='));
                preferred
                    .into_iter()
                    .chain([k.name])
                    .chain(others)
                    .find_map(|n| by_name.get(&(k.library, catalog::normalize(n).replace(' ', ""))))
                    .map(|key| (k.id, key.to_string()))
            })
            .collect();
    }

    /// Pack icon to draw for a node kind, if there is one.
    pub fn key_for(&self, kind: &str) -> Option<&str> {
        if let Some((k, _)) = self.icons.get_key_value(kind) {
            return Some(k);
        }
        self.matched.get(kind).map(String::as_str)
    }

    /// Import every SVG from a zip or folder. Returns (icons read, catalog components matched).
    pub fn import(&mut self, src: &Path, store: &Path) -> Result<(usize, usize), String> {
        const MAX_SVG: u64 = 1 << 20;
        let mut files: Vec<(String, String)> = vec![];
        if src.is_dir() {
            let mut stack = vec![src.to_path_buf()];
            while let Some(d) = stack.pop() {
                for f in std::fs::read_dir(&d).map_err(|e| e.to_string())?.flatten() {
                    let (p, Ok(t)) = (f.path(), f.file_type()) else { continue };
                    if t.is_dir() {
                        stack.push(p);
                    } else if is_svg(&p.to_string_lossy()) && f.metadata().is_ok_and(|m| m.len() <= MAX_SVG) {
                        if let Ok(s) = std::fs::read_to_string(&p) {
                            files.push((p.strip_prefix(src).unwrap_or(&p).to_string_lossy().replace('\\', "/"), s));
                        }
                    }
                    if files.len() > 20_000 {
                        return Err("That folder has more than 20,000 SVG files. Pick the icon folder itself.".into());
                    }
                }
            }
        } else {
            let f = std::fs::File::open(src).map_err(|e| e.to_string())?;
            let mut z = zip::ZipArchive::new(f).map_err(|e| format!("Not a readable zip file: {e}"))?;
            for i in 0..z.len().min(20_000) {
                let Ok(e) = z.by_index(i) else { continue };
                let name = e.name().replace('\\', "/");
                if is_svg(&name) && !name.contains("__MACOSX") && e.size() <= MAX_SVG {
                    let mut s = String::new();
                    if e.take(MAX_SVG).read_to_string(&mut s).is_ok() {
                        files.push((name, s));
                    }
                }
            }
        }
        if files.is_empty() {
            return Err("No SVG icons found there.".into());
        }
        let all: String = files.iter().take(400).map(|f| f.0.to_lowercase() + "\n").collect();
        let stem = src.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        let lib = if all.contains("arch_") || stem.contains("aws") {
            "aws".to_string()
        } else if all.contains("icon-service") || stem.contains("azure") {
            "azure".into()
        } else if stem.contains("google") || stem.contains("gcp") {
            "gcp".into()
        } else {
            let s: String = stem.chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
            if s.is_empty() { "custom".into() } else { s }
        };
        let mut picked: BTreeMap<String, (i32, PackIcon)> = BTreeMap::new();
        for (path, svg) in files {
            if usvg::Tree::from_str(&svg, &safe_options()).is_err() {
                continue;
            }
            let file = path.rsplit('/').next().unwrap().trim_end_matches(".svg").trim_end_matches(".SVG");
            let low = path.to_lowercase();
            // Vendor packs ship several sizes and themes of the same icon; keep the largest light one.
            let mut rank = file.rsplit(['_', '-']).next().and_then(|s| s.parse::<i32>().ok()).filter(|n| *n <= 512).unwrap_or(0);
            if low.contains("dark") {
                rank -= 1000;
            }
            if low.contains("res_") {
                rank -= 500;
            }
            let name = pretty(file);
            let norm = catalog::normalize(&name);
            if norm.is_empty() {
                continue;
            }
            let dirs: Vec<&str> = path.split('/').collect();
            let category = dirs
                .iter()
                .rev()
                .skip(1)
                .find(|d| d.chars().any(|c| c.is_alphabetic()) && !d.to_lowercase().contains("light") && !d.to_lowercase().contains("dark"))
                .map(|d| d.trim_start_matches("Arch_").trim_start_matches("Res_").replace(['-', '_'], " "))
                .unwrap_or_default();
            let key = pack_key(&lib, &name);
            if picked.get(&key).is_none_or(|p| p.0 < rank) {
                picked.insert(key, (rank, PackIcon { name, category, svg }));
            }
        }
        let map: BTreeMap<String, PackIcon> = picked.into_iter().map(|(k, v)| (k, v.1)).collect();
        if map.is_empty() {
            return Err("None of the SVG files could be read.".into());
        }
        std::fs::create_dir_all(store).map_err(|e| e.to_string())?;
        let json = serde_json::to_string(&map).map_err(|e| e.to_string())?;
        std::fs::write(store.join(format!("{lib}.json")), json).map_err(|e| e.to_string())?;
        let n = map.len();
        self.icons.extend(map);
        self.rematch();
        let m = self.matched.values().filter(|k| k.starts_with(&format!("pack:{lib}/"))).count();
        Ok((n, m))
    }
}

fn is_svg(p: &str) -> bool {
    p.to_lowercase().ends_with(".svg")
}

/// `Arch_Amazon-EC2_64` -> `Amazon EC2`, `10021-icon-service-Virtual-Machine` -> `Virtual Machine`.
fn pretty(file: &str) -> String {
    let mut s = file.trim_start_matches("Arch_").trim_start_matches("Res_").to_string();
    if let Some(i) = s.find("icon-service-") {
        s = s[i + 13..].to_string();
    }
    for suf in ["_Light", "_Dark", "_16", "_32", "_48", "_64", "@5x"] {
        if let Some(t) = s.strip_suffix(suf) {
            s = t.to_string();
        }
    }
    s.replace(['-', '_'], " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

pub const FONT: &[u8] = include_bytes!("../assets/fonts/Geist-Regular.ttf");
pub const FONT_BOLD: &[u8] = include_bytes!("../assets/fonts/Geist-SemiBold.ttf");

/// Parser options that never touch the file system or network for linked images.
pub fn safe_options() -> usvg::Options<'static> {
    let mut o = usvg::Options::default();
    o.image_href_resolver.resolve_string = Box::new(|_, _| None);
    o
}

/// Options for rendering whole diagrams: embedded fonts first, then system fonts for other scripts.
pub fn text_options() -> usvg::Options<'static> {
    static DB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    let db = DB.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        db.load_font_data(FONT.to_vec());
        db.load_font_data(FONT_BOLD.to_vec());
        db.set_sans_serif_family("Geist");
        Arc::new(db)
    });
    let mut o = safe_options();
    o.fontdb = db.clone();
    o.font_family = "Geist".into();
    o
}

/// Rasterise an SVG into a square premultiplied RGBA bitmap.
pub fn rasterize(svg: &str, px: u32) -> Option<Vec<u8>> {
    let tree = usvg::Tree::from_str(svg, &safe_options()).ok()?;
    let s = tree.size();
    let k = px as f32 / s.width().max(s.height());
    let mut pm = tiny_skia::Pixmap::new(px, px)?;
    let t = tiny_skia::Transform::from_scale(k, k)
        .post_translate((px as f32 - s.width() * k) / 2.0, (px as f32 - s.height() * k) / 2.0);
    resvg::render(&tree, t, &mut pm.as_mut());
    Some(pm.take())
}

pub fn store_dir(config: &Path) -> PathBuf {
    config.join("icons")
}
