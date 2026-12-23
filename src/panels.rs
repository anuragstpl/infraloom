//! Everything around the canvas: menus, component library, side tabs, dialogs.
use crate::app::{After, App, ChatItem, Dialog, Proposal, ScanMsg, Tab};
use crate::app::look;
use crate::canvas::{self, bold, ACCENT};
use crate::catalog::{self, Shape, LIBRARIES};
use crate::checks::Level;
use crate::cloud::{self, Cloud, Drift};
use crate::hosting::{self, Panel};
use crate::icons;
use crate::layout::Direction;
use crate::llm::{self, Msg};
use crate::model::{Arrow, Page, Rgb, Routing};
use crate::ops;
use crate::scene;
use crate::settings::{self, Provider};
use eframe::egui::{self, pos2, vec2, Align, Color32, Key, Layout, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use std::collections::{BTreeMap, HashSet};
use std::sync::mpsc::channel;

const DRAW_PROMPT: &str = "Draw my live network from the connected account. Show networks, subnets, entry points, compute, data stores and how they connect. Leave out noise such as default or empty networks, and say what you left out.";
const EVALUATE_PROMPT: &str = "Evaluate this diagram against my live account. Link drawn components to the running resource they stand for where the name differs but the evidence is clear. Then summarise what is already there, what is missing, what is different, and what is running but not drawn. Add a finding for every important gap or risk.";

const RED: Color32 = Color32::from_rgb(206, 44, 44);
const AMBER: Color32 = Color32::from_rgb(196, 118, 4);
const BLUE: Color32 = Color32::from_rgb(38, 110, 190);
const GREEN: Color32 = Color32::from_rgb(27, 128, 78);

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}
fn strong(s: impl Into<String>) -> RichText {
    RichText::new(s).font(bold(13.0))
}
fn primary(s: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(s.to_string()).font(bold(13.0)).color(Color32::WHITE)).fill(ACCENT)
}

fn tick(ui: &mut egui::Ui, on: &mut bool, text: &str) -> egui::Response {
    let g = ui.painter().layout(text.to_string(), egui::FontId::proportional(13.0), ui.visuals().text_color(), (ui.available_width() - 28.0).max(60.0));
    let (r, mut resp) = ui.allocate_exact_size(vec2(if text.is_empty() { 18.0 } else { 26.0 + g.size().x }, g.size().y.max(24.0)), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *on, text));
    let b = Rect::from_center_size(pos2(r.left() + 9.0, r.center().y), vec2(18.0, 18.0));
    let edge = if resp.hovered() || resp.has_focus() { ACCENT } else { ui.visuals().widgets.inactive.bg_fill };
    ui.painter().rect(b, 5.0, if *on { ACCENT } else { Color32::TRANSPARENT }, Stroke::new(1.5_f32, if *on { ACCENT } else { edge }), StrokeKind::Inside);
    if *on {
        let c = b.center();
        ui.painter().add(egui::Shape::line(vec![c + vec2(-4.0, 0.2), c + vec2(-1.2, 3.0), c + vec2(4.2, -3.0)], Stroke::new(1.8_f32, Color32::WHITE)));
    }
    ui.painter().galley(pos2(r.left() + 26.0, r.center().y - g.size().y / 2.0), g, Color32::WHITE);
    resp
}
fn field(s: &mut dyn egui::TextBuffer) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(s).margin(egui::Margin::symmetric(10, 6))
}
fn chevron(ui: &egui::Ui, r: Rect, v: &egui::style::WidgetVisuals, _open: bool) {
    arrow(ui, r.center(), 1.0, v.fg_stroke.color);
}
fn fold(ui: &mut egui::Ui, open: f32, r: &egui::Response) {
    arrow(ui, r.rect.center(), open, ui.visuals().weak_text_color());
}
/// A chevron that points right at 0 and down at 1.
fn arrow(ui: &egui::Ui, c: Pos2, open: f32, ink: Color32) {
    let rot = egui::emath::Rot2::from_angle((open - 1.0) * std::f32::consts::FRAC_PI_2);
    let pts = [vec2(-4.0, -2.0), vec2(0.0, 2.0), vec2(4.0, -2.0)].map(|p| c + rot * p);
    ui.painter().add(egui::Shape::line(pts.to_vec(), Stroke::new(1.6_f32, ink)));
}

/// A row of choices where the current one is raised.
fn segmented<T: PartialEq + Copy>(ui: &mut egui::Ui, id: &str, dark: bool, now: &mut T, items: &[(T, &str)]) {
    let l = look(dark);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    ui.painter().rect_filled(r, 10.0, l.field);
    let inner = r.shrink(3.0);
    let mut size = 12.5;
    let mut w: Vec<f32> = items.iter().map(|i| scene::text_width(i.1, size, true)).collect();
    let sum: f32 = w.iter().sum();
    if sum + 6.0 * items.len() as f32 > inner.width() {
        let k = ((inner.width() - 6.0 * items.len() as f32) / sum).max(0.8);
        size *= k;
        w.iter_mut().for_each(|x| *x *= k);
    }
    let pad = (inner.width() - w.iter().sum::<f32>()) / items.len() as f32;
    let mut x = inner.left();
    for ((v, t), w) in items.iter().zip(w) {
        let c = Rect::from_min_size(pos2(x, inner.top()), vec2(w + pad, inner.height()));
        x += w + pad;
        let resp = ui.interact(c, ui.id().with((id, t)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, now == v, *t));
        if resp.clicked() {
            *now = *v;
        }
        let on = now == v;
        if on {
            ui.painter().add(egui::Shadow { offset: [0, 1], blur: 4, spread: 0, color: Color32::from_black_alpha(if dark { 90 } else { 28 }) }.as_shape(c, 8));
            ui.painter().rect_filled(c, 8.0, if dark { l.hover } else { l.surface });
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(c, 8.0, Stroke::new(1.5_f32, l.accent), StrokeKind::Inside);
        }
        ui.painter().text(c.center(), egui::Align2::CENTER_CENTER, t, if on { bold(size) } else { egui::FontId::proportional(size) }, if on || resp.hovered() { l.ink } else { l.muted });
    }
}

impl App {
    /// The raised surface that panels sit on.
    fn surface(&self) -> egui::Frame {
        let l = look(self.settings.dark);
        egui::Frame::new().fill(l.surface).corner_radius(14).stroke(Stroke::new(1.0_f32, l.line)).shadow(l.shadow)
    }
    fn gutter(&self, left: i8, right: i8, top: i8, bottom: i8) -> egui::Frame {
        egui::Frame::new().fill(look(self.settings.dark).canvas).inner_margin(egui::Margin { left, right, top, bottom })
    }
    fn glyph(&mut self, ui: &egui::Ui, name: &str, r: Rect, c: Color32) {
        let prim = [scene::Prim::Glyph { rect: r, name: name.into(), color: Rgb(c.r(), c.g(), c.b()) }];
        canvas::paint(ui.painter(), &prim, Pos2::ZERO, Pos2::ZERO, 1.0, &mut self.tex, &self.packs);
    }
    /// A square button with an icon.
    fn tool(&mut self, ui: &mut egui::Ui, name: &str, hint: &str, on: bool) -> bool {
        let l = look(self.settings.dark);
        let (r, resp) = ui.allocate_exact_size(vec2(30.0, 30.0), if on { Sense::click() } else { Sense::hover() });
        if on && resp.hovered() {
            ui.painter().rect_filled(r, 8.0, l.field);
        }
        let c = if !on { l.muted.lerp_to_gamma(l.surface, 0.55) } else if resp.hovered() { l.ink } else { l.muted };
        self.glyph(ui, name, Rect::from_center_size(r.center(), vec2(17.0, 17.0)), c);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, on, hint));
        resp.on_hover_text(hint).clicked()
    }
    /// A button with an icon and a label.
    fn labelled(&mut self, ui: &mut egui::Ui, name: &str, text: &str, hint: &str, solid: bool) -> egui::Response {
        let l = look(self.settings.dark);
        let w = scene::text_width(text, 13.0, true) + 46.0;
        let (r, resp) = ui.allocate_exact_size(vec2(w, 32.0), Sense::click());
        let (bg, fg) = match (solid, resp.hovered()) {
            (true, h) => (if h { ACCENT.lerp_to_gamma(Color32::BLACK, 0.12) } else { ACCENT }, Color32::WHITE),
            (false, h) => (if h { l.hover } else { l.field }, l.ink),
        };
        ui.painter().rect_filled(r, 9.0, bg);
        self.glyph(ui, name, Rect::from_center_size(pos2(r.left() + 20.0, r.center().y), vec2(16.0, 16.0)), fg);
        ui.painter().text(pos2(r.left() + 34.0, r.center().y), egui::Align2::LEFT_CENTER, text, bold(13.0), fg);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
        if hint.is_empty() { resp } else { resp.on_hover_text(hint) }
    }

    /// A full-width action with an icon, for the assistant.
    fn wide(&mut self, ui: &mut egui::Ui, name: &str, text: &str, hint: &str) -> egui::Response {
        let l = look(self.settings.dark);
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
        let on = ui.is_enabled();
        ui.painter().rect(r, 10.0, if on { l.tint } else { l.field }, Stroke::new(1.2_f32, if on && resp.hovered() { l.accent } else { Color32::TRANSPARENT }), StrokeKind::Inside);
        let ink = if on { l.ink } else { l.muted };
        self.glyph(ui, name, Rect::from_center_size(pos2(r.left() + 21.0, r.center().y), vec2(17.0, 17.0)), if on { l.accent } else { l.muted });
        ui.painter().text(pos2(r.left() + 38.0, r.center().y), egui::Align2::LEFT_CENTER, text, bold(13.0), ink);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, on, text));
        resp.on_hover_text(hint)
    }

    /// Collect results from background threads.
    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some(r) = self.chat_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.chat_rx = None;
            match r {
                Ok(t) => {
                    let (prose, mut ops, notes) = llm::extract(&t);
                    // Remarks do not edit anything, so they show straight away; edits wait for approval.
                    if ops.iter().any(|o| matches!(o, ops::Op::Finding { .. })) {
                        let no = self.chat_page;
                        self.findings.retain(|f| f.0 != no);
                        for o in &ops {
                            if let ops::Op::Finding { id, level, title, detail } = o {
                                self.findings.push((no, crate::checks::Issue { level: *level, node: id.clone(), title: title.clone(), detail: detail.clone() }));
                            }
                        }
                        ops.retain(|o| !matches!(o, ops::Op::Finding { .. }));
                        self.checked = None;
                    }
                    let proposal = if ops.is_empty() { Proposal::None } else { Proposal::Pending(ops) };
                    self.chat.push(ChatItem { page: self.chat_page, msg: Msg { user: false, text: if prose.is_empty() { "Here is what I would change.".into() } else { prose } }, proposal, notes });
                }
                Err(e) => self.chat.push(ChatItem { page: self.chat_page, msg: Msg { user: false, text: String::new() }, proposal: Proposal::None, notes: vec![e] }),
            }
        }
        if let Some(r) = self.models_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.models_rx = None;
            match r {
                Ok(m) => {
                    if self.settings.endpoint().model.is_empty() {
                        self.settings.endpoint_mut().model = m[0].clone();
                    }
                    self.settings_note = Some((format!("Connected. {} available.", count(m.len(), "model")), false));
                    self.models = m;
                }
                Err(e) => self.settings_note = Some((e, true)),
            }
        }
        if let Some(r) = self.cloud.accounts_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.cloud.accounts_rx = None;
            match r {
                Ok(a) => {
                    if self.cloud.account.is_empty() {
                        self.cloud.account = a[0].0.clone();
                    }
                    self.cloud.accounts = a;
                    self.cloud.error = None;
                }
                Err(e) => self.cloud.error = Some(e),
            }
        }
        if let Some(r) = self.cloud.azure_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.cloud.azure_rx = None;
            // Bring the app back in front of the browser.
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            match r {
                Ok(s) => {
                    self.cloud.error = s.subscriptions.is_empty().then(|| "Signed in, but this account has no Azure subscriptions it can read. Ask for the Reader role, or sign in with another account.".to_string());
                    self.cloud.account = s.subscriptions.first().map(|x| x.id.clone()).unwrap_or_default();
                    self.cloud.azure = Some(std::sync::Arc::new(s));
                }
                Err(e) => self.cloud.error = Some(e),
            }
        }
        if let Some(r) = self.cloud.groups_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.cloud.groups_rx = None;
            self.cloud.groups = Some(r);
        }
        // Load the resource groups whenever another subscription is chosen.
        if let Some(az) = self.cloud.azure.clone().filter(|_| self.cloud.cloud == Cloud::Azure && !self.cloud.account.is_empty() && self.cloud.groups_for != self.cloud.account) {
            self.cloud.groups_for = self.cloud.account.clone();
            (self.cloud.groups, self.cloud.group, self.cloud.group_filter) = (None, String::new(), String::new());
            let (tx, rx) = channel();
            self.cloud.groups_rx = Some(rx);
            let (sub, ctx) = (self.cloud.account.clone(), ctx.clone());
            std::thread::spawn(move || {
                let _ = tx.send(az.resource_groups(&sub));
                ctx.request_repaint();
            });
        }
        if let Some(r) = self.cloud.aws_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.cloud.aws_rx = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            match r {
                Ok(s) => {
                    if self.cloud.aws_by_key {
                        let keep = self.cloud.remember.then_some(&self.cloud.aws_keys);
                        self.cloud.error = settings::save_login("aws-key", keep).err();
                    } else if s.roles.is_empty() {
                        self.cloud.error = Some("Signed in, but no AWS accounts are assigned to you. Ask your AWS administrator.".into());
                    }
                    self.cloud.aws_role = s.suggested();
                    self.cloud.aws = Some(std::sync::Arc::new(s));
                }
                Err(e) => self.cloud.error = Some(e),
            }
            // Typed secrets do not stay on the form.
            self.cloud.aws_keys = Default::default();
        }
        if let Some(r) = self.cloud.host_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.cloud.host_rx = None;
            match r {
                Ok(s) => {
                    let slot = if s.panel == Panel::Cpanel { "cpanel" } else { "plesk" };
                    let keep = self.cloud.remember.then_some(&self.cloud.host_login);
                    self.cloud.error = settings::save_login(slot, keep).err();
                    self.cloud.host = Some(std::sync::Arc::new(s));
                    self.cloud.host_login.secret.clear();
                }
                Err(e) => self.cloud.error = Some(e),
            }
        }
        let mut done = None;
        if let Some(rx) = &self.cloud.rx {
            while let Ok(m) = rx.try_recv() {
                match m {
                    ScanMsg::Step(s) => self.cloud.step = s,
                    ScanMsg::Done(r) => done = Some(*r),
                }
            }
        }
        if let Some(r) = done {
            self.cloud.rx = None;
            match r {
                Ok(inv) => {
                    if self.cloud.compare {
                        self.cloud.inventory = Some(inv);
                        self.recompare();
                        if let Some(q) = self.cloud.ask.take() {
                            self.tab = Tab::Assistant;
                            self.chat_input = q;
                            self.send_chat(ctx);
                        }
                    } else {
                        let name = format!("{} {}", inv.account, self.cloud.scanned).trim().to_string();
                        let page = cloud::to_page(&inv, &name, self.cloud.hide_idle);
                        let n = page.nodes.len();
                        self.add_page(page);
                        self.cloud.inventory = Some(inv);
                        self.recompare();
                        self.say(format!("Imported {n} resources."));
                    }
                }
                Err(e) => {
                    self.cloud.error = Some(e);
                    self.cloud.ask = None;
                    self.tab = Tab::Cloud;
                }
            }
        }
        if let Some(r) = self.icons_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.icons_rx = None;
            match r {
                Ok(p) => {
                    self.import_icons_from(&p);
                    let _ = std::fs::remove_file(p);
                }
                Err(e) => self.fail(e),
            }
        }
        if self.chat_rx.is_some() || self.models_rx.is_some() || self.cloud.rx.is_some() || self.cloud.accounts_rx.is_some() || self.icons_rx.is_some() || self.cloud.azure_rx.is_some() || self.cloud.aws_rx.is_some() || self.cloud.host_rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
    }

    fn recompare(&mut self) {
        let Some(inv) = &self.cloud.inventory else { return };
        let r = cloud::compare(self.page(), inv, self.cloud.cloud);
        self.drift_mark.clear();
        let shell = |id: &String| self.page().node(id).is_some_and(|n| matches!(n.kind.as_str(), "aws.region" | "aws.az" | "azure.subscription"));
        let ok: Vec<String> = r.matched.keys().filter(|k| !shell(k)).cloned().collect();
        self.drift_mark.extend(ok.into_iter().map(|k| (k, (GREEN, '✓'))));
        for u in &r.unchecked {
            self.drift_mark.insert(u.clone(), (Color32::from_rgb(120, 131, 148), '?'));
        }
        for d in &r.drift {
            match d {
                Drift::Missing { node } => {
                    self.drift_mark.insert(node.clone(), (RED, '×'));
                }
                Drift::Changed { node, .. } | Drift::Moved { node, .. } => {
                    self.drift_mark.insert(node.clone(), (AMBER, '!'));
                }
                Drift::Extra { .. } => {}
            }
        }
        self.cloud.report = Some(r);
    }

    pub fn menu_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("menu").show_separator_line(false).frame(self.gutter(10, 10, 10, 5)).show(ctx, |ui| {
            self.surface().inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| egui::MenuBar::new().ui(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.spacing_mut().button_padding.x = 9.0;
                let (r, _) = ui.allocate_exact_size(vec2(28.0, 32.0), Sense::hover());
                self.glyph(ui, "logo", Rect::from_center_size(r.center(), vec2(26.0, 26.0)), Color32::WHITE);
                ui.add_space(6.0);
                ui.menu_button("File", |ui| {
                    ui.set_min_width(230.0);
                    if ui.add(egui::Button::new("New").shortcut_text("Ctrl+N")).clicked() {
                        self.guarded(After::New);
                    }
                    if ui.button("New from template…").clicked() {
                        self.open_templates();
                    }
                    if ui.add(egui::Button::new("Open…").shortcut_text("Ctrl+O")).on_hover_text("InfraLoom, draw.io and diagram-as-code files").clicked() {
                        self.guarded(After::Open(None));
                    }
                    if !self.settings.recent.is_empty() {
                        ui.menu_button("Open recent", |ui| {
                            for r in self.settings.recent.clone() {
                                let p = std::path::PathBuf::from(&r);
                                if ui.button(p.file_name().unwrap_or_default().to_string_lossy()).on_hover_text(&r).clicked() {
                                    self.guarded(After::Open(Some(p)));
                                }
                            }
                        });
                    }
                    ui.separator();
                    if ui.add(egui::Button::new("Save").shortcut_text("Ctrl+S")).clicked() {
                        self.save(false);
                    }
                    if ui.add(egui::Button::new("Save as…").shortcut_text("Ctrl+Shift+S")).clicked() {
                        self.save(true);
                    }
                    ui.menu_button("Export page", |ui| {
                        for (l, k) in [("PNG image", "png"), ("PNG, transparent background", "png-clear"), ("SVG image", "svg"), ("Mermaid text", "mmd"), ("Terraform starting point", "tf"), ("Diagram as code", "txt"), ("draw.io file (all pages)", "drawio")] {
                            if ui.button(l).clicked() {
                                self.export(k);
                            }
                        }
                    });
                    ui.separator();
                    if ui.button("Settings…").clicked() {
                        self.dialog = Dialog::Settings;
                    }
                    if ui.button("Quit").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                ui.menu_button("Edit", |ui| {
                    ui.set_min_width(200.0);
                    if ui.add_enabled(self.history.can_undo(), egui::Button::new("Undo").shortcut_text("Ctrl+Z")).clicked() {
                        self.undo();
                    }
                    if ui.add_enabled(self.history.can_redo(), egui::Button::new("Redo").shortcut_text("Ctrl+Y")).clicked() {
                        self.redo();
                    }
                    ui.separator();
                    let some = !self.sel.is_empty();
                    if ui.add_enabled(some, egui::Button::new("Duplicate").shortcut_text("Ctrl+D")).clicked() {
                        self.duplicate();
                    }
                    if ui.add_enabled(some || !self.sel_edges.is_empty(), egui::Button::new("Delete").shortcut_text("Del")).clicked() {
                        self.delete_selection();
                    }
                    if ui.add(egui::Button::new("Select all").shortcut_text("Ctrl+A")).clicked() {
                        self.sel = self.page().nodes.iter().map(|n| n.id.clone()).collect();
                    }
                });
                ui.menu_button("Arrange", |ui| {
                    ui.set_min_width(230.0);
                    if ui.add(egui::Button::new("Auto-layout, left to right").shortcut_text("Ctrl+L")).clicked() {
                        self.arrange(Direction::Right);
                    }
                    if ui.add(egui::Button::new("Auto-layout, top to bottom").shortcut_text("Ctrl+Shift+L")).clicked() {
                        self.arrange(Direction::Down);
                    }
                    ui.separator();
                    ui.add_enabled_ui(self.sel.len() > 1, |ui| {
                        for (l, k) in [("Align left", "left"), ("Align centers", "center"), ("Align right", "right"), ("Align top", "top"), ("Align middles", "middle"), ("Align bottom", "bottom"), ("Distribute horizontally", "h"), ("Distribute vertically", "v")] {
                            if ui.button(l).clicked() {
                                self.align(k);
                            }
                        }
                    });
                    ui.separator();
                    ui.add_enabled_ui(!self.sel.is_empty(), |ui| self.wrap_menu(ui));
                });
                ui.menu_button("View", |ui| {
                    if ui.add(egui::Button::new("Fit to window").shortcut_text("Ctrl+0")).clicked() {
                        self.fit_next = true;
                    }
                    if ui.button("Actual size").clicked() {
                        let c = self.area.center();
                        let k = 1.0 / self.view.zoom;
                        self.view.zoom_at(self.area, c, k);
                    }
                    ui.separator();
                    let mut ch = tick(ui, &mut self.settings.grid, "Grid").changed();
                    ch |= tick(ui, &mut self.settings.snap, "Snap and guides").changed();
                    ch |= tick(ui, &mut self.settings.minimap, "Minimap").changed();
                    if tick(ui, &mut self.settings.dark, "Dark theme").changed() {
                        crate::app::apply_style(ctx, self.settings.dark);
                        ch = true;
                    }
                    if ch {
                        self.settings.save();
                    }
                });
                ui.menu_button("Icons", |ui| {
                    ui.set_min_width(300.0);
                    let busy = self.icons_rx.is_some();
                    ui.label(RichText::new("Official AWS and Kubernetes icons are built in.\nAzure icons come from Microsoft once you accept its terms.").small().weak());
                    ui.add_enabled_ui(!busy, |ui| {
                        if ui.button("Download the latest AWS icons").on_hover_text("From aws.amazon.com/architecture/icons").clicked() {
                            self.update_icons(Cloud::Aws, ctx);
                        }
                        if ui.button("Accept Microsoft's terms and download the Azure icons").on_hover_text("From learn.microsoft.com. Downloading accepts Microsoft's icon terms: use them only in diagrams, training material and documentation.").clicked() {
                            self.update_icons(Cloud::Azure, ctx);
                        }
                    });
                    ui.separator();
                    if ui.button("Import an icon pack (.zip)…").clicked() {
                        self.import_icons(false);
                    }
                    if ui.button("Import a folder of SVG icons…").clicked() {
                        self.import_icons(true);
                    }
                    ui.separator();
                    ui.hyperlink_to("AWS icon page", icons::AWS_ICONS_URL);
                    ui.hyperlink_to("Azure icon page and terms", icons::AZURE_ICONS_URL);
                    ui.hyperlink_to("Google Cloud icon page", icons::GCP_ICONS_URL);
                });
                ui.menu_button("Help", |ui| {
                    if ui.button("Mouse and keyboard").clicked() {
                        self.dialog = Dialog::Shortcuts;
                    }
                    if ui.button("About and icon licences").clicked() {
                        self.dialog = Dialog::About;
                    }
                });
                if self.icons_rx.is_some() {
                    ui.spinner();
                    ui.label("Downloading icons");
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let ex = self.labelled(ui, "upload", "Export", "", true);
                    egui::Popup::menu(&ex).show(|ui| {
                        ui.set_min_width(150.0);
                        for (l, k) in [("PNG", "png"), ("SVG", "svg"), ("draw.io", "drawio"), ("Mermaid", "mmd"), ("Terraform", "tf")] {
                            if ui.button(l).clicked() {
                                self.export(k);
                            }
                        }
                    });
                    if self.labelled(ui, "wand-sparkles", "Auto-layout", "Arrange everything, left to right (Ctrl+L)", false).clicked() {
                        self.arrange(Direction::Right);
                    }
                    if self.labelled(ui, "layout-template", "Templates", "", false).clicked() {
                        self.open_templates();
                    }
                    ui.add_space(4.0);
                    let dark = self.settings.dark;
                    if self.tool(ui, if dark { "sun" } else { "moon" }, if dark { "Light theme" } else { "Dark theme" }, true) {
                        self.settings.dark = !dark;
                        crate::app::apply_style(ctx, !dark);
                        self.settings.save();
                    }
                    if self.tool(ui, "redo-2", "Redo (Ctrl+Y)", self.history.can_redo()) {
                        self.redo();
                    }
                    if self.tool(ui, "undo-2", "Undo (Ctrl+Z)", self.history.can_undo()) {
                        self.undo();
                    }
                });
            }));
        });
    }

    fn wrap_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Wrap selection in", |ui| {
            for k in ["shape.group", "aws.vpc", "aws.az", "aws.public_subnet", "aws.private_subnet", "aws.region", "azure.resource_group", "azure.vnet", "azure.subnet", "azure.subscription", "gcp.vpc", "k8s.namespace", "net.zone", "c4.boundary"] {
                if ui.button(format!("{}{}", if k.starts_with("azure") { "Azure " } else if k.starts_with("aws") { "AWS " } else { "" }, catalog::name_of(k))).clicked() {
                    self.group(k);
                }
            }
        });
    }

    fn update_icons(&mut self, c: Cloud, ctx: &egui::Context) {
        let (tx, rx) = channel();
        self.icons_rx = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(download_icons(c));
            ctx.request_repaint();
        });
    }

    pub fn status_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status").show_separator_line(false).frame(self.gutter(10, 10, 5, 10)).show(ctx, |ui| {
            self.surface().inner_margin(egui::Margin::symmetric(8, 5)).show(ui, |ui| ui.horizontal(|ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.x = 4.0;
                let mut act: Option<(&str, usize)> = None;
                for i in 0..self.doc.pages.len() {
                    let r = ui.selectable_label(i == self.page_no, &self.doc.pages[i].name);
                    if r.clicked() {
                        act = Some(("go", i));
                    }
                    r.context_menu(|ui| {
                        ui.label("Page name");
                        if ui.add(field(&mut self.doc.pages[i].name).desired_width(f32::INFINITY)).changed() {
                            self.touch();
                        }
                        if ui.button("Duplicate page").clicked() {
                            act = Some(("copy", i));
                        }
                        if ui.add_enabled(self.doc.pages.len() > 1, egui::Button::new("Delete page")).clicked() {
                            act = Some(("del", i));
                        }
                    });
                }
                if self.tool(ui, "plus", "Add a page", true) {
                    act = Some(("add", 0));
                }
                match act {
                    Some(("go", i)) if i != self.page_no => {
                        self.commit_edit();
                        self.page_no = i;
                        self.reset_view();
                        self.drift_mark.clear();
                        self.cloud.report = None;
                    }
                    Some(("copy", i)) => {
                        let mut p = self.doc.pages[i].clone();
                        p.name += " copy";
                        self.doc.pages.insert(i + 1, p);
                        self.findings.clear();
                        self.page_no = i + 1;
                        self.reset_view();
                        self.touch();
                    }
                    Some(("del", i)) => {
                        self.findings.clear();
                        self.doc.pages.remove(i);
                        self.page_no = self.page_no.min(self.doc.pages.len() - 1);
                        self.reset_view();
                        self.touch();
                    }
                    Some(("add", _)) => {
                        let n = self.doc.pages.len() + 1;
                        self.doc.pages.push(Page::new(&format!("Page {n}")));
                        self.page_no = n - 1;
                        self.reset_view();
                        self.touch();
                    }
                    _ => {}
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.tool(ui, "plus", "Zoom in", true) {
                        self.view.zoom_at(self.area, self.area.center(), 1.2);
                    }
                    if ui.add_sized([52.0, 28.0], egui::Button::new(format!("{:.0}%", self.view.zoom * 100.0)).frame_when_inactive(false)).on_hover_text("Fit to window (Ctrl+0)").clicked() {
                        self.fit_next = true;
                    }
                    if self.tool(ui, "minus", "Zoom out", true) {
                        self.view.zoom_at(self.area, self.area.center(), 1.0 / 1.2);
                    }
                    ui.add_space(8.0);
                    let (e, w) = (self.issues.iter().filter(|i| i.level == Level::Error).count(), self.issues.iter().filter(|i| i.level == Level::Warning).count());
                    let t = if e + w == 0 { RichText::new("No design problems").color(GREEN) } else { RichText::new(format!("{}, {}", count(e, "error"), count(w, "warning"))).color(if e > 0 { RED } else { AMBER }) };
                    if ui.add(egui::Label::new(t).sense(Sense::click())).on_hover_text("Open the design checks").clicked() {
                        self.tab = Tab::Checks;
                    }
                    ui.add_space(12.0);
                    ui.weak(format!("{}, {}", count(self.page().nodes.len(), "component"), count(self.page().edges.len(), "connector")));
                });
            }));
        });
    }

    // ---- component library ----

    pub fn library_panel(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("library").default_width(282.0).width_range(230.0..=440.0).show_separator_line(false).frame(self.gutter(10, 5, 5, 5)).show(ctx, |ui| {
            self.surface().inner_margin(12).show(ui, |ui| { ui.set_min_size(ui.available_size());
            let r = ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search all components").desired_width(f32::INFINITY).margin(egui::Margin { left: 32, right: 10, top: 8, bottom: 8 }));
            let muted = look(self.settings.dark).muted;
            self.glyph(ui, "search", Rect::from_center_size(pos2(r.rect.left() + 18.0, r.rect.center().y), vec2(15.0, 15.0)), muted);
            if std::mem::take(&mut self.focus_search) {
                r.request_focus();
            }
            if r.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                self.search.clear();
            }
            let q = self.search.trim().to_string();
            if q.is_empty() {
                egui::ComboBox::from_id_salt("lib").icon(chevron).width(ui.available_width()).height(420.0).selected_text(LIBRARIES.iter().find(|l| l.0 == self.library).map_or("", |l| l.1)).show_ui(ui, |ui| {
                    for (id, name) in LIBRARIES {
                        ui.selectable_value(&mut self.library, id.to_string(), *name);
                    }
                });
            }
            self.azure_icon_card(ui);
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                if q.is_empty() {
                    let lib = self.library.clone();
                    let mut cats: Vec<&str> = vec![];
                    for k in catalog::all().iter().filter(|k| k.library == lib) {
                        if !cats.contains(&k.category) {
                            cats.push(k.category);
                        }
                    }
                    for (i, c) in cats.iter().enumerate() {
                        egui::CollapsingHeader::new(strong(*c)).id_salt((&lib, c)).default_open(i < 3 || cats.len() < 5).icon(fold).show_unindented(ui, |ui| {
                            let items: Vec<(String, String)> = catalog::all().iter().filter(|k| k.library == lib && k.category == *c).map(|k| (k.id.into(), k.name.into())).collect();
                            self.tiles(ui, &items);
                        });
                    }
                    let extra = self.extras(&lib, "");
                    if !extra.is_empty() {
                        ui.add_space(6.0);
                        let total: usize = extra.values().map(Vec::len).sum();
                        egui::CollapsingHeader::new(strong(format!("All other official icons ({total})"))).id_salt((&lib, "extra")).icon(fold).show(ui, |ui| {
                            for (c, items) in extra {
                                egui::CollapsingHeader::new(format!("{c} ({})", items.len())).id_salt((&lib, "x", &c)).icon(fold).show_unindented(ui, |ui| self.tiles(ui, &items));
                            }
                        });
                    }
                } else {
                    let mut n = 0;
                    for (lib, name) in LIBRARIES {
                        let mut items: Vec<(String, String)> = catalog::all().iter().filter(|k| k.library == *lib && catalog::matches(k, &q)).map(|k| (k.id.into(), k.name.into())).collect();
                        items.extend(self.extras(lib, &q).into_values().flatten().take(30));
                        if !items.is_empty() {
                            n += items.len();
                            ui.label(strong(*name));
                            self.tiles(ui, &items);
                            ui.add_space(4.0);
                        }
                    }
                    let known: Vec<String> = self.packs.icons.keys().map(|k| k[5..].split('/').next().unwrap_or("").to_string()).collect::<HashSet<_>>().into_iter().filter(|l| !LIBRARIES.iter().any(|x| x.0 == l)).collect();
                    for lib in known {
                        let items: Vec<(String, String)> = self.extras(&lib, &q).into_values().flatten().take(60).collect();
                        if !items.is_empty() {
                            n += items.len();
                            ui.label(strong(&lib));
                            self.tiles(ui, &items);
                        }
                    }
                    if n == 0 {
                        ui.weak("Nothing matches. Try a service name such as “gateway”, or import more icons from the Icons menu.");
                    }
                }
            });
            });
        });
    }

    /// Offers Microsoft's icons while an Azure component is in play and they are not installed yet.
    fn azure_icon_card(&mut self, ui: &mut egui::Ui) {
        let wanted = self.library == "azure" || self.search.to_lowercase().contains("azure") || self.page().nodes.iter().any(|n| n.kind.starts_with("azure."));
        if !wanted || self.packs.has("azure") {
            return;
        }
        let tint = look(self.settings.dark).tint;
        egui::Frame::new().fill(tint).corner_radius(12).inner_margin(12).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(strong("Get the official Azure icons"));
            ui.label("Microsoft offers them for architecture diagrams, training material and documentation only.");
            ui.hyperlink_to("Read Microsoft's terms", icons::AZURE_ICONS_URL);
            if self.icons_rx.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Downloading");
                });
            } else if ui.add(primary("Accept and download")).clicked() {
                let ctx = ui.ctx().clone();
                self.update_icons(Cloud::Azure, &ctx);
            }
        });
    }

    /// Vendor icons that no catalogue component uses, by category.
    fn extras(&self, lib: &str, q: &str) -> BTreeMap<String, Vec<(String, String)>> {
        let used: HashSet<&String> = self.packs.matched.values().collect();
        let prefix = format!("pack:{lib}/");
        let words: Vec<String> = q.to_lowercase().split_whitespace().map(String::from).collect();
        let mut m: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for (k, i) in self.packs.icons.range(prefix.clone()..).take_while(|(k, _)| k.starts_with(&prefix)) {
            let name = i.name.to_lowercase();
            if !used.contains(k) && words.iter().all(|w| name.contains(w)) {
                m.entry(i.category.clone()).or_default().push((k.clone(), i.name.clone()));
            }
        }
        m
    }

    fn tiles(&mut self, ui: &mut egui::Ui, items: &[(String, String)]) {
        let w = ui.available_width();
        let cols = (w / 76.0).floor().max(2.0) as usize;
        let cell = vec2(w / cols as f32, 80.0);
        let theme = self.theme();
        for row in items.chunks(cols) {
            let (r, _) = ui.allocate_exact_size(vec2(w, cell.y), Sense::hover());
            if !ui.is_rect_visible(r) {
                continue;
            }
            for (i, (kind, name)) in row.iter().enumerate() {
                let c = Rect::from_min_size(r.min + vec2(i as f32 * cell.x, 0.0), cell).shrink(2.0);
                let resp = ui.interact(c, ui.id().with(("tile", kind)), Sense::click_and_drag());
                if resp.hovered() {
                    ui.painter().rect_filled(c, 10.0, look(self.settings.dark).field);
                }
                let shape = catalog::shape_of(kind);
                let s = if shape == Shape::Icon { vec2(36.0, 36.0) } else { vec2(46.0, 33.0) };
                let mut b = scene::Builder { theme, packs: &self.packs, out: vec![] };
                b.preview(kind, Rect::from_center_size(pos2(c.center().x, c.top() + 26.0), s));
                let prims = b.out;
                let p = ui.painter_at(c);
                canvas::paint(&p, &prims, Pos2::ZERO, Pos2::ZERO, 1.0, &mut self.tex, &self.packs);
                let lines = scene::wrap(name, 10.5, false, c.width() - 2.0, 2);
                for (j, l) in lines.iter().enumerate() {
                    p.text(pos2(c.center().x, c.top() + 53.5 + j as f32 * 12.0), egui::Align2::CENTER_CENTER, l, egui::FontId::proportional(10.5), theme.fg);
                }
                if resp.drag_started() {
                    self.new_kind = Some(kind.clone());
                }
                if resp.double_clicked() {
                    // Next to the last selection if there is one, else the middle of the view.
                    let near = self.sel.iter().next().and_then(|s| self.page().node(s)).map(|n| n.rect().center() + vec2(n.w.min(200.0) / 2.0 + 100.0, 0.0));
                    let at = near.unwrap_or_else(|| self.view.to_page(self.area, self.area.center()));
                    let id = self.add_node(kind, at, None);
                    self.select_only(&id);
                }
                resp.on_hover_text(format!("{name}\nDrag onto the canvas, or double-click"));
            }
        }
    }

    // ---- side tabs ----

    pub fn side_panel(&mut self, ctx: &egui::Context) {
        egui::SidePanel::right("side").default_width(362.0).width_range(320.0..=640.0).show_separator_line(false).frame(self.gutter(5, 10, 5, 5)).show(ctx, |ui| {
            self.surface().inner_margin(12).show(ui, |ui| { ui.set_min_size(ui.available_size());
            segmented(ui, "tabs", self.settings.dark, &mut self.tab, &[(Tab::Properties, "Properties"), (Tab::Assistant, "Assistant"), (Tab::Checks, "Checks"), (Tab::Cloud, "Cloud"), (Tab::Code, "Code")]);
            ui.add_space(4.0);
            match self.tab {
                Tab::Properties => self.properties(ui),
                Tab::Assistant => self.assistant(ui),
                Tab::Checks => self.checks_tab(ui),
                Tab::Cloud => self.cloud_tab(ui),
                Tab::Code => self.code_tab(ui),
            }
            });
        });
    }

    fn properties(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if self.sel.len() + self.sel_edges.len() > 1 {
                ui.label(strong(format!("{} items selected", self.sel.len() + self.sel_edges.len())));
                ui.horizontal_wrapped(|ui| {
                    for (l, k) in [("Left", "left"), ("Center", "center"), ("Right", "right"), ("Top", "top"), ("Middle", "middle"), ("Bottom", "bottom"), ("Spread ↔", "h"), ("Spread ↕", "v")] {
                        if ui.button(l).clicked() {
                            self.align(k);
                        }
                    }
                });
                self.wrap_menu(ui);
                if ui.button("Delete").clicked() {
                    self.delete_selection();
                }
                return;
            }
            if let Some(id) = self.sel.iter().next().cloned() {
                return self.node_props(ui, &id);
            }
            if let Some(id) = self.sel_edges.iter().next().cloned() {
                return self.edge_props(ui, &id);
            }
            ui.label(strong("Page"));
            let no = self.page_no;
            if ui.add(field(&mut self.doc.pages[no].name).desired_width(f32::INFINITY)).changed() {
                self.touch();
            }
            ui.add_space(8.0);
            ui.weak("Select a component or connector to edit it.\n\nHover a component and drag from one of its dots to connect it. Let go on empty canvas to add the next component there.\n\nPress / to add a component by name.");
        });
    }

    fn node_props(&mut self, ui: &mut egui::Ui, id: &str) {
        let no = self.page_no;
        let Some(i) = self.doc.pages[no].nodes.iter().position(|n| n.id == id) else { return };
        let mut n = self.doc.pages[no].nodes[i].clone();
        let before = n.clone();
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
            let mut b = scene::Builder { theme: self.theme(), packs: &self.packs, out: vec![] };
            b.preview(&n.kind, r);
            let prims = b.out;
            canvas::paint(ui.painter(), &prims, Pos2::ZERO, Pos2::ZERO, 1.0, &mut self.tex, &self.packs);
            ui.vertical(|ui| {
                ui.label(strong(catalog::name_of(&n.kind)));
                ui.label(RichText::new(format!("{}   id: {}", catalog::get(&n.kind).map_or("Icon", |k| k.category), n.id)).small().weak());
            });
        });
        ui.label("Name");
        ui.add(egui::TextEdit::multiline(&mut n.label).margin(egui::Margin::symmetric(10, 6)).desired_rows(1).desired_width(f32::INFINITY));
        let vector = catalog::shape_of(&n.kind) == Shape::Vector;
        if vector {
            ui.label(match n.kind.as_str() {
                "er.entity" => "Columns (start keys with PK, FK or UK)",
                "uml.class" | "uml.interface" | "uml.enum" => "Members (--- draws a divider)",
                _ => "Details",
            });
            ui.add(egui::TextEdit::multiline(&mut n.body).margin(egui::Margin::symmetric(10, 6)).desired_rows(3).desired_width(f32::INFINITY));
            if n.body != before.body {
                if let Some(h) = crate::layout::table_height(&n.kind, &n.body) {
                    n.h = n.h.max(h);
                }
            }
        }
        ui.add_space(6.0);
        ui.label(strong("Settings"));
        let mut keys: Vec<String> = catalog::get(&n.kind).map(|k| k.props.iter().map(|p| p.to_string()).collect()).unwrap_or_default();
        if n.kind.starts_with("c4.") {
            keys.push("technology".into());
        }
        for k in n.props.keys() {
            if !keys.contains(k) {
                keys.push(k.clone());
            }
        }
        let mut drop = None;
        egui::Grid::new("props").num_columns(2).spacing(vec2(8.0, 5.0)).show(ui, |ui| {
            for k in &keys {
                let mut v = n.props.get(k).cloned().unwrap_or_default();
                let l = ui.label(k.replace('_', " "));
                l.context_menu(|ui| {
                    if ui.button("Remove").clicked() {
                        drop = Some(k.clone());
                    }
                });
                if ui.add(field(&mut v).desired_width(ui.available_width().max(150.0)).hint_text("not set")).changed() {
                    if v.is_empty() {
                        n.props.remove(k);
                    } else {
                        n.props.insert(k.clone(), v);
                    }
                }
                ui.end_row();
            }
        });
        if let Some(k) = drop {
            n.props.remove(&k);
        }
        ui.horizontal(|ui| {
            let mem = ui.id().with("newprop");
            let mut s: String = ui.data(|d| d.get_temp(mem)).unwrap_or_default();
            let r = ui.add(field(&mut s).hint_text("Add a setting, e.g. owner").desired_width(170.0));
            let go = ui.button("Add").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
            let key = s.split_whitespace().collect::<Vec<_>>().join("_").replace(['=', '"', '{', '}', '#'], "").to_lowercase();
            if go && !key.is_empty() {
                n.props.entry(key).or_insert_with(|| "-".into());
                s.clear();
            }
            ui.data_mut(|d| d.insert_temp(mem, s));
        });
        ui.add_space(6.0);
        ui.label(strong("Appearance"));
        egui::Grid::new("style").num_columns(2).show(ui, |ui| {
            color_row(ui, "Fill", &mut n.style.fill, Rgb(255, 244, 214));
            color_row(ui, "Outline", &mut n.style.stroke, Rgb(13, 114, 133));
            color_row(ui, "Text", &mut n.style.text, Rgb(24, 33, 47));
            ui.label("Text size");
            let mut f = n.style.font.unwrap_or(if n.is_box() || vector { 13.0 } else { 12.0 });
            if ui.add(egui::DragValue::new(&mut f).range(8.0..=72.0).speed(0.2)).changed() {
                n.style.font = Some(f);
            }
            ui.end_row();
            ui.label("Position");
            ui.horizontal(|ui| {
                let (mut x, mut y) = (n.x, n.y);
                if ui.add(egui::DragValue::new(&mut x)).changed() | ui.add(egui::DragValue::new(&mut y)).changed() {
                    let d = vec2(x - n.x, y - n.y);
                    self.doc.pages[no].translate(&self.sel.clone(), d);
                    (n.x, n.y) = (x, y);
                    self.touch();
                }
            });
            ui.end_row();
            if vector || n.is_box() {
                ui.label("Size");
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut n.w).range(16.0..=20000.0));
                    ui.add(egui::DragValue::new(&mut n.h).range(16.0..=20000.0));
                });
                ui.end_row();
            }
        });
        if vector || n.is_box() {
            tick(ui, &mut n.style.dashed, "Dashed outline");
        }
        tick(ui, &mut n.locked, "Lock position");
        if n.is_box() && ui.button(if n.collapsed { "Expand" } else { "Collapse to a single tile" }).clicked() {
            n.collapsed = !n.collapsed;
        }
        if let Some(k) = catalog::get(&n.kind) {
            ui.horizontal(|ui| {
                ui.label("Change to");
                egui::ComboBox::from_id_salt("kind").icon(chevron).selected_text(k.name).height(320.0).show_ui(ui, |ui| {
                    for o in catalog::all().iter().filter(|o| o.library == k.library && o.shape == k.shape) {
                        if ui.selectable_label(o.id == n.kind, o.name).clicked() {
                            if n.label == k.name {
                                n.label = o.name.into();
                            }
                            n.kind = o.id.into();
                        }
                    }
                });
            });
        }
        let found: Vec<_> = self.issues.iter().filter(|x| x.node.as_deref() == Some(id)).cloned().collect();
        if !found.is_empty() {
            ui.add_space(6.0);
            ui.label(strong("Design checks"));
            for f in found {
                ui.colored_label(level_color(f.level), &f.title);
                ui.weak(&f.detail);
            }
        }
        if n != before {
            self.doc.pages[no].nodes[i] = n;
            self.touch();
        }
    }

    fn edge_props(&mut self, ui: &mut egui::Ui, id: &str) {
        let no = self.page_no;
        let Some(i) = self.doc.pages[no].edges.iter().position(|e| e.id == id) else { return };
        let mut e = self.doc.pages[no].edges[i].clone();
        let before = e.clone();
        let name = |s: &str| self.doc.pages[no].node(s).map(|n| n.label.clone()).unwrap_or_default();
        ui.label(strong(format!("{} → {}", name(&e.from), name(&e.to))));
        ui.label("Label");
        ui.add(field(&mut e.label).hint_text("e.g. HTTPS 443").desired_width(f32::INFINITY));
        egui::Grid::new("edge").num_columns(2).show(ui, |ui| {
            ui.label("Line");
            egui::ComboBox::from_id_salt("routing").icon(chevron).selected_text(format!("{:?}", e.routing)).show_ui(ui, |ui| {
                for r in [Routing::Orthogonal, Routing::Straight, Routing::Curved] {
                    ui.selectable_value(&mut e.routing, r, format!("{r:?}"));
                }
            });
            ui.end_row();
            ui.label("Ends");
            let l = |a: Arrow| match a {
                Arrow::None => "No arrow",
                Arrow::End => "Arrow",
                Arrow::Both => "Arrow at both ends",
                Arrow::Hollow => "Inheritance (UML)",
                Arrow::Diamond => "Composition (UML)",
                Arrow::Many => "One to many (ER)",
            };
            egui::ComboBox::from_id_salt("arrow").icon(chevron).selected_text(l(e.arrow)).show_ui(ui, |ui| {
                for a in [Arrow::End, Arrow::Both, Arrow::None, Arrow::Hollow, Arrow::Diamond, Arrow::Many] {
                    ui.selectable_value(&mut e.arrow, a, l(a));
                }
            });
            ui.end_row();
            color_row(ui, "Color", &mut e.style.stroke, Rgb(13, 114, 133));
            ui.label("Thickness");
            let mut w = e.style.width.unwrap_or(1.6);
            if ui.add(egui::Slider::new(&mut w, 0.5..=8.0)).changed() {
                e.style.width = Some(w);
            }
            ui.end_row();
        });
        tick(ui, &mut e.style.dashed, "Dashed");
        ui.horizontal(|ui| {
            if ui.button("Reverse").clicked() {
                std::mem::swap(&mut e.from, &mut e.to);
                e.waypoints.reverse();
            }
            if ui.add_enabled(!e.waypoints.is_empty(), egui::Button::new("Reset path")).clicked() {
                e.waypoints.clear();
            }
        });
        let seq = self.doc.pages[no].node(&e.from).is_some_and(|n| n.kind == "uml.lifeline");
        if seq {
            ui.horizontal(|ui| {
                let edges = &mut self.doc.pages[no].edges;
                if ui.add_enabled(i > 0, egui::Button::new("Move earlier")).clicked() {
                    edges.swap(i, i - 1);
                    self.touch();
                } else if ui.add_enabled(i + 1 < edges.len(), egui::Button::new("Move later")).clicked() {
                    edges.swap(i, i + 1);
                    self.touch();
                }
            });
        } else {
            ui.weak("Drag the dot on the line to bend it.");
        }
        if e != before {
            if let Some(slot) = self.doc.pages[no].edge_mut(id) {
                *slot = e;
            }
            self.touch();
        }
    }

    fn checks_tab(&mut self, ui: &mut egui::Ui) {
        ui.weak("Checked as you draw: addressing, exposure, resilience and tidiness. Nothing leaves your computer.");
        ui.add_space(4.0);
        let mut go = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if self.issues.is_empty() {
                ui.colored_label(GREEN, "No problems found on this page.");
            }
            for i in &self.issues {
                let r = card(ui, level_color(i.level), |ui| {
                    ui.label(strong(&i.title));
                    ui.label(RichText::new(&i.detail).weak());
                });
                if r.clicked() {
                    go = i.node.clone();
                }
            }
            if self.findings.iter().any(|f| f.0 == self.page_no) && ui.button("Clear the assistant's findings").clicked() {
                let no = self.page_no;
                self.findings.retain(|f| f.0 != no);
                self.checked = None;
            }
            if !self.issues.is_empty() && ui.button("Ask the assistant to fix these").clicked() {
                self.chat_input = "Propose changes that fix the errors and warnings from the design checks.".into();
                self.tab = Tab::Assistant;
            }
        });
        if let Some(n) = go {
            self.reveal(&n);
        }
    }

    // ---- assistant ----

    fn has_key(&mut self, p: Provider) -> bool {
        *self.key_known.entry(p as usize).or_insert_with(|| settings::api_key(p).is_some())
    }

    fn send_chat(&mut self, ctx: &egui::Context) {
        let text = self.chat_input.trim().to_string();
        if text.is_empty() || self.chat_rx.is_some() {
            return;
        }
        self.chat_input.clear();
        self.chat_page = self.page_no;
        self.chat.push(ChatItem { page: self.chat_page, msg: Msg { user: true, text }, proposal: Proposal::None, notes: vec![] });
        let mut msgs: Vec<Msg> = vec![];
        for c in &self.chat {
            if c.msg.text.is_empty() {
                // A failed turn: drop the question that caused it.
                msgs.pop();
                continue;
            }
            let mut m = c.msg.clone();
            if let Proposal::Done(s) = c.proposal {
                m.text += &format!("\n[The user {s} the proposed changes.]");
            }
            msgs.push(m);
        }
        let from = msgs.len().saturating_sub(16);
        let mut msgs = msgs[from..].to_vec();
        while msgs.first().is_some_and(|m| !m.user) {
            msgs.remove(0);
        }
        let sel: HashSet<String> = self.sel.union(&self.sel_edges).cloned().collect();
        let system = {
            let live = self.cloud.inventory.as_ref().map(|inv| cloud::describe_live(inv, &cloud::compare(self.page(), inv, self.cloud.cloud), self.settings.share_props));
            llm::system_prompt(self.page(), &sel, &self.issues, self.settings.share_props, live.as_deref())
        };
        let (p, ep) = (self.settings.provider, self.settings.endpoint().clone());
        let (tx, rx) = channel();
        self.chat_rx = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(llm::chat(p, &ep, settings::api_key(p), &system, &msgs));
            ctx.request_repaint();
        });
    }

    fn assistant(&mut self, ui: &mut egui::Ui) {
        let p = self.settings.provider;
        let ready = !self.settings.endpoint().model.trim().is_empty() && (!p.needs_key() || self.has_key(p));
        ui.horizontal(|ui| {
            let m = self.settings.endpoint().model.clone();
            ui.label(RichText::new(if ready { format!("{}: {m}", p.label()) } else { format!("{} is not set up", p.label()) }).weak());
            if ui.button("Change").clicked() {
                self.dialog = Dialog::Settings;
            }
            if !self.chat.is_empty() && self.chat_rx.is_none() && ui.button("Clear").clicked() {
                self.chat.clear();
            }
        });
        egui::TopBottomPanel::bottom("chat_input").frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 8))).show_inside(ui, |ui| {
            let r = ui.add_enabled(ready, egui::TextEdit::multiline(&mut self.chat_input).margin(egui::Margin::symmetric(12, 10)).desired_rows(3).desired_width(f32::INFINITY).return_key(egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, Key::Enter)).hint_text("Ask about this page, or describe what to change"));
            let enter = r.has_focus() && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift);
            ui.horizontal(|ui| {
                if (ui.add_enabled(ready && self.chat_rx.is_none(), primary("Send")).clicked() || enter) && ready {
                    self.send_chat(ui.ctx());
                }
                if self.chat_rx.is_some() {
                    ui.spinner();
                    if ui.button("Stop").clicked() {
                        self.chat_rx = None;
                        self.chat.push(ChatItem { page: self.chat_page, msg: Msg { user: false, text: String::new() }, proposal: Proposal::None, notes: vec!["Stopped.".into()] });
                    }
                } else {
                    ui.label(RichText::new(if p == Provider::Ollama { "Sent to your Ollama server only." } else { if self.cloud.inventory.is_some() { "This page and the scanned resource names are sent to the provider." } else { "This page's contents are sent to the provider." } }).small().weak());
                }
            });
        });
        egui::ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
            if self.chat.is_empty() {
                if !ready {
                    ui.add_space(8.0);
                    ui.label("Talk to your diagram with a local Ollama model, Claude, OpenAI, or any OpenAI-compatible server.");
                    if ui.add(primary("Set up a model")).clicked() {
                        self.dialog = Dialog::Settings;
                    }
                    return;
                }
                ui.weak("Changes are shown for you to approve before anything is edited.");
                ui.add_space(2.0);
                self.live_buttons(ui);
                ui.add_space(4.0);
                for s in ["Explain this architecture to a new team member", "What are the single points of failure?", "Review this for security problems and propose fixes", "Trace a request from the user to the database", "Draw a three-tier web app on Azure with a hub-spoke network"] {
                    if ui.add(egui::Button::new(s).wrap()).clicked() {
                        self.chat_input = s.into();
                        self.send_chat(ui.ctx());
                    }
                }
            }
            let mut act: Option<(usize, bool)> = None;
            for (i, c) in self.chat.iter().enumerate() {
                if c.msg.user {
                    let f = ui.visuals().selection.bg_fill;
                    egui::Frame::new().fill(f).corner_radius(12).inner_margin(12).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(&c.msg.text).wrap());
                    });
                } else {
                    markdown(ui, &c.msg.text);
                    for n in &c.notes {
                        ui.colored_label(RED, n);
                    }
                    match &c.proposal {
                        Proposal::Pending(ops) => {
                            egui::Frame::new().stroke(Stroke::new(1.5_f32, ACCENT)).corner_radius(12).inner_margin(12).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(strong(count(ops.len(), "proposed change")));
                                // Names of things added earlier in the same proposal are resolved by applying to a copy.
                                let mut ghost = self.doc.pages[c.page.min(self.doc.pages.len() - 1)].clone();
                                for o in ops {
                                    let del = matches!(o, ops::Op::DeleteNode { .. } | ops::Op::DeleteEdge { .. });
                                    let t = RichText::new(format!("• {}", ops::describe(o, &ghost, self.cloud.inventory.as_ref())));
                                    ui.add(egui::Label::new(if del { t.color(RED) } else { t }).wrap());
                                    if let ops::Op::AddNode { id, kind, label, .. } = o {
                                        if ghost.node(id).is_none() {
                                            ghost.nodes.push(crate::model::Node::new(id, kind, label.clone(), Pos2::ZERO));
                                        }
                                    }
                                }
                                ui.horizontal(|ui| {
                                    if ui.add(primary("Apply")).clicked() {
                                        act = Some((i, true));
                                    }
                                    if ui.button("Discard").clicked() {
                                        act = Some((i, false));
                                    }
                                });
                            });
                        }
                        Proposal::Done(s) => {
                            ui.weak(format!("Changes {s}. Undo with Ctrl+Z."));
                        }
                        Proposal::None => {}
                    }
                }
                ui.add_space(6.0);
            }
            if let Some((i, yes)) = act {
                if let Proposal::Pending(ops) = std::mem::replace(&mut self.chat[i].proposal, Proposal::Done(if yes { "applied" } else { "discarded" })) {
                    if yes {
                        self.commit_edit();
                        let page = self.chat[i].page;
                        if page != self.page_no && page < self.doc.pages.len() {
                            self.page_no = page;
                            self.reset_view();
                        }
                        let blank = self.page().nodes.is_empty();
                        let inv = self.cloud.inventory.take();
                        let (touched, bad) = ops::apply_live(self.page_mut(), &ops, inv.as_ref());
                        self.cloud.inventory = inv;
                        self.recompare();
                        self.chat[i].notes.extend(bad);
                        self.clear_selection();
                        let page = self.page();
                        let (n, e): (HashSet<String>, HashSet<String>) = touched.into_iter().partition(|t| page.node(t).is_some());
                        (self.sel, self.sel_edges) = (n, e);
                        self.fit_next = blank || ops.iter().any(|o| matches!(o, ops::Op::Layout { .. }));
                        self.touch();
                    }
                }
            }
        });
    }

    // ---- cloud ----

    fn cloud_tab(&mut self, ui: &mut egui::Ui) {
        let busy = self.cloud.rx.is_some();
        let before = self.cloud.cloud;
        segmented(ui, "clouds", self.settings.dark, &mut self.cloud.cloud, &[(Cloud::Aws, "AWS"), (Cloud::Azure, "Azure"), (Cloud::Cpanel, "cPanel"), (Cloud::Plesk, "Plesk")]);
        ui.add_space(4.0);
        if before != self.cloud.cloud {
            (self.cloud.accounts, self.cloud.account) = (vec![], String::new());
            (self.cloud.report, self.cloud.inventory, self.cloud.error) = (None, None, None);
            (self.cloud.host, self.cloud.host_rx) = (None, None);
            self.cloud.host_login = Default::default();
            self.cloud.looked_up.clear();
            self.cloud.remember = false;
            self.drift_mark.clear();
            if let Some(s) = self.cloud.azure.as_ref().filter(|_| self.cloud.cloud == Cloud::Azure && !self.settings.azure_cli).and_then(|a| a.subscriptions.first()) {
                self.cloud.account = s.id.clone();
            }
        }
        let aws = self.cloud.cloud == Cloud::Aws;
        let host = matches!(self.cloud.cloud, Cloud::Cpanel | Cloud::Plesk);
        let direct = host || if aws { !self.settings.aws_cli } else { !self.settings.azure_cli };
        let ready = match self.cloud.cloud {
            _ if !direct => true,
            Cloud::Aws => self.aws_account(ui),
            Cloud::Azure => self.azure_account(ui),
            Cloud::Cpanel | Cloud::Plesk => self.host_account(ui),
        };
        if !ready {
            return;
        }
        ui.weak(match (direct, self.cloud.cloud) {
            (true, Cloud::Aws) => "InfraLoom only reads from AWS. A read-only role such as ViewOnlyAccess is enough.",
            (true, Cloud::Azure) => "InfraLoom only reads from Azure. The Reader role is enough.",
            (true, _) => "Reads sites, databases, mailbox counts and apps. Nothing on the server is changed.",
            (false, Cloud::Aws) => "Uses your installed AWS CLI and its sign-in. Only describe, list and get commands are run.",
            (false, _) => "Uses your installed Azure CLI and its sign-in. Only list and show commands are run.",
        });
        ui.add_enabled_ui(!busy, |ui| {
            if !host {
            egui::Grid::new("cloudgrid").num_columns(2).show(ui, |ui| {
                ui.label(if aws && direct { "Account" } else if aws { "Profile" } else { "Subscription" });
                if let (true, true, Some(s)) = (aws, direct, self.cloud.aws.clone()) {
                    if s.roles.is_empty() {
                        ui.label("This key's account");
                    } else {
                        let name = s.roles.get(self.cloud.aws_role).map_or("Choose one".into(), crate::aws::label);
                        egui::ComboBox::from_id_salt("role").icon(chevron).width(205.0).height(320.0).selected_text(name).show_ui(ui, |ui| {
                            for (i, r) in s.roles.iter().enumerate() {
                                ui.selectable_value(&mut self.cloud.aws_role, i, crate::aws::label(r)).on_hover_text(&r.account);
                            }
                        });
                    }
                } else if let (true, Some(az)) = (direct, self.cloud.azure.clone()) {
                    let name = az.subscriptions.iter().find(|s| s.id == self.cloud.account).map_or("Choose one", |s| s.name.as_str());
                    egui::ComboBox::from_id_salt("sub").icon(chevron).width(205.0).selected_text(name).show_ui(ui, |ui| {
                        for s in &az.subscriptions {
                            ui.selectable_value(&mut self.cloud.account, s.id.clone(), &s.name).on_hover_text(&s.id);
                        }
                    });
                } else {
                    ui.horizontal(|ui| {
                        let name = self.cloud.accounts.iter().find(|a| a.0 == self.cloud.account).map(|a| a.1.clone()).unwrap_or(if self.cloud.account.is_empty() { "CLI default".into() } else { self.cloud.account.clone() });
                        egui::ComboBox::from_id_salt("acct").icon(chevron).width(150.0).selected_text(name).show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.cloud.account, String::new(), "CLI default");
                            for (id, n) in &self.cloud.accounts {
                                ui.selectable_value(&mut self.cloud.account, id.clone(), n);
                            }
                        });
                        if self.cloud.accounts_rx.is_some() {
                            ui.spinner();
                        } else if ui.button("Load").clicked() {
                            let (tx, rx) = channel();
                            self.cloud.accounts_rx = Some(rx);
                            let c = self.cloud.cloud;
                            std::thread::spawn(move || {
                                let _ = tx.send(cloud::accounts(c));
                            });
                        }
                    });
                }
                ui.end_row();
                if aws {
                    ui.label("Region");
                    if direct {
                        if region_box(ui, "region", &mut self.settings.aws_region) {
                            self.settings.save();
                        }
                    } else {
                        ui.add(field(&mut self.cloud.region).hint_text("profile default, or ap-southeast-1").desired_width(210.0));
                    }
                } else if direct {
                    ui.label("Resource group");
                    self.group_box(ui);
                } else {
                    ui.label("Resource group");
                    ui.add(field(&mut self.cloud.group).hint_text("all").desired_width(210.0));
                }
                ui.end_row();
            });
            }
            if aws && !direct && ui.button("Sign in here instead").clicked() {
                self.settings.aws_cli = false;
                self.settings.save();
                (self.cloud.accounts, self.cloud.account, self.cloud.error) = (vec![], String::new(), None);
            }
            if !aws && !direct && ui.button("Sign in with Microsoft instead").clicked() {
                self.settings.azure_cli = false;
                self.settings.save();
                (self.cloud.accounts, self.cloud.account, self.cloud.error) = (vec![], String::new(), None);
            }
            if aws {
                tick(ui, &mut self.cloud.hide_idle, "Leave out VPCs with nothing running in them");
            }
            ui.horizontal(|ui| {
                if ui.add(primary("Import to a new page")).clicked() {
                    self.scan(false, ui.ctx());
                }
                if ui.add_enabled(!self.page().nodes.is_empty(), egui::Button::new("Compare with this page")).clicked() {
                    self.scan(true, ui.ctx());
                }
            });
        });
        self.live_buttons(ui);
        if busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(&self.cloud.step);
                if ui.button("Stop").clicked() {
                    self.cloud.rx = None;
                }
            });
        }
        if let Some(e) = &self.cloud.error {
            ui.colored_label(RED, e);
        }
        ui.separator();
        self.report_view(ui);
    }

    /// The sign-in area. Returns whether there is an account to work with.
    fn azure_account(&mut self, ui: &mut egui::Ui) -> bool {
        use std::sync::atomic::Ordering;
        if let Some(az) = self.cloud.azure.clone() {
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(strong(&az.user)).truncate());
                if ui.add_enabled(self.cloud.rx.is_none(), egui::Button::new("Sign out")).clicked() {
                    self.cloud.azure = None;
                    self.cloud.groups_for.clear();
                    self.cloud.group.clear();
                    self.cloud.account.clear();
                    self.cloud.error = None;
                }
            });
            if !az.notes.is_empty() {
                ui.weak(if az.notes.len() == 1 { "1 directory could not be read".into() } else { format!("{} directories could not be read", az.notes.len()) }).on_hover_text(az.notes.join("\n\n"));
            }
            return self.cloud.azure.is_some();
        }
        if self.cloud.azure_rx.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Finish signing in in your browser");
            });
            if ui.button("Cancel").clicked() {
                self.cloud.azure_cancel.store(true, Ordering::Relaxed);
                self.cloud.azure_rx = None;
            }
            return false;
        }
        ui.label("Sign in to import your Azure resources or compare them with this page.");
        ui.add_space(4.0);
        if ui.add_sized([ui.available_width(), 32.0], primary("Sign in with Microsoft")).clicked() {
            self.cloud.error = None;
            let (tx, rx) = channel();
            self.cloud.azure_rx = Some(rx);
            let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            self.cloud.azure_cancel = cancel.clone();
            let (client, tenant, ctx) = (self.settings.azure_client.clone(), self.settings.azure_tenant.clone(), ui.ctx().clone());
            std::thread::spawn(move || {
                let _ = tx.send(crate::azure::sign_in(Default::default(), &client, &tenant, &cancel, crate::azure::open_browser));
                ctx.request_repaint();
            });
        }
        if let Some(e) = &self.cloud.error {
            ui.colored_label(RED, e);
        }
        ui.weak("Your browser opens Microsoft's sign-in page. InfraLoom never sees your password, only reads from Azure, and forgets the sign-in when you close it.");
        ui.add_space(6.0);
        egui::CollapsingHeader::new("Sign-in options").icon(fold).show(ui, |ui| {
            let mut ch = false;
            ui.label("Directory (tenant), if you use several");
            ch |= ui.add(field(&mut self.settings.azure_tenant).hint_text("contoso.com or directory ID").desired_width(f32::INFINITY)).changed();
            ui.label("Application (client) ID");
            ch |= ui.add(field(&mut self.settings.azure_client).hint_text("Microsoft's shared developer client").desired_width(f32::INFINITY)).changed();
            ui.weak("Leave this empty and Microsoft's page names the app “Microsoft Azure CLI”. To show your own name, register a public client app with the redirect address http://localhost.");
            ch |= tick(ui, &mut self.settings.azure_cli, "Use the Azure CLI on this computer instead").changed();
            if ch {
                self.settings.save();
            }
        });
        false
    }

    fn group_box(&mut self, ui: &mut egui::Ui) {
        let c = &mut self.cloud;
        match &c.groups {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak("Loading the list");
                });
            }
            Some(Ok(list)) if list.is_empty() => {
                ui.weak("None that you can see in this subscription");
            }
            Some(Ok(list)) => {
                let shown = if c.group.is_empty() { format!("All ({})", list.len()) } else { c.group.clone() };
                egui::ComboBox::from_id_salt("group").icon(chevron).width(205.0).height(340.0).selected_text(shown).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show_ui(ui, |ui| {
                    if list.len() > 10 {
                        ui.add(field(&mut c.group_filter).hint_text("Find").desired_width(f32::INFINITY));
                    }
                    let want = c.group_filter.trim().to_lowercase();
                    let mut pick = None;
                    if want.is_empty() && ui.selectable_label(c.group.is_empty(), "All resource groups").clicked() {
                        pick = Some(String::new());
                    }
                    for g in list.iter().filter(|g| g.to_lowercase().contains(&want)) {
                        if ui.selectable_label(c.group == *g, g).clicked() {
                            pick = Some(g.clone());
                        }
                    }
                    if let Some(p) = pick {
                        c.group = p;
                        c.group_filter.clear();
                        ui.close();
                    }
                });
            }
            Some(Err(e)) => {
                let e = e.clone();
                ui.vertical(|ui| {
                    ui.add(field(&mut c.group).hint_text("all, or type a name").desired_width(210.0));
                    ui.weak("The list could not be loaded").on_hover_text(e);
                    if ui.small_button("Try again").clicked() {
                        c.groups_for.clear();
                    }
                });
            }
        }
    }

    fn connected(&self) -> bool {
        match self.cloud.cloud {
            Cloud::Aws => self.cloud.aws.is_some() || self.settings.aws_cli,
            Cloud::Azure => self.cloud.azure.is_some() || self.settings.azure_cli,
            _ => self.cloud.host.is_some(),
        }
    }

    /// Draw or evaluate with the assistant, scanning first so it works from what is really there.
    fn live_buttons(&mut self, ui: &mut egui::Ui) {
        let blank = self.page().nodes.is_empty();
        let mut ask = None;
        ui.add_enabled_ui(self.cloud.rx.is_none() && self.chat_rx.is_none(), |ui| {
            if self.wide(ui, "sparkles", "Draw my network with AI", "Scan the connected account and let the assistant lay out the important parts").clicked() {
                ask = Some(DRAW_PROMPT);
            }
            ui.add_enabled_ui(!blank, |ui| {
                if self.wide(ui, "shield-check", "Evaluate this page with AI", "Scan the connected account and mark what is running, different or missing").clicked() {
                    ask = Some(EVALUATE_PROMPT);
                }
            });
        });
        let Some(q) = ask else { return };
        let p = self.settings.provider;
        if self.settings.endpoint().model.trim().is_empty() || (p.needs_key() && !self.has_key(p)) {
            self.dialog = Dialog::Settings;
            self.settings_note = Some(("Set up a model first, then try again.".into(), true));
        } else if !self.connected() {
            self.tab = Tab::Cloud;
            self.fail("Connect an account here first, then choose the AI button again.");
        } else {
            if q == DRAW_PROMPT && !blank {
                // Leave the current drawing alone.
                self.add_page(Page::new("Live network"));
            }
            self.scan(true, ui.ctx());
            self.cloud.ask = Some(q.into());
        }
    }

    fn scan(&mut self, compare: bool, ctx: &egui::Context) {
        self.cloud.error = None;
        self.cloud.compare = compare;
        self.cloud.ask = None;
        self.cloud.step = "Starting".into();
        let (tx, rx) = channel();
        self.cloud.rx = Some(rx);
        let kind = self.cloud.cloud;
        let aws = kind == Cloud::Aws;
        let region = if aws && !self.settings.aws_cli { self.settings.aws_region.trim().to_string() } else { self.cloud.region.trim().to_string() };
        self.cloud.scanned = if aws { region.clone() } else { String::new() };
        let cli = cloud::Cli { cloud: kind, account: self.cloud.account.clone(), region: if aws { region.clone() } else { String::new() } };
        let scope = if aws { region.clone() } else { self.cloud.group.trim().to_string() };
        let arm = self.cloud.azure.clone().filter(|_| kind == Cloud::Azure && !self.settings.azure_cli).map(|session| crate::azure::Arm { session, subscription: cli.account.clone() });
        let api = self.cloud.aws.clone().filter(|_| aws && !self.settings.aws_cli).map(|session| crate::aws::Api { session, region, role: self.cloud.aws_role });
        let host = self.cloud.host.clone().filter(|_| matches!(kind, Cloud::Cpanel | Cloud::Plesk));
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let step = |s: &str| {
                let _ = tx.send(ScanMsg::Step(s.into()));
                ctx.request_repaint();
            };
            let r = match (&arm, &api, &host) {
                (_, _, Some(h)) => h.scan(&step),
                (Some(a), ..) => cloud::scan(kind, a, &scope, &step),
                (_, Some(a), _) => cloud::scan(kind, a, &scope, &step),
                _ => cloud::scan(kind, &cli, &scope, &step),
            };
            let _ = tx.send(ScanMsg::Done(Box::new(r)));
            ctx.request_repaint();
        });
    }

    /// Fill the form from the credential store the first time it is shown.
    fn recall(&mut self, slot: &'static str) {
        if self.cloud.looked_up.insert(slot) {
            if slot == "aws-key" {
                if let Some(k) = settings::saved_login::<crate::aws::Keys>(slot) {
                    (self.cloud.aws_keys, self.cloud.aws_by_key, self.cloud.remember) = (k, true, true);
                }
            }
        }
        if slot != "aws-key" && self.cloud.host_login.server.is_empty() && !self.cloud.looked_up.contains("host-form") {
            self.cloud.looked_up.insert("host-form");
            if let Some(l) = settings::saved_login::<hosting::Login>(slot) {
                (self.cloud.host_login, self.cloud.remember) = (l, true);
            }
        }
    }

    fn aws_account(&mut self, ui: &mut egui::Ui) -> bool {
        use std::sync::atomic::Ordering;
        if let Some(s) = self.cloud.aws.clone() {
            ui.horizontal(|ui| {
                if ui.add_enabled(self.cloud.rx.is_none(), egui::Button::new("Sign out")).clicked() {
                    (self.cloud.aws, self.cloud.error) = (None, None);
                    self.cloud.looked_up.remove("aws-key");
                }
                ui.add(egui::Label::new(strong(&s.user)).truncate());
            });
            return self.cloud.aws.is_some();
        }
        if self.cloud.aws_rx.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(if self.cloud.aws_by_key { "Checking the key" } else { "Finish signing in in your browser" });
            });
            let code = self.cloud.aws_code.lock().unwrap().clone();
            if !code.is_empty() && !self.cloud.aws_by_key {
                ui.label("The AWS page should show this code:");
                ui.label(RichText::new(code).font(bold(20.0)));
            }
            if ui.button("Cancel").clicked() {
                self.cloud.azure_cancel.store(true, Ordering::Relaxed);
                self.cloud.aws_rx = None;
            }
            return false;
        }
        self.recall("aws-key");
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.cloud.aws_by_key, false, "Company sign-in (SSO)");
            ui.selectable_value(&mut self.cloud.aws_by_key, true, "Access key");
        });
        let mut go = false;
        if self.cloud.aws_by_key {
            ui.label("Access key ID");
            ui.add(field(&mut self.cloud.aws_keys.id).hint_text("AKIA…").desired_width(f32::INFINITY));
            ui.label("Secret access key");
            ui.add(field(&mut self.cloud.aws_keys.secret).password(true).desired_width(f32::INFINITY));
            ui.label("Session token, only for temporary keys");
            ui.add(field(&mut self.cloud.aws_keys.token).password(true).desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                ui.label("Region");
                if region_box(ui, "keyregion", &mut self.settings.aws_region) {
                    self.settings.save();
                }
            });
            tick(ui, &mut self.cloud.remember, "Remember on this computer").on_hover_text("Kept in your system's credential store");
            go |= ui.add_sized([ui.available_width(), 32.0], primary("Sign in to AWS")).clicked();
            ui.weak("Create a key for an IAM user that only has the ViewOnlyAccess policy. Do not use the root account's key.");
        } else {
            ui.label("Start URL");
            let mut ch = ui.add(field(&mut self.settings.aws_sso_url).hint_text("https://your-company.awsapps.com/start").desired_width(f32::INFINITY)).changed();
            ui.horizontal(|ui| {
                ui.label("Identity Center region");
                ch |= region_box(ui, "ssoregion", &mut self.settings.aws_sso_region);
            });
            if ch {
                self.settings.save();
            }
            go |= ui.add_sized([ui.available_width(), 32.0], primary("Sign in with AWS")).clicked();
            ui.weak("Your browser opens AWS's own page, so InfraLoom never sees your password. It forgets the sign-in when you close it.");
        }
        if let Some(e) = &self.cloud.error {
            ui.colored_label(RED, e);
        }
        ui.add_space(6.0);
        egui::CollapsingHeader::new("Sign-in options").icon(fold).show(ui, |ui| {
            if tick(ui, &mut self.settings.aws_cli, "Use the AWS CLI on this computer instead").changed() {
                self.settings.save();
            }
        });
        if go {
            self.cloud.error = None;
            let (tx, rx) = channel();
            self.cloud.aws_rx = Some(rx);
            let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            self.cloud.azure_cancel = cancel.clone();
            self.cloud.aws_code.lock().unwrap().clear();
            let (by_key, keys, region) = (self.cloud.aws_by_key, self.cloud.aws_keys.clone(), self.settings.aws_region.clone());
            let (url, sso_region, code, ctx) = (self.settings.aws_sso_url.clone(), self.settings.aws_sso_region.clone(), self.cloud.aws_code.clone(), ui.ctx().clone());
            std::thread::spawn(move || {
                let r = if by_key {
                    crate::aws::with_keys(keys, region.trim(), None)
                } else {
                    crate::aws::with_sso(&url, &sso_region, &cancel, None, |page, c| {
                        *code.lock().unwrap() = c.to_string();
                        crate::azure::open_browser(page)
                    })
                };
                let _ = tx.send(r);
                ctx.request_repaint();
            });
        }
        false
    }

    fn host_account(&mut self, ui: &mut egui::Ui) -> bool {
        let panel = if self.cloud.cloud == Cloud::Cpanel { Panel::Cpanel } else { Panel::Plesk };
        if let Some(s) = self.cloud.host.clone() {
            ui.horizontal(|ui| {
                if ui.add_enabled(self.cloud.rx.is_none(), egui::Button::new("Sign out")).clicked() {
                    (self.cloud.host, self.cloud.error) = (None, None);
                    self.cloud.looked_up.remove("host-form");
                }
                ui.add(egui::Label::new(strong(if s.user.is_empty() { s.server.clone() } else { format!("{} on {}", s.user, s.server) })).truncate());
            });
            return self.cloud.host.is_some();
        }
        if self.cloud.host_rx.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Signing in");
                if ui.button("Cancel").clicked() {
                    self.cloud.host_rx = None;
                }
            });
            return false;
        }
        self.recall(if panel == Panel::Cpanel { "cpanel" } else { "plesk" });
        let l = &mut self.cloud.host_login;
        ui.label("Server");
        ui.add(field(&mut l.server).hint_text(if panel == Panel::Cpanel { "yourdomain.com (port 2083)" } else { "server.example.com (port 8443)" }).desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            ui.selectable_value(&mut l.token, false, "Password");
            ui.selectable_value(&mut l.token, true, if panel == Panel::Cpanel { "API token" } else { "API key" });
        });
        if panel == Panel::Cpanel || !l.token {
            ui.label("User name");
            ui.add(field(&mut l.user).hint_text(if panel == Panel::Cpanel { "cPanel user" } else { "admin" }).desired_width(f32::INFINITY));
        }
        ui.label(if !l.token { "Password" } else if panel == Panel::Cpanel { "API token" } else { "API key" });
        let r = ui.add(field(&mut l.secret).password(true).desired_width(f32::INFINITY));
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        tick(ui, &mut self.cloud.remember, "Remember on this computer").on_hover_text("Kept in your system's credential store");
        if ui.add_sized([ui.available_width(), 32.0], primary(if panel == Panel::Cpanel { "Sign in to cPanel" } else { "Sign in to Plesk" })).clicked() || enter {
            self.cloud.error = None;
            let (tx, rx) = channel();
            self.cloud.host_rx = Some(rx);
            let (login, ctx) = (self.cloud.host_login.clone(), ui.ctx().clone());
            std::thread::spawn(move || {
                let _ = tx.send(hosting::sign_in(panel, &login, None));
                ctx.request_repaint();
            });
        }
        if let Some(e) = &self.cloud.error {
            ui.colored_label(RED, e);
        }
        ui.weak(if panel == Panel::Cpanel { "If two-factor sign-in is on, create a token in cPanel under Security > Manage API Tokens. Details go only to this server, over https." } else { "Plesk's API needs an administrator account or an API key. Details go only to this server, over https." });
        false
    }

    fn report_view(&mut self, ui: &mut egui::Ui) {
        let (Some(rep), Some(inv)) = (&self.cloud.report, &self.cloud.inventory) else {
            ui.weak("Compare shows what is missing, extra or different between the page and the live account.");
            return;
        };
        enum Act {
            Go(String),
            Adopt(Vec<usize>),
            Update(String, Vec<(String, String, String)>),
        }
        let mut act = None;
        let name = |n: &str| self.page().node(n).map(|n| n.label.clone()).unwrap_or(n.into());
        let extra: Vec<usize> = rep.drift.iter().filter_map(|d| if let Drift::Extra { item } = d { Some(*item) } else { None }).collect();
        ui.label(strong(format!("{}: {} matched, {}", inv.account, rep.matched.len(), count(rep.drift.len(), "difference"))));
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if rep.drift.is_empty() {
                ui.colored_label(GREEN, "The diagram matches the live account.");
            }
            for d in &rep.drift {
                match d {
                    Drift::Missing { node } => {
                        if card(ui, RED, |ui| {
                            ui.label(strong(name(node)));
                            ui.weak("On the diagram, not found in the account");
                        })
                        .clicked()
                        {
                            act = Some(Act::Go(node.clone()));
                        }
                    }
                    Drift::Changed { node, diffs } => {
                        let r = card(ui, AMBER, |ui| {
                            ui.label(strong(name(node)));
                            for (k, a, b) in diffs {
                                ui.label(format!("{}: diagram {a}, live {b}", k.replace('_', " ")));
                            }
                            if diffs.iter().any(|d| d.0 != "routing") && ui.button("Use live values").clicked() {
                                act = Some(Act::Update(node.clone(), diffs.clone()));
                            }
                        });
                        if r.clicked() && act.is_none() {
                            act = Some(Act::Go(node.clone()));
                        }
                    }
                    Drift::Moved { node, drawn, live } => {
                        if card(ui, AMBER, |ui| {
                            ui.label(strong(name(node)));
                            ui.label(format!("Drawn in {drawn}, but runs in {live}"));
                        })
                        .clicked()
                        {
                            act = Some(Act::Go(node.clone()));
                        }
                    }
                    Drift::Extra { .. } => {}
                }
            }
            if !extra.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(strong(format!("Running but not drawn ({})", extra.len())));
                    if ui.button("Add all").clicked() {
                        act = Some(Act::Adopt(extra.clone()));
                    }
                });
                for i in &extra {
                    let r = &inv.items[*i];
                    ui.horizontal(|ui| {
                        if ui.button("Add").clicked() {
                            act = Some(Act::Adopt(vec![*i]));
                        }
                        ui.add(egui::Label::new(format!("{} ({})", r.name, catalog::name_of(r.kind))).truncate());
                    });
                }
            }
            if !rep.unchecked.is_empty() {
                ui.add_space(6.0);
                ui.weak(format!("Not checked, because the scan does not cover these types: {}", rep.unchecked.iter().map(|n| name(n)).collect::<Vec<_>>().join(", ")));
            }
            if !inv.notes.is_empty() {
                egui::CollapsingHeader::new(format!("{} could not be read", count(inv.notes.len(), "listing"))).icon(fold).show(ui, |ui| {
                    for n in &inv.notes {
                        ui.weak(n);
                    }
                });
            }
        });
        match act {
            Some(Act::Go(n)) => self.reveal(&n),
            Some(Act::Update(n, diffs)) => {
                if let Some(n) = self.page_mut().node_mut(&n) {
                    for (k, _, v) in diffs.into_iter().filter(|d| d.0 != "routing") {
                        n.props.insert(k, v);
                    }
                }
                self.touch();
                self.recompare();
            }
            Some(Act::Adopt(v)) => {
                let (Some(mut rep), Some(inv)) = (self.cloud.report.take(), self.cloud.inventory.take()) else { return };
                let mut new = HashSet::new();
                for i in v {
                    new.insert(cloud::adopt(self.page_mut(), &inv, &mut rep, i));
                }
                self.cloud.inventory = Some(inv);
                self.clear_selection();
                self.sel = new;
                self.touch();
                self.recompare();
            }
            None => {}
        }
    }

    fn code_tab(&mut self, ui: &mut egui::Ui) {
        if !self.code_edited && self.code_rev != Some((self.rev, self.page_no)) {
            self.code = crate::dsl::write(self.page());
            self.code_rev = Some((self.rev, self.page_no));
            self.code_error = None;
        }
        ui.weak("The page as text: easy to review, diff and keep in git. Edits keep existing positions.");
        ui.horizontal(|ui| {
            if ui.add_enabled(self.code_edited, primary("Apply")).clicked() {
                match crate::dsl::apply(self.page(), &self.code) {
                    Ok(p) => {
                        *self.page_mut() = p;
                        self.clear_selection();
                        self.touch();
                        self.code_edited = false;
                        self.code_error = None;
                    }
                    Err(e) => self.code_error = Some(e),
                }
            }
            if ui.add_enabled(self.code_edited, egui::Button::new("Revert")).clicked() {
                self.code_edited = false;
                self.code_rev = None;
            }
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(self.code.clone());
            }
        });
        if let Some(e) = &self.code_error {
            ui.colored_label(RED, e);
        }
        egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            // Long lines scroll instead of wrapping, so indentation stays readable.
            let mut plain = |ui: &egui::Ui, t: &dyn egui::TextBuffer, _: f32| {
                let c = ui.visuals().text_color();
                ui.fonts_mut(|f| f.layout_no_wrap(t.as_str().to_string(), egui::FontId::monospace(12.0), c))
            };
            if ui.add(egui::TextEdit::multiline(&mut self.code).code_editor().margin(egui::Margin::symmetric(12, 10)).layouter(&mut plain).desired_width(f32::INFINITY).desired_rows(30)).changed() {
                self.code_edited = true;
            }
        });
    }

    // ---- popups ----

    pub fn context_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(180.0);
        if let Some(id) = self.sel.iter().next().cloned() {
            if ui.button("Rename").clicked() {
                self.begin_edit(&id);
            }
            if ui.button("Duplicate").clicked() {
                self.duplicate();
            }
            let n = self.page().node(&id).cloned();
            if let Some(n) = n.filter(|n| n.is_box()) {
                if ui.button(if n.collapsed { "Expand" } else { "Collapse" }).clicked() {
                    self.toggle_collapse(&id);
                }
                if ui.button("Select contents").clicked() {
                    self.sel = self.page().descendants(&id);
                }
            }
            self.wrap_menu(ui);
            if ui.button("Ask about this").clicked() {
                let l = self.page().node(&id).map(|n| n.label.clone()).unwrap_or_default();
                self.chat_input = format!("What does “{l}” do here, and what depends on it?");
                self.tab = Tab::Assistant;
            }
            ui.separator();
            if ui.button("Delete").clicked() {
                self.delete_selection();
            }
        } else if let Some(id) = self.sel_edges.iter().next().cloned() {
            if ui.button("Edit label").clicked() {
                self.begin_edit(&id);
            }
            if ui.button("Delete").clicked() {
                self.delete_selection();
            }
        } else {
            if ui.button("Add component here…").clicked() {
                self.quick = Some(crate::app::QuickAdd { at: self.menu_at, ..Default::default() });
            }
            if ui.button("Fit to window").clicked() {
                self.fit_next = true;
            }
            if ui.button("Auto-layout").clicked() {
                self.arrange(Direction::Right);
            }
        }
    }

    pub fn quick_add(&mut self, ctx: &egui::Context) {
        let Some(mut q) = self.quick.take() else { return };
        let at = self.view.to_screen(self.area, q.at);
        let pos = pos2(at.x.min(self.area.right() - 300.0).max(self.area.left()), at.y.min(self.area.bottom() - 330.0).max(self.area.top()));
        let mut chosen = None;
        let mut close = false;
        let from_lib = q.from.as_ref().and_then(|f| self.page().node(f)).map(|n| n.kind.split('.').next().unwrap_or("").to_string());
        let r = egui::Area::new(egui::Id::new("quick")).fixed_pos(pos).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(280.0);
                let te = ui.add(field(&mut q.query).hint_text(if q.from.is_some() { "Connect to a new…" } else { "Add a component…" }).desired_width(f32::INFINITY));
                if !q.shown {
                    te.request_focus();
                }
                if te.changed() {
                    q.pick = 0;
                }
                let want = q.query.trim();
                let mut list: Vec<&catalog::Kind> = catalog::all().iter().filter(|k| if want.is_empty() { from_lib.as_deref().unwrap_or(&self.library) == k.library && k.shape != Shape::Box } else { catalog::matches(k, want) }).collect();
                let lw = want.to_lowercase();
                // Same provider first, then names that start with the query.
                list.sort_by_key(|k| (from_lib.as_deref() != Some(k.library), !k.name.to_lowercase().starts_with(&lw), k.library != self.library));
                list.truncate(9);
                ui.input(|i| {
                    if i.key_pressed(Key::ArrowDown) {
                        q.pick = (q.pick + 1).min(list.len().saturating_sub(1));
                    }
                    if i.key_pressed(Key::ArrowUp) {
                        q.pick = q.pick.saturating_sub(1);
                    }
                    if i.key_pressed(Key::Enter) {
                        chosen = list.get(q.pick).map(|k| k.id);
                    }
                    close = i.key_pressed(Key::Escape);
                });
                for (i, k) in list.iter().enumerate() {
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
                    if i == q.pick || resp.hovered() {
                        ui.painter().rect_filled(r, 4.0, ui.visuals().selection.bg_fill);
                    }
                    let mut b = scene::Builder { theme: self.theme(), packs: &self.packs, out: vec![] };
                    b.preview(k.id, Rect::from_min_size(r.min + vec2(4.0, 3.0), Vec2::splat(22.0)));
                    let prims = b.out;
                    canvas::paint(ui.painter(), &prims, Pos2::ZERO, Pos2::ZERO, 1.0, &mut self.tex, &self.packs);
                    let lib = LIBRARIES.iter().find(|l| l.0 == k.library).map_or("", |l| l.1);
                    ui.painter().text(r.left_center() + vec2(34.0, 0.0), egui::Align2::LEFT_CENTER, k.name, egui::FontId::proportional(13.0), ui.visuals().text_color());
                    ui.painter().text(r.right_center() - vec2(6.0, 0.0), egui::Align2::RIGHT_CENTER, lib, egui::FontId::proportional(10.5), ui.visuals().weak_text_color());
                    if resp.clicked() {
                        chosen = Some(k.id);
                    }
                }
                if list.is_empty() {
                    ui.weak("Nothing matches.");
                }
            });
        });
        if q.shown && r.response.clicked_elsewhere() {
            close = true;
        }
        q.shown = true;
        if let Some(k) = chosen {
            let id = self.add_node(k, q.at, q.from.as_deref());
            self.select_only(&id);
        } else if !close {
            self.quick = Some(q);
        }
    }

    /// Key to the comparison marks, with counts.
    pub fn legend(&mut self, ui: &mut egui::Ui, area: Rect) {
        let Some(rep) = &self.cloud.report else { return };
        if self.drift_mark.is_empty() {
            return;
        }
        let n = |s: char| self.drift_mark.values().filter(|m| m.1 == s).count();
        let extra = rep.drift.iter().filter(|d| matches!(d, Drift::Extra { .. })).count();
        let rows = [(GREEN, n('✓'), "running"), (AMBER, n('!'), "different"), (RED, n('×'), "not found, still missing"), (Color32::from_rgb(120, 131, 148), n('?'), "not covered by the scan")];
        let mut act = 0;
        egui::Area::new("legend".into()).fixed_pos(area.min + vec2(12.0, 12.0)).order(egui::Order::Middle).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                for (c, k, l) in rows.iter().filter(|r| r.1 > 0) {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 5.0, *c);
                        ui.label(format!("{k} {l}"));
                    });
                }
                if extra > 0 && ui.link(format!("{extra} running but not drawn")).clicked() {
                    act = 1;
                }
                if ui.small_button("Hide").clicked() {
                    act = 2;
                }
            });
        });
        match act {
            1 => self.tab = Tab::Cloud,
            2 => self.drift_mark.clear(),
            _ => {}
        }
    }

    pub fn empty_state(&mut self, ui: &mut egui::Ui, area: Rect) {
        let l = look(self.settings.dark);
        let w = (area.width() - 60.0).min(520.0);
        let two = w > 400.0;
        let (cw, ch) = (if two { (w - 12.0) / 2.0 } else { w }, 92.0);
        let h = 84.0 + if two { 2.0 * ch + 12.0 } else { 4.0 * ch + 36.0 };
        let top = Rect::from_center_size(area.center(), vec2(w, h)).min;
        let p = ui.painter().clone();
        p.text(pos2(area.center().x, top.y + 14.0), egui::Align2::CENTER_CENTER, "What are you building?", bold(24.0), l.ink);
        p.text(pos2(area.center().x, top.y + 46.0), egui::Align2::CENTER_CENTER, "Drag a component here, or start from one of these", egui::FontId::proportional(13.5), l.muted);
        let cards = [
            ("layout-template", "Pick a template", "15 ready architectures"),
            ("cloud-download", "Import from a live account", "Azure, AWS, cPanel or Plesk"),
            ("sparkles", "Describe it to the assistant", "Ollama, Claude or OpenAI"),
            ("folder-open", "Open a draw.io file", "Keep working on what you have"),
        ];
        for (i, (g, t, d)) in cards.into_iter().enumerate() {
            let (x, y) = if two { (i % 2, i / 2) } else { (0, i) };
            let r = Rect::from_min_size(top + vec2(x as f32 * (cw + 12.0), 84.0 + y as f32 * (ch + 12.0)), vec2(cw, ch));
            let resp = ui.interact(r, ui.id().with(("start", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, t));
            p.add(l.shadow.as_shape(r, 14));
            p.rect(r, 14.0, l.surface, Stroke::new(if resp.hovered() { 1.5_f32 } else { 1.0 }, if resp.hovered() { l.accent } else { l.line }), StrokeKind::Inside);
            let b = Rect::from_min_size(r.min + vec2(14.0, 14.0), vec2(30.0, 30.0));
            p.rect_filled(b, 9.0, l.tint);
            self.glyph(ui, g, b.shrink(7.0), l.accent);
            p.text(r.min + vec2(14.0, 58.0), egui::Align2::LEFT_CENTER, t, bold(13.5), l.ink);
            p.text(r.min + vec2(14.0, 76.0), egui::Align2::LEFT_CENTER, d, egui::FontId::proportional(12.0), l.muted);
            if resp.clicked() {
                match i {
                    0 => self.open_templates(),
                    1 => self.tab = Tab::Cloud,
                    2 => self.tab = Tab::Assistant,
                    _ => self.guarded(After::Open(None)),
                }
            }
        }
    }

    pub fn open_templates(&mut self) {
        self.load_templates();
        self.dialog = Dialog::Templates;
    }

    pub fn dialogs(&mut self, ctx: &egui::Context) {
        match &self.dialog {
            Dialog::None => {}
            Dialog::Settings => self.settings_dialog(ctx),
            Dialog::Templates => self.templates_dialog(ctx),
            Dialog::Unsaved(a) => {
                let a = a.clone();
                let mut act = 0;
                let m = egui::Modal::new("unsaved".into()).frame(egui::Frame::window(&ctx.style()).inner_margin(22)).show(ctx, |ui| {
                    ui.set_width(340.0);
                    ui.heading("Save your changes?");
                    ui.label("This diagram has changes that are not saved.");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.add(primary("Save")).clicked() {
                            act = 1;
                        }
                        if ui.button("Don't save").clicked() {
                            act = 2;
                        }
                        if ui.button("Cancel").clicked() {
                            act = 3;
                        }
                    });
                });
                if m.should_close() {
                    act = 3;
                }
                match act {
                    1 => {
                        if self.save(false) {
                            self.proceed(a);
                        }
                    }
                    2 => self.proceed(a),
                    3 => self.dialog = Dialog::None,
                    _ => {}
                }
            }
            Dialog::Shortcuts => {
                let mut open = true;
                egui::Window::new("Mouse and keyboard").open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
                    egui::Grid::new("keys").num_columns(2).striped(true).show(ui, |ui| {
                        for (k, d) in [
                            ("Drag from a dot on a component", "Connect; let go on empty canvas to add the next one"),
                            ("Double-click", "Rename, or add a component on empty canvas"),
                            ("/", "Add a component by name"),
                            ("Scroll, middle or right drag, Space + drag", "Pan"),
                            ("Ctrl + scroll, Ctrl + and −", "Zoom"),
                            ("Ctrl+0", "Fit to window"),
                            ("Ctrl+L, Ctrl+Shift+L", "Auto-layout to the right, or down"),
                            ("Ctrl+D, Alt + drag", "Duplicate"),
                            ("Ctrl+G", "Wrap the selection in a group"),
                            ("Arrow keys, Shift + arrow", "Move by 10, or by 1"),
                            ("Hold Ctrl while dragging", "Ignore snapping"),
                            ("Ctrl+F", "Search components"),
                            ("Ctrl+C, Ctrl+V", "Copy and paste, also as diagram code"),
                            ("F2, Delete, Ctrl+Z, Ctrl+Y", "Rename, delete, undo, redo"),
                        ] {
                            ui.label(strong(k));
                            ui.label(d);
                            ui.end_row();
                        }
                    });
                });
                if !open {
                    self.dialog = Dialog::None;
                }
            }
            Dialog::About => {
                let mut open = true;
                egui::Window::new("About InfraLoom").open(&mut open).collapsible(false).default_width(560.0).show(ctx, |ui| {
                    ui.label(format!("InfraLoom {}", env!("CARGO_PKG_VERSION")));
                    ui.label("General icons: Lucide (ISC). Font: Geist (SIL OFL).");
                    ui.separator();
                    egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| ui.monospace(include_str!("../assets/vendor/NOTICE.txt")));
                });
                if !open {
                    self.dialog = Dialog::None;
                }
            }
        }
    }

    fn settings_dialog(&mut self, ctx: &egui::Context) {
        let mut close = false;
        let m = egui::Modal::new("settings".into()).frame(egui::Frame::window(&ctx.style()).inner_margin(22)).show(ctx, |ui| {
            ui.set_width(470.0);
            ui.heading("Assistant settings");
            ui.add_space(6.0);
            let before = self.settings.provider;
            ui.horizontal(|ui| {
                for p in Provider::ALL {
                    ui.selectable_value(&mut self.settings.provider, p, p.label());
                }
            });
            let p = self.settings.provider;
            if before != p {
                self.models.clear();
                self.settings_note = None;
                self.key_input.clear();
            }
            ui.add_space(6.0);
            let stored = self.has_key(p);
            egui::Grid::new("set").num_columns(2).spacing(vec2(12.0, 8.0)).show(ui, |ui| {
                ui.label("Server address");
                ui.add(field(&mut self.settings.endpoint_mut().url).desired_width(320.0));
                ui.end_row();
                if p != Provider::Ollama {
                    ui.label("API key");
                    ui.horizontal(|ui| {
                        ui.add(field(&mut self.key_input).password(true).desired_width(220.0).hint_text(if stored { "saved; type to replace" } else if p.needs_key() { "required" } else { "if the server needs one" }));
                        if ui.add_enabled(!self.key_input.trim().is_empty(), egui::Button::new("Save key")).clicked() {
                            self.settings_note = Some(match settings::set_api_key(p, &self.key_input) {
                                Ok(()) => ("Key saved in your system's credential store.".into(), false),
                                Err(e) => (e, true),
                            });
                            self.key_input.clear();
                            self.key_known.clear();
                        } else if stored && self.key_input.is_empty() && ui.button("Forget").clicked() {
                            let _ = settings::set_api_key(p, "");
                            self.key_known.clear();
                        }
                    });
                    ui.end_row();
                }
                ui.label("Model");
                ui.horizontal(|ui| {
                    let m = &mut self.settings.endpoints[p as usize].model;
                    ui.add(field(m).desired_width(200.0).hint_text(if p == Provider::Ollama { "e.g. qwen3" } else { "model name" }));
                    if !self.models.is_empty() {
                        egui::ComboBox::from_id_salt("models").icon(chevron).selected_text("Choose").height(300.0).show_ui(ui, |ui| {
                            for x in &self.models {
                                if ui.selectable_label(m == x, x).clicked() {
                                    *m = x.clone();
                                }
                            }
                        });
                    }
                    if self.models_rx.is_some() {
                        ui.spinner();
                    } else if ui.button("Test and list").on_hover_text("Connect and list the available models").clicked() {
                        let (tx, rx) = channel();
                        self.models_rx = Some(rx);
                        self.settings_note = None;
                        let ep = self.settings.endpoint().clone();
                        std::thread::spawn(move || {
                            let _ = tx.send(llm::models(p, &ep, settings::api_key(p)));
                        });
                    }
                });
                ui.end_row();
            });
            if let Some((n, bad)) = &self.settings_note {
                ui.colored_label(if *bad { RED } else { GREEN }, n);
            }
            ui.add_space(4.0);
            tick(ui, &mut self.settings.share_props, "Include component settings (sizes, addresses) in what the model sees");
            ui.weak(match p {
                Provider::Ollama => "Your diagram goes only to the server above.",
                _ => "The current page is sent to this provider with each message. Cloud resource IDs and anything that looks like a credential are left out.",
            });
            ui.add_space(10.0);
            close = ui.add(primary("Done")).clicked();
        });
        if close || m.should_close() {
            if !self.key_input.trim().is_empty() {
                let p = self.settings.provider;
                if let Err(e) = settings::set_api_key(p, &self.key_input) {
                    self.fail(e);
                }
                self.key_input.clear();
                self.key_known.clear();
            }
            self.settings.save();
            self.dialog = Dialog::None;
        }
    }

    fn templates_dialog(&mut self, ctx: &egui::Context) {
        let mut pick = None;
        let m = egui::Modal::new("templates".into()).frame(egui::Frame::window(&ctx.style()).inner_margin(22)).show(ctx, |ui| {
            let w = (ctx.content_rect().width() - 120.0).clamp(500.0, 1000.0);
            ui.set_width(w);
            ui.heading("Start from a template");
            ui.add_space(6.0);
            let cols = if w > 800.0 { 3 } else { 2 };
            let cell = vec2((w - 14.0) / cols as f32 - 8.0, 212.0);
            egui::ScrollArea::vertical().max_height(ctx.content_rect().height() - 170.0).min_scrolled_height(ctx.content_rect().height() - 170.0).show(ui, |ui| {
                for row in (0..self.templates.len()).collect::<Vec<_>>().chunks(cols) {
                    ui.horizontal(|ui| {
                        for &i in row {
                            let t = &self.templates[i];
                            let (r, resp) = ui.allocate_exact_size(cell, Sense::click());
                            if !ui.is_rect_visible(r) {
                                continue;
                            }
                            let line = if resp.hovered() { Stroke::new(2.0_f32, ACCENT) } else { ui.visuals().widgets.noninteractive.bg_stroke };
                            let pic = Rect::from_min_size(r.min, vec2(cell.x, 150.0));
                            ui.painter().rect(r, 12.0, scene::Theme::light().bg, line, StrokeKind::Inside);
                            let k = (pic.width() / t.bounds.width()).min(pic.height() / t.bounds.height());
                            let off = pic.center() - t.bounds.size() * k / 2.0;
                            let p = ui.painter_at(pic.shrink(2.0));
                            canvas::paint(&p, &t.prims, t.bounds.min, off, k, &mut self.tex, &self.packs);
                            let ink = scene::Theme::light();
                            ui.painter().text(r.min + vec2(10.0, 164.0), egui::Align2::LEFT_CENTER, t.name, bold(13.0), ink.fg);
                            for (j, l) in scene::wrap(t.about, 11.0, false, cell.x - 20.0, 2).iter().enumerate() {
                                ui.painter().text(r.min + vec2(10.0, 181.0 + j as f32 * 14.0), egui::Align2::LEFT_CENTER, l, egui::FontId::proportional(11.0), ink.muted);
                            }
                            if resp.on_hover_text(t.group).clicked() {
                                pick = Some(i);
                            }
                        }
                    });
                }
            });
        });
        if let Some(i) = pick {
            let p = self.templates[i].page.clone();
            self.dialog = Dialog::None;
            self.add_page(p);
        } else if m.should_close() {
            self.dialog = Dialog::None;
        }
    }

    pub fn show_toast(&mut self, ctx: &egui::Context) {
        let Some((t, bad, at)) = &self.toast else { return };
        let life = if *bad { 9 } else { 4 };
        if at.elapsed().as_secs() >= life {
            self.toast = None;
            return;
        }
        let mut close = false;
        egui::Area::new("toast".into()).anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -46.0)).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::new().fill(if *bad { RED } else { Color32::from_rgb(38, 50, 66) }).corner_radius(12).inner_margin(egui::Margin::symmetric(16, 11)).show(ui, |ui| {
                ui.set_max_width(560.0);
                close = ui.add(egui::Label::new(RichText::new(t).color(Color32::WHITE)).wrap().sense(Sense::click())).clicked();
            });
        });
        if close {
            self.toast = None;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
    }
}

/// Editable region with a list to choose from.
fn region_box(ui: &mut egui::Ui, id: &str, r: &mut String) -> bool {
    let before = r.clone();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.add(field(r).desired_width(118.0));
        egui::ComboBox::from_id_salt(id).icon(chevron).width(24.0).height(320.0).selected_text("").show_ui(ui, |ui| {
            for x in crate::aws::REGIONS {
                ui.selectable_value(r, x.to_string(), *x);
            }
        });
    });
    *r != before
}

fn level_color(l: Level) -> Color32 {
    match l {
        Level::Error => RED,
        Level::Warning => AMBER,
        Level::Tip => BLUE,
    }
}

/// A clickable list entry. The click area sits behind the content, so buttons inside keep working.
fn card(ui: &mut egui::Ui, c: Color32, add: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    let r = ui.scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| {
        egui::Frame::new().inner_margin(egui::Margin { left: 18, right: 6, top: 5, bottom: 5 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;
            add(ui);
        });
    });
    let q = r.response.rect;
    ui.painter().circle_filled(pos2(q.left() + 7.0, q.top() + 14.0), 4.0, c);
    r.response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn color_row(ui: &mut egui::Ui, label: &str, c: &mut Option<Rgb>, start: Rgb) {
    ui.label(label);
    ui.horizontal(|ui| {
        let mut on = c.is_some();
        if tick(ui, &mut on, "").changed() {
            *c = on.then_some(start);
        }
        if let Some(v) = c {
            let mut a = [v.0, v.1, v.2];
            if ui.color_edit_button_srgb(&mut a).changed() {
                *v = Rgb(a[0], a[1], a[2]);
            }
        } else {
            ui.weak("automatic");
        }
    });
    ui.end_row();
}

/// Enough Markdown for chat answers: headings, bullets, bold, inline code and code blocks.
fn markdown(ui: &mut egui::Ui, s: &str) {
    let mut code: Option<String> = None;
    for l in s.lines() {
        if l.trim_start().starts_with("```") {
            match code.take() {
                Some(c) => {
                    egui::Frame::new().fill(ui.visuals().extreme_bg_color).inner_margin(6).corner_radius(4).show(ui, |ui| ui.add(egui::Label::new(RichText::new(c.trim_end()).monospace()).wrap()));
                }
                None => code = Some(String::new()),
            }
            continue;
        }
        if let Some(c) = &mut code {
            c.push_str(l);
            c.push('\n');
            continue;
        }
        let t = l.trim();
        if t.is_empty() {
            ui.add_space(3.0);
            continue;
        }
        let head = t.starts_with('#');
        let body = t.trim_start_matches('#').trim_start();
        let (bullet, body) = match body.strip_prefix("- ").or(body.strip_prefix("* ")) {
            Some(b) => (true, b),
            None => (false, body),
        };
        let mut job = egui::text::LayoutJob::default();
        let color = ui.visuals().text_color();
        let fmt = |f: egui::FontId| egui::TextFormat { font_id: f, color, ..Default::default() };
        if bullet {
            job.append("•  ", 0.0, fmt(egui::FontId::proportional(13.0)));
        }
        for (i, part) in body.split("**").enumerate() {
            for (j, bit) in part.split('`').enumerate() {
                let f = if head || i % 2 == 1 { bold(13.0) } else if j % 2 == 1 { egui::FontId::monospace(12.0) } else { egui::FontId::proportional(13.0) };
                job.append(bit, 0.0, fmt(f));
            }
        }
        ui.add(egui::Label::new(job).wrap().selectable(true));
    }
    if let Some(c) = code {
        ui.monospace(c);
    }
}

/// Find the current package on the vendor's own page and download it.
fn download_icons(c: Cloud) -> Result<std::path::PathBuf, String> {
    let (page, host, hint) = match c {
        Cloud::Aws => (icons::AWS_ICONS_URL, "https://d1.awsstatic.com/", "icon-package"),
        _ => (icons::AZURE_ICONS_URL, "https://arch-center.azureedge.net/", "icons"),
    };
    let help = format!("You can download the zip from {page} and use Icons > Import an icon pack.");
    let a = ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(180))).build().new_agent();
    let html = a.get(page).call().and_then(|mut r| r.body_mut().read_to_string()).map_err(|e| format!("Could not reach the vendor's icon page ({e}). {help}"))?;
    let url = icon_link(&html, host, hint).ok_or(format!("The vendor's page has changed and the download link was not found. {help}"))?;
    let data = a.get(&url).call().and_then(|mut r| r.body_mut().with_config().limit(200 << 20).read_to_vec()).map_err(|e| format!("The download failed ({e}). {help}"))?;
    let p = std::env::temp_dir().join(format!("infraloom-{}-{}.zip", if c == Cloud::Aws { "aws" } else { "azure" }, std::process::id()));
    std::fs::write(&p, data).map_err(|e| e.to_string())?;
    Ok(p)
}

/// First .zip link on the expected host whose file name matches.
pub fn icon_link(html: &str, host: &str, hint: &str) -> Option<String> {
    html.match_indices(host).find_map(|(i, _)| {
        let end = html[i..].find(['"', '\'', '<', ' ', ')', '\\', '&'])?;
        let u = &html[i..i + end];
        (u.ends_with(".zip") && u.rsplit('/').next()?.to_lowercase().contains(hint)).then(|| u.to_string())
    })
}
