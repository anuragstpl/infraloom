//! Application state, menus, shortcuts and file handling.
use crate::canvas::{Drag, Textures, View};
use crate::catalog;
use crate::checks::{self, Issue};
use crate::cloud::{self, Cloud};
use crate::icons::{self, Packs};
use crate::layout::{self, Direction};
use crate::llm::Msg;
use crate::model::{Document, History, Node, Page};
use crate::ops::Op;
use crate::route::Routed;
use crate::scene::{Prim, Theme};
use crate::settings::{self, Settings};
use crate::{drawio, export, templates, terraform};
use eframe::egui::{self, pos2, vec2, Color32, Key, KeyboardShortcut, Modifiers, Pos2, Rect, Vec2};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Properties,
    Assistant,
    Checks,
    Cloud,
    Code,
}

#[derive(Default)]
pub struct QuickAdd {
    pub at: Pos2,
    pub from: Option<String>,
    pub query: String,
    pub pick: usize,
    pub shown: bool,
}

pub enum Proposal {
    None,
    Pending(Vec<Op>),
    Done(&'static str),
}

pub struct ChatItem {
    /// Page the message was about; proposals are applied there.
    pub page: usize,
    pub msg: Msg,
    pub proposal: Proposal,
    pub notes: Vec<String>,
}

pub enum ScanMsg {
    Step(String),
    Done(Box<Result<cloud::Inventory, String>>),
}

pub struct CloudPanel {
    pub cloud: Cloud,
    pub account: String,
    pub region: String,
    pub group: String,
    /// Resource groups of the subscription named in `groups_for`; `None` while loading.
    pub groups: Option<Result<Vec<String>, String>>,
    pub groups_for: String,
    pub groups_rx: Option<Receiver<Result<Vec<String>, String>>>,
    pub group_filter: String,
    pub accounts: Vec<(String, String)>,
    pub accounts_rx: Option<Receiver<Result<Vec<(String, String)>, String>>>,
    pub rx: Option<Receiver<ScanMsg>>,
    /// True when the running scan should be compared with the page rather than drawn.
    pub compare: bool,
    /// Question to put to the assistant once the running scan is done.
    pub ask: Option<String>,
    pub step: String,
    pub error: Option<String>,
    pub inventory: Option<cloud::Inventory>,
    pub report: Option<cloud::Report>,
    pub hide_idle: bool,
    /// Region of the running scan, for the page name.
    pub scanned: String,
    pub azure: Option<std::sync::Arc<crate::azure::Session>>,
    pub azure_rx: Option<Receiver<Result<crate::azure::Session, String>>>,
    /// Cancels whichever browser sign-in is running.
    pub azure_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub aws: Option<std::sync::Arc<crate::aws::Session>>,
    pub aws_rx: Option<Receiver<Result<crate::aws::Session, String>>>,
    /// Code shown on both sides of an AWS browser sign-in.
    pub aws_code: std::sync::Arc<std::sync::Mutex<String>>,
    pub aws_role: usize,
    pub aws_by_key: bool,
    pub aws_keys: crate::aws::Keys,
    pub host: Option<std::sync::Arc<crate::hosting::Session>>,
    pub host_rx: Option<Receiver<Result<crate::hosting::Session, String>>>,
    pub host_login: crate::hosting::Login,
    pub remember: bool,
    /// Which saved sign-ins have been looked up already.
    pub looked_up: HashSet<&'static str>,
}

pub struct TemplateCard {
    pub name: &'static str,
    pub group: &'static str,
    pub about: &'static str,
    pub page: Page,
    pub prims: Vec<Prim>,
    pub bounds: Rect,
}

pub enum Dialog {
    None,
    Settings,
    Templates,
    Shortcuts,
    About,
    /// Unsaved changes: what to do after the answer.
    Unsaved(After),
}
#[derive(Clone, PartialEq)]
pub enum After {
    Quit,
    New,
    Open(Option<PathBuf>),
}

pub struct App {
    pub doc: Document,
    pub page_no: usize,
    pub history: History,
    pub path: Option<PathBuf>,
    pub saved: Document,
    pub settings: Settings,
    pub packs: Packs,
    pub packs_rev: u32,
    pub tex: Textures,

    pub view: View,
    pub area: Rect,
    pub fit_next: bool,
    pub center_on: Option<Pos2>,
    pub sel: HashSet<String>,
    pub sel_edges: HashSet<String>,
    pub hover: Option<String>,
    pub drag: Drag,
    pub guides: Vec<[Pos2; 2]>,
    pub edit: Option<(String, String, bool)>,
    pub new_kind: Option<String>,
    pub quick: Option<QuickAdd>,
    pub menu_at: Pos2,

    pub rev: u64,
    pub dirty: bool,
    pub scene_key: Option<(u64, usize, bool, bool, u32)>,
    pub routes: Vec<Routed>,
    pub prims: Vec<Prim>,
    pub issues: Vec<Issue>,
    pub checked: Option<(u64, usize)>,
    /// Result of the live comparison per component: colour and symbol.
    pub drift_mark: HashMap<String, (Color32, char)>,
    /// Remarks made by the assistant, per page number.
    pub findings: Vec<(usize, Issue)>,

    pub library: String,
    pub search: String,
    pub focus_search: bool,
    pub tab: Tab,
    pub dialog: Dialog,
    pub toast: Option<(String, bool, Instant)>,
    pub templates: Vec<TemplateCard>,

    pub chat: Vec<ChatItem>,
    pub chat_input: String,
    pub chat_page: usize,
    pub chat_rx: Option<Receiver<Result<String, String>>>,
    pub key_input: String,
    pub key_known: HashMap<usize, bool>,
    pub models: Vec<String>,
    pub models_rx: Option<Receiver<Result<Vec<String>, String>>>,
    pub settings_note: Option<(String, bool)>,

    pub cloud: CloudPanel,
    pub code: String,
    pub code_rev: Option<(u64, usize)>,
    pub code_edited: bool,
    pub code_error: Option<String>,
    pub icons_rx: Option<Receiver<Result<PathBuf, String>>>,
    recovered: Option<Document>,
    last_autosave: Instant,
    title: String,
    pub allow_close: bool,
    held: Vec<egui::Event>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>) -> Self {
        let mut fonts = egui::FontDefinitions::default();
        for (name, data) in [("ui", icons::FONT), ("ui-bold", icons::FONT_BOLD)] {
            fonts.font_data.insert(name.into(), std::sync::Arc::new(egui::FontData::from_static(data)));
        }
        let rest = fonts.families[&egui::FontFamily::Proportional].clone();
        fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap().insert(0, "ui".into());
        fonts.families.insert(egui::FontFamily::Name("bold".into()), std::iter::once("ui-bold".to_string()).chain(rest).collect());
        cc.egui_ctx.set_fonts(fonts);
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);

        let settings = Settings::load();
        apply_style(&cc.egui_ctx, settings.dark);
        let doc = Document::default();
        let recovery = settings::config_dir().join("recovery.json");
        let recovered = std::fs::read_to_string(&recovery).ok().and_then(|s| Document::from_json(&s).ok());
        let mut app = App {
            history: History::new(&doc),
            saved: doc.clone(),
            doc,
            page_no: 0,
            path: None,
            packs: Packs::load(&icons::store_dir(&settings::config_dir())),
            packs_rev: 0,
            settings,
            tex: Textures::default(),
            view: View::default(),
            area: Rect::ZERO,
            fit_next: false,
            center_on: None,
            sel: HashSet::new(),
            sel_edges: HashSet::new(),
            hover: None,
            drag: Drag::None,
            guides: vec![],
            edit: None,
            new_kind: None,
            quick: None,
            menu_at: Pos2::ZERO,
            rev: 1,
            dirty: false,
            scene_key: None,
            routes: vec![],
            prims: vec![],
            issues: vec![],
            checked: None,
            drift_mark: HashMap::new(),
            findings: vec![],
            library: "aws".into(),
            search: String::new(),
            focus_search: false,
            tab: Tab::Properties,
            dialog: Dialog::None,
            toast: None,
            templates: vec![],
            chat: vec![],
            chat_input: String::new(),
            chat_page: 0,
            chat_rx: None,
            key_input: String::new(),
            key_known: HashMap::new(),
            models: vec![],
            models_rx: None,
            settings_note: None,
            cloud: CloudPanel {
                cloud: Cloud::Aws,
                account: String::new(),
                region: String::new(),
                group: String::new(),
                groups: None,
                groups_for: String::new(),
                groups_rx: None,
                group_filter: String::new(),
                accounts: vec![],
                accounts_rx: None,
                rx: None,
                compare: false,
                ask: None,
                step: String::new(),
                error: None,
                inventory: None,
                report: None,
                hide_idle: true,
                scanned: String::new(),
                azure: None,
                azure_rx: None,
                azure_cancel: Default::default(),
                aws: None,
                aws_rx: None,
                aws_code: Default::default(),
                aws_role: 0,
                aws_by_key: false,
                aws_keys: Default::default(),
                host: None,
                host_rx: None,
                host_login: Default::default(),
                remember: false,
                looked_up: HashSet::new(),
            },
            code: String::new(),
            code_rev: None,
            code_edited: false,
            code_error: None,
            icons_rx: None,
            recovered,
            last_autosave: Instant::now(),
            title: String::new(),
            allow_close: false,
            held: vec![],
        };
        if let Some(p) = open {
            app.open_path(&p);
        }
        app
    }

    pub fn page(&self) -> &Page {
        &self.doc.pages[self.page_no]
    }
    pub fn page_mut(&mut self) -> &mut Page {
        &mut self.doc.pages[self.page_no]
    }
    /// Call after every change to the document.
    pub fn touch(&mut self) {
        self.rev += 1;
        self.dirty = true;
    }
    pub fn unsaved(&self) -> bool {
        self.doc != self.saved
    }
    pub fn say(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), false, Instant::now()));
    }
    pub fn fail(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), true, Instant::now()));
    }
    pub fn clear_selection(&mut self) {
        self.sel.clear();
        self.sel_edges.clear();
    }
    pub fn select_only(&mut self, id: &str) {
        self.clear_selection();
        self.sel.insert(id.into());
    }
    pub fn reveal(&mut self, id: &str) {
        // Open collapsed parents so the component is visible.
        let mut cur = self.page().node(id).and_then(|n| n.parent.clone());
        while let Some(p) = cur {
            let Some(n) = self.page_mut().node_mut(&p) else { break };
            let was = std::mem::take(&mut n.collapsed);
            cur = n.parent.clone();
            if was {
                self.touch();
            }
        }
        if let Some(n) = self.page().node(id) {
            self.center_on = Some(n.rect().center());
            self.select_only(id);
        }
    }

    pub fn add_node(&mut self, kind: &str, at: Pos2, from: Option<&str>) -> String {
        let size = catalog::default_size(kind);
        let mut tl = at - size / 2.0;
        if catalog::shape_of(kind) == catalog::Shape::Box {
            tl = at - vec2(size.x / 2.0, 20.0);
        }
        if self.settings.snap {
            tl = pos2((tl.x / 10.0).round() * 10.0, (tl.y / 10.0).round() * 10.0);
        }
        let page = self.page_mut();
        let stem = if kind.starts_with("pack:") { "icon" } else { kind };
        let id = page.fresh_id(stem);
        let mut n = Node::new(&id, kind, catalog::name_of(kind), tl);
        match kind {
            "uml.class" => n.body = "- field: Type\n---\n+ method(): Type".into(),
            "uml.interface" => n.body = "+ method(): Type".into(),
            "uml.enum" => n.body = "First\nSecond".into(),
            "er.entity" => n.body = "PK id uuid\nname text\ncreated_at timestamptz".into(),
            _ => {}
        }
        page.nodes.push(n);
        page.reparent(&HashSet::from([id.clone()]));
        if let Some(f) = from {
            page.connect(f, &id, "");
        }
        self.touch();
        id
    }

    pub fn toggle_collapse(&mut self, id: &str) {
        if let Some(n) = self.page_mut().node_mut(id).filter(|n| n.is_box()) {
            n.collapsed = !n.collapsed;
            self.touch();
        }
    }

    pub fn delete_selection(&mut self) {
        let all: HashSet<String> = self.sel.clone();
        let edges = self.sel_edges.clone();
        let page = self.page_mut();
        page.edges.retain(|e| !edges.contains(&e.id));
        // Node and connector ids live in separate namespaces, so delete nodes on their own.
        let mut gone = all.clone();
        for i in &all {
            gone.extend(page.descendants(i));
        }
        page.nodes.retain(|n| !gone.contains(&n.id));
        page.edges.retain(|e| !gone.contains(&e.from) && !gone.contains(&e.to));
        self.clear_selection();
        self.touch();
    }

    pub fn arrange(&mut self, dir: Direction) {
        layout::layout(self.page_mut(), dir);
        self.touch();
        self.fit_next = true;
    }

    pub fn align(&mut self, how: &str) {
        let ids: Vec<String> = self.sel.iter().cloned().collect();
        let rects: Vec<(String, Rect)> = ids.iter().filter_map(|i| self.page().node(i).filter(|n| !n.locked).map(|n| (i.clone(), n.rect()))).collect();
        let Some(all) = rects.iter().map(|r| r.1).reduce(|a, b| a.union(b)) else { return };
        let mut moves: Vec<(String, Vec2)> = vec![];
        match how {
            "h" | "v" => {
                let mut r = rects;
                let key = |r: &Rect| if how == "h" { r.center().x } else { r.center().y };
                r.sort_by(|a, b| key(&a.1).total_cmp(&key(&b.1)));
                if r.len() < 3 {
                    return;
                }
                let (a, b, n) = (key(&r[0].1), key(&r[r.len() - 1].1), r.len() as f32 - 1.0);
                for (i, (id, q)) in r.iter().enumerate() {
                    let d = a + (b - a) * i as f32 / n - key(q);
                    moves.push((id.clone(), if how == "h" { vec2(d, 0.0) } else { vec2(0.0, d) }));
                }
            }
            _ => {
                for (id, r) in rects {
                    let d = match how {
                        "left" => vec2(all.left() - r.left(), 0.0),
                        "right" => vec2(all.right() - r.right(), 0.0),
                        "center" => vec2(all.center().x - r.center().x, 0.0),
                        "top" => vec2(0.0, all.top() - r.top()),
                        "bottom" => vec2(0.0, all.bottom() - r.bottom()),
                        _ => vec2(0.0, all.center().y - r.center().y),
                    };
                    moves.push((id, d));
                }
            }
        }
        for (id, d) in moves {
            self.page_mut().translate(&HashSet::from([id]), d);
        }
        self.touch();
    }

    /// Wrap the selection in a new container.
    pub fn group(&mut self, kind: &str) {
        let rects: Vec<Rect> = self.sel.iter().filter_map(|i| self.page().node(i)).map(|n| n.outer()).collect();
        let Some(b) = rects.into_iter().reduce(|a, b| a.union(b)) else { return };
        let parents: HashSet<Option<String>> = self.sel.iter().filter_map(|i| self.page().node(i)).map(|n| n.parent.clone()).collect();
        let sel = self.sel.clone();
        let page = self.page_mut();
        let id = page.fresh_id(kind);
        let mut n = Node::new(&id, kind, catalog::name_of(kind), b.min - vec2(20.0, 42.0));
        (n.w, n.h) = (b.width() + 40.0, b.height() + 62.0);
        n.parent = if parents.len() == 1 { parents.into_iter().next().unwrap().filter(|p| !sel.contains(p)) } else { None };
        page.nodes.push(n);
        for s in &sel {
            let inner = page.node(s).and_then(|n| n.parent.clone()).is_some_and(|p| sel.contains(&p));
            if !inner {
                page.node_mut(s).unwrap().parent = Some(id.clone());
            }
        }
        page.sort_depth();
        layout::fit_parents(page);
        self.select_only(&id);
        self.touch();
    }

    fn copy(&self, ctx: &egui::Context) -> bool {
        if self.sel.is_empty() {
            return false;
        }
        let clip = self.page().extract(&self.sel);
        ctx.copy_text(serde_json::to_string(&clip).unwrap_or_default());
        true
    }
    fn paste(&mut self, text: &str) {
        let page = serde_json::from_str::<Page>(text).map(|mut p| {
            p.repair();
            p
        });
        // Diagram-as-code can be pasted straight onto the canvas too.
        let page = page.ok().or_else(|| crate::dsl::build("clip", text).ok().filter(|p| !p.nodes.is_empty()));
        let Some(clip) = page else { return self.fail("The clipboard does not hold diagram components.") };
        let to = self.view.to_page(self.area, self.area.center());
        let d = clip.bounds().map_or(Vec2::splat(20.0), |b| to - b.center());
        let d = vec2((d.x / 10.0).round() * 10.0, (d.y / 10.0).round() * 10.0);
        self.sel = self.page_mut().insert(&clip, d);
        self.sel_edges.clear();
        self.touch();
    }
    pub fn duplicate(&mut self) {
        if self.sel.is_empty() {
            return;
        }
        let clip = self.page().extract(&self.sel);
        self.sel = self.page_mut().insert(&clip, vec2(30.0, 30.0));
        let ids = self.sel.clone();
        self.page_mut().reparent(&ids);
        self.touch();
    }

    // ---- files ----

    pub fn replace_doc(&mut self, d: Document, path: Option<PathBuf>, saved: bool) {
        self.saved = if saved { d.clone() } else { Document { format: 0, pages: vec![] } };
        self.history = History::new(&d);
        self.doc = d;
        self.path = path;
        self.page_no = 0;
        self.reset_view();
        self.rev += 1;
        self.cloud.report = None;
        self.drift_mark.clear();
        self.findings.clear();
        self.chat.clear();
        self.chat_rx = None;
        self.code_edited = false;
        if saved {
            let _ = std::fs::remove_file(settings::config_dir().join("recovery.json"));
        }
    }
    pub fn reset_view(&mut self) {
        self.clear_selection();
        self.edit = None;
        self.quick = None;
        self.hover = None;
        self.fit_next = true;
        self.view = View::default();
    }
    pub fn guarded(&mut self, a: After) {
        self.commit_edit();
        if self.unsaved() && !self.page_is_blank() { self.dialog = Dialog::Unsaved(a) } else { self.proceed(a) }
    }
    fn page_is_blank(&self) -> bool {
        self.path.is_none() && self.doc.pages.iter().all(|p| p.nodes.is_empty())
    }
    pub fn proceed(&mut self, a: After) {
        self.dialog = Dialog::None;
        match a {
            After::Quit => self.allow_close = true,
            After::New => self.replace_doc(Document::default(), None, true),
            After::Open(Some(p)) => self.open_path(&p),
            After::Open(None) => {
                if let Some(p) = rfd::FileDialog::new().add_filter("Diagrams", &["infraloom", "drawio", "xml", "txt"]).pick_file() {
                    self.open_path(&p);
                }
            }
        }
    }
    pub fn open_path(&mut self, p: &Path) {
        let r = std::fs::read_to_string(p).map_err(|e| e.to_string()).and_then(|s| {
            let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            match ext.as_str() {
                "drawio" | "xml" => drawio::read(&s).map(|d| (d, false)),
                "txt" => crate::dsl::build(&p.file_stem().unwrap_or_default().to_string_lossy(), &s).map(|pg| (Document { pages: vec![pg], ..Default::default() }, false)),
                _ => Document::from_json(&s).map(|d| (d, true)),
            }
        });
        match r {
            Ok((d, native)) => {
                self.replace_doc(d, native.then(|| p.to_path_buf()), native);
                self.settings.remember(&p.to_string_lossy());
            }
            Err(e) => self.fail(format!("Could not open {}: {e}", p.display())),
        }
    }
    pub fn save(&mut self, choose: bool) -> bool {
        self.commit_edit();
        let path = match self.path.clone().filter(|_| !choose) {
            Some(p) => p,
            None => {
                let name = self.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or("architecture.infraloom".into());
                let Some(mut p) = rfd::FileDialog::new().add_filter("InfraLoom diagram", &["infraloom"]).set_file_name(name).save_file() else { return false };
                if p.extension().is_none() {
                    p.set_extension("infraloom");
                }
                p
            }
        };
        // Write beside the target first so a crash cannot leave half a file.
        let tmp = path.with_extension("infraloom.tmp");
        match std::fs::write(&tmp, self.doc.to_json()).and_then(|_| std::fs::rename(&tmp, &path)) {
            Ok(()) => {
                self.saved = self.doc.clone();
                self.settings.remember(&path.to_string_lossy());
                self.say(format!("Saved {}", path.file_name().unwrap_or_default().to_string_lossy()));
                self.path = Some(path);
                let _ = std::fs::remove_file(settings::config_dir().join("recovery.json"));
                true
            }
            Err(e) => {
                self.fail(format!("Could not save: {e}"));
                false
            }
        }
    }

    pub fn export(&mut self, kind: &str) {
        self.commit_edit();
        let t = if self.settings.dark { Theme::dark() } else { Theme::light() };
        let page = self.page();
        let data: Result<Vec<u8>, String> = match kind {
            "svg" => export::svg(page, t, &self.packs, true).map(String::into_bytes),
            "png" => export::png(page, t, &self.packs, true, 2.0),
            "png-clear" => export::png(page, t, &self.packs, false, 2.0),
            "drawio" => Ok(drawio::write(&self.doc, &self.packs).into_bytes()),
            "mmd" => Ok(export::mermaid(page).into_bytes()),
            "tf" => Ok(terraform::write(page).into_bytes()),
            _ => Ok(crate::dsl::write(page).into_bytes()),
        };
        let ext = kind.split('-').next().unwrap();
        let data = match data {
            Ok(d) => d,
            Err(e) => return self.fail(e),
        };
        let stem = self.path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().to_string()).unwrap_or(page.name.replace(['/', '\\', ':'], "-"));
        if let Some(mut p) = rfd::FileDialog::new().add_filter(ext, &[ext]).set_file_name(format!("{stem}.{ext}")).save_file() {
            if p.extension().is_none() {
                p.set_extension(ext);
            }
            match std::fs::write(&p, data) {
                Ok(()) => self.say(format!("Exported {}", p.file_name().unwrap_or_default().to_string_lossy())),
                Err(e) => self.fail(format!("Could not export: {e}")),
            }
        }
    }

    pub fn import_icons(&mut self, folder: bool) {
        let d = rfd::FileDialog::new();
        let src = if folder { d.pick_folder() } else { d.add_filter("Icon pack", &["zip"]).pick_file() };
        if let Some(p) = src {
            self.import_icons_from(&p);
        }
    }
    pub fn import_icons_from(&mut self, p: &Path) {
        match self.packs.import(p, &icons::store_dir(&settings::config_dir())) {
            Ok((n, m)) => {
                self.packs_rev += 1;
                self.tex.clear();
                self.say(format!("Imported {n} icons; {m} library components use them."));
            }
            Err(e) => self.fail(e),
        }
    }

    pub fn add_page(&mut self, p: Page) {
        // Fill a blank first page instead of leaving it behind.
        if self.page().nodes.is_empty() {
            *self.page_mut() = p;
        } else {
            self.doc.pages.push(p);
            self.page_no = self.doc.pages.len() - 1;
        }
        self.reset_view();
        self.touch();
    }

    pub fn load_templates(&mut self) {
        if self.templates.is_empty() {
            for t in templates::all() {
                let page = t.page();
                // Labels are unreadable at thumbnail size.
                let mut bare = page.clone();
                bare.edges.iter_mut().for_each(|e| e.label.clear());
                let routes = crate::route::route_page(&bare, false);
                let prims = crate::scene::build(&bare, &routes, Theme::light(), &self.packs);
                let bounds = page.bounds().unwrap_or(Rect::ZERO).expand(20.0);
                self.templates.push(TemplateCard { name: t.name, group: t.group, about: t.about, page, prims, bounds });
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        const C: Modifiers = Modifiers::COMMAND;
        let hit = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
        if hit(C | Modifiers::SHIFT, Key::S) {
            self.save(true);
        }
        if hit(C, Key::S) {
            self.save(false);
        }
        if hit(C, Key::O) {
            self.guarded(After::Open(None));
        }
        if hit(C, Key::N) {
            self.guarded(After::New);
        }
        if hit(C, Key::F) {
            self.focus_search = true;
        }
        if ctx.wants_keyboard_input() || !matches!(self.dialog, Dialog::None) || self.quick.is_some() {
            return;
        }
        if hit(C | Modifiers::SHIFT, Key::Z) || hit(C, Key::Y) {
            self.redo();
        }
        if hit(C, Key::Z) {
            self.undo();
        }
        if hit(C, Key::A) {
            self.sel = self.page().nodes.iter().map(|n| n.id.clone()).collect();
        }
        if hit(C, Key::D) {
            self.duplicate();
        }
        if hit(C, Key::G) {
            self.group("shape.group");
        }
        if hit(C | Modifiers::SHIFT, Key::L) {
            self.arrange(Direction::Down);
        }
        if hit(C, Key::L) {
            self.arrange(Direction::Right);
        }
        if hit(C, Key::Num0) {
            self.fit_next = true;
        }
        for (k, z) in [(Key::Plus, 1.2), (Key::Equals, 1.2), (Key::Minus, 1.0 / 1.2)] {
            if hit(C, k) {
                self.view.zoom_at(self.area, self.area.center(), z);
            }
        }
        if hit(Modifiers::NONE, Key::Delete) || hit(Modifiers::NONE, Key::Backspace) {
            self.delete_selection();
        }
        if hit(Modifiers::NONE, Key::Escape) {
            self.clear_selection();
        }
        if hit(Modifiers::NONE, Key::Slash) {
            self.quick = Some(QuickAdd { at: self.view.to_page(self.area, self.area.center()), ..Default::default() });
        }
        if hit(Modifiers::NONE, Key::F2) {
            if let Some(id) = self.sel.iter().chain(&self.sel_edges).next().cloned() {
                self.begin_edit(&id);
            }
        }
        for (k, d) in [(Key::ArrowLeft, vec2(-1.0, 0.0)), (Key::ArrowRight, vec2(1.0, 0.0)), (Key::ArrowUp, vec2(0.0, -1.0)), (Key::ArrowDown, vec2(0.0, 1.0))] {
            for (m, s) in [(Modifiers::SHIFT, 1.0), (Modifiers::NONE, 10.0)] {
                if hit(m, k) && !self.sel.is_empty() {
                    let ids: HashSet<String> = self.sel.iter().filter(|i| self.page().node(i).is_some_and(|n| !n.locked)).cloned().collect();
                    self.page_mut().translate(&ids, d * s);
                    self.touch();
                }
            }
        }
        let events = ctx.input(|i| i.events.clone());
        for e in events {
            match e {
                egui::Event::Copy => {
                    self.copy(ctx);
                }
                egui::Event::Cut => {
                    if self.copy(ctx) {
                        self.delete_selection();
                    }
                }
                egui::Event::Paste(t) => self.paste(&t),
                _ => {}
            }
        }
    }
    pub fn undo(&mut self) {
        self.edit = None;
        if self.history.undo(&mut self.doc) {
            self.after_history();
        }
    }
    pub fn redo(&mut self) {
        self.edit = None;
        if self.history.redo(&mut self.doc) {
            self.after_history();
        }
    }
    fn after_history(&mut self) {
        self.page_no = self.page_no.min(self.doc.pages.len() - 1);
        let page = &self.doc.pages[self.page_no];
        self.sel.retain(|s| page.node(s).is_some());
        self.sel_edges.retain(|s| page.edges.iter().any(|e| e.id == *s));
        self.rev += 1;
    }

    fn autosave(&mut self) {
        if self.last_autosave.elapsed().as_secs() > 20 {
            self.last_autosave = Instant::now();
            if self.unsaved() && !self.page_is_blank() {
                let d = settings::config_dir();
                let _ = std::fs::create_dir_all(&d);
                let _ = std::fs::write(d.join("recovery.json"), self.doc.to_json());
            }
        }
    }

    fn recovery_bar(&mut self, ctx: &egui::Context) {
        if self.recovered.is_none() {
            return;
        }
        egui::TopBottomPanel::top("recovery").show_separator_line(false).frame(egui::Frame::new().fill(look(self.settings.dark).tint).inner_margin(egui::Margin::symmetric(20, 8))).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("InfraLoom closed with unsaved work last time.");
                if ui.button("Restore it").clicked() {
                    if let Some(d) = self.recovered.take() {
                        self.replace_doc(d, None, false);
                    }
                }
                if ui.button("Discard").clicked() {
                    self.recovered = None;
                    let _ = std::fs::remove_file(settings::config_dir().join("recovery.json"));
                }
            });
        });
    }
}

/// Colours of the window around the diagram.
#[derive(Clone, Copy)]
pub struct Look {
    pub canvas: Color32,
    pub surface: Color32,
    pub field: Color32,
    pub hover: Color32,
    pub line: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub tint: Color32,
    pub shadow: egui::Shadow,
}

pub fn look(dark: bool) -> Look {
    let c = Color32::from_rgb;
    let t = crate::scene::Theme::of(dark);
    if dark {
        Look { canvas: t.bg, surface: c(24, 27, 33), field: c(35, 39, 47), hover: c(45, 50, 60), line: c(41, 46, 55), ink: t.fg, muted: t.muted, accent: c(60, 199, 214), tint: c(18, 62, 70), shadow: egui::Shadow { offset: [0, 2], blur: 10, spread: 0, color: Color32::from_black_alpha(90) } }
    } else {
        Look { canvas: t.bg, surface: Color32::WHITE, field: c(241, 243, 246), hover: c(230, 234, 239), line: c(229, 232, 237), ink: t.fg, muted: t.muted, accent: crate::canvas::ACCENT, tint: c(218, 241, 243), shadow: egui::Shadow { offset: [0, 2], blur: 10, spread: 0, color: Color32::from_rgba_unmultiplied(20, 28, 45, 18) } }
    }
}

pub fn apply_style(ctx: &egui::Context, dark: bool) {
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    let l = look(dark);
    let line = egui::Stroke::new(1.0_f32, l.line);
    (v.panel_fill, v.window_fill, v.extreme_bg_color, v.faint_bg_color, v.code_bg_color) = (l.canvas, l.surface, l.field, l.field, l.field);
    v.window_stroke = line;
    v.window_corner_radius = 16.into();
    v.menu_corner_radius = 12.into();
    v.window_shadow = egui::Shadow { offset: [0, 12], blur: 36, spread: 0, color: Color32::from_black_alpha(if dark { 140 } else { 38 }) };
    v.popup_shadow = egui::Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(if dark { 120 } else { 28 }) };
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.fg_stroke.color = l.ink;
        w.corner_radius = 8.into();
        w.expansion = 0.0;
        w.bg_stroke = egui::Stroke::NONE;
    }
    v.widgets.noninteractive.bg_stroke = line;
    v.widgets.inactive.weak_bg_fill = l.field;
    v.widgets.inactive.bg_fill = if dark { Color32::from_rgb(62, 69, 82) } else { Color32::from_rgb(214, 219, 226) };
    v.widgets.hovered.weak_bg_fill = l.hover;
    v.widgets.hovered.bg_fill = l.hover;
    v.widgets.active.weak_bg_fill = l.tint;
    v.widgets.open.weak_bg_fill = l.hover;
    v.weak_text_color = Some(l.muted);
    v.selection.bg_fill = l.tint;
    v.selection.stroke = egui::Stroke::new(1.5_f32, l.accent);
    v.hyperlink_color = l.accent;
    // Follow the app's own setting, not the operating system's light or dark mode.
    let theme = if dark { egui::Theme::Dark } else { egui::Theme::Light };
    ctx.set_theme(theme);
    ctx.set_visuals_of(theme, v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(11.0, 5.0);
        s.spacing.interact_size.y = 28.0;
        s.spacing.menu_margin = 8.into();
        s.spacing.window_margin = 20.into();
        s.spacing.scroll = egui::style::ScrollStyle::floating();
        for (t, f) in s.text_styles.iter_mut() {
            f.size = match t {
                egui::TextStyle::Heading => 20.0,
                egui::TextStyle::Small => 11.5,
                egui::TextStyle::Monospace => 12.5,
                _ => 13.0,
            };
        }
    });
}

impl eframe::App for App {
    /// A press and release that arrive within one frame are spread over two, so very quick clicks are not lost.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let mut events = std::mem::take(&mut self.held);
        events.append(&mut raw.events);
        let is = |e: &egui::Event, down: bool| matches!(e, egui::Event::PointerButton { pressed, .. } if *pressed == down);
        let cut = events.iter().position(|e| is(e, true)).and_then(|a| events[a..].iter().position(|e| is(e, false)).map(|b| a + b));
        if let Some(c) = cut {
            self.held = events.split_off(c);
            ctx.request_repaint();
        }
        raw.events = events;
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close && self.unsaved() && !self.page_is_blank() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.dialog = Dialog::Unsaved(After::Quit);
        }
        if self.allow_close {
            let _ = std::fs::remove_file(settings::config_dir().join("recovery.json"));
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()));
        if let Some(p) = dropped {
            if p.extension().is_some_and(|e| e == "zip") { self.import_icons_from(&p) } else { self.guarded(After::Open(Some(p))) }
        }
        self.poll(ctx);
        self.shortcuts(ctx);
        if self.checked != Some((self.rev, self.page_no)) && matches!(self.drag, Drag::None) {
            self.issues = checks::run(self.page());
            let page = &self.doc.pages[self.page_no];
            let mine = self.findings.iter().filter(|f| f.0 == self.page_no && f.1.node.as_ref().is_none_or(|n| page.node(n).is_some())).map(|f| f.1.clone());
            self.issues.extend(mine);
            self.issues.sort_by_key(|i| i.level);
            self.checked = Some((self.rev, self.page_no));
        }

        self.recovery_bar(ctx);
        self.menu_bar(ctx);
        self.status_bar(ctx);
        self.library_panel(ctx);
        self.side_panel(ctx);
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| self.canvas(ui));
        self.quick_add(ctx);
        self.dialogs(ctx);
        self.show_toast(ctx);

        // One undo step per interaction: wait for the mouse button and text focus to be released.
        if self.dirty && matches!(self.drag, Drag::None) && !ctx.input(|i| i.pointer.any_down()) && !ctx.wants_keyboard_input() {
            self.dirty = false;
            self.history.commit(&self.doc);
            ctx.request_repaint();
        }
        self.autosave();
        let t = format!("{}{} - InfraLoom", if self.unsaved() && !self.page_is_blank() { "• " } else { "" }, self.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or("Untitled".into()));
        if t != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(t.clone()));
            self.title = t;
        }
    }
}
