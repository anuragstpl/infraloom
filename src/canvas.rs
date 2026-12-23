//! The drawing surface: painting, selection, dragging, connecting, inline editing.
use crate::app::{App, QuickAdd};
use crate::catalog::{self, Shape};
use crate::checks::Level;
use crate::icons::{self, Packs};
use crate::model::Rgb;
use crate::route;
use crate::scene::{self, HAlign, Prim, Theme};
use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, FontFamily, FontId, Key, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use std::collections::{HashMap, HashSet};

pub const ACCENT: Color32 = Color32::from_rgb(10, 124, 136);

#[derive(Clone, Copy)]
pub struct View {
    /// Page position at the canvas's top-left corner.
    pub origin: Pos2,
    pub zoom: f32,
}

impl Default for View {
    fn default() -> Self {
        View { origin: pos2(-60.0, -60.0), zoom: 1.0 }
    }
}

impl View {
    pub fn to_screen(&self, area: Rect, p: Pos2) -> Pos2 {
        area.min + (p - self.origin) * self.zoom
    }
    pub fn to_page(&self, area: Rect, p: Pos2) -> Pos2 {
        self.origin + (p - area.min) / self.zoom
    }
    pub fn rect(&self, area: Rect, r: Rect) -> Rect {
        Rect::from_min_max(self.to_screen(area, r.min), self.to_screen(area, r.max))
    }
    pub fn zoom_at(&mut self, area: Rect, at: Pos2, k: f32) {
        let p = self.to_page(area, at);
        self.zoom = (self.zoom * k).clamp(0.05, 6.0);
        self.origin = p - (at - area.min) / self.zoom;
    }
    pub fn fit(&mut self, area: Rect, b: Rect) {
        let b = b.expand(40.0);
        self.zoom = (area.width() / b.width()).min(area.height() / b.height()).clamp(0.05, 1.4);
        self.origin = b.center() - area.size() / 2.0 / self.zoom;
    }
}

#[derive(Default)]
pub enum Drag {
    #[default]
    None,
    Pan,
    Marquee(Pos2),
    /// Page position grabbed, total offset applied so far.
    Move { grab: Pos2, applied: Vec2 },
    Resize { id: String, corner: usize, start: Rect },
    Connect { from: String },
    Bend { edge: String, index: usize },
}

/// Rasterised icons by (name, colour, pixel size).
#[derive(Default)]
pub struct Textures(HashMap<(String, [u8; 3], u32), Option<egui::TextureHandle>>);

impl Textures {
    pub fn clear(&mut self) {
        self.0.clear();
    }
    fn get(&mut self, ctx: &egui::Context, packs: &Packs, key: &str, glyph: Option<Rgb>, px: f32) -> Option<egui::TextureId> {
        let size = [24u32, 32, 48, 64, 96, 128, 192, 256, 384].into_iter().find(|s| *s as f32 >= px).unwrap_or(512);
        let c = glyph.map_or([0; 3], |c| [c.0, c.1, c.2]);
        self.0
            .entry((key.to_string(), c, size))
            .or_insert_with(|| {
                let svg = match glyph {
                    Some(_) if key == "logo" => include_str!("../assets/logo.svg").to_string(),
                    Some(c) => icons::glyph_svg(key, c),
                    None => packs.icons.get(key)?.svg.clone(),
                };
                let rgba = icons::rasterize(&svg, size)?;
                let img = egui::ColorImage::from_rgba_premultiplied([size as usize; 2], &rgba);
                Some(ctx.load_texture(key, img, egui::TextureOptions::LINEAR))
            })
            .as_ref()
            .map(|t| t.id())
    }
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

/// Paint page primitives through a scale-and-offset transform.
pub fn paint(p: &egui::Painter, prims: &[Prim], origin: Pos2, at: Pos2, k: f32, tex: &mut Textures, packs: &Packs) {
    let clip = p.clip_rect().expand(20.0);
    let t = |q: Pos2| at + (q - origin) * k;
    let tr = |r: Rect| Rect::from_min_max(t(r.min), t(r.max));
    let ppp = p.ctx().pixels_per_point();
    let image = |id, r: Rect| {
        p.image(id, r, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
    };
    for prim in prims {
        match prim {
            Prim::Rect { rect, radius, fill, line } => {
                let r = tr(*rect);
                if !r.intersects(clip) {
                    continue;
                }
                let cr = CornerRadius::same((radius * k).clamp(0.0, 255.0) as u8);
                if let Some(f) = fill {
                    p.rect_filled(r, cr, *f);
                }
                if let Some(l) = line {
                    let s = Stroke::new((l.width * k).max(0.7), l.color);
                    if l.dashed {
                        let c = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                        p.extend(egui::Shape::dashed_line(&c, s, (6.0 * k).max(2.5), (4.0 * k).max(2.0)));
                    } else {
                        p.rect_stroke(r, cr, s, StrokeKind::Middle);
                    }
                }
            }
            Prim::Poly { pts, closed, fill, line } => {
                let mut q: Vec<Pos2> = pts.iter().map(|x| t(*x)).collect();
                if q.len() < 2 || !Rect::from_points(&q).expand(4.0).intersects(clip) {
                    continue;
                }
                if let Some(f) = fill {
                    // Fan from the centroid: right for every shape we draw, including clouds and stars.
                    let c = (q.iter().fold(Vec2::ZERO, |a, b| a + b.to_vec2()) / q.len() as f32).to_pos2();
                    let mut m = egui::Mesh::default();
                    m.colored_vertex(c, *f);
                    for v in &q {
                        m.colored_vertex(*v, *f);
                    }
                    let n = q.len() as u32;
                    for i in 0..n {
                        m.add_triangle(0, 1 + i, 1 + (i + 1) % n);
                    }
                    p.add(m);
                }
                if let Some(l) = line {
                    let s = Stroke::new((l.width * k).max(0.7), l.color);
                    if *closed && l.dashed {
                        q.push(q[0]);
                    }
                    if l.dashed {
                        p.extend(egui::Shape::dashed_line(&q, s, (6.0 * k).max(2.5), (4.0 * k).max(2.0)));
                    } else if *closed {
                        p.add(egui::Shape::closed_line(q, s));
                    } else {
                        p.add(egui::Shape::line(q, s));
                    }
                } else if let Some(f) = fill {
                    p.add(egui::Shape::closed_line(q, Stroke::new(0.6_f32, *f)));
                }
            }
            Prim::Text { pos, align, size, color, bold: b, text } => {
                let (at, sz) = (t(*pos), size * k);
                if sz < 3.2 || at.y < clip.top() || at.y > clip.bottom() || at.x < clip.left() - 600.0 || at.x > clip.right() + 600.0 {
                    continue;
                }
                let a = match align {
                    HAlign::Left => Align2::LEFT_CENTER,
                    HAlign::Center => Align2::CENTER_CENTER,
                    HAlign::Right => Align2::RIGHT_CENTER,
                };
                p.text(at, a, text, if *b { bold(sz) } else { FontId::proportional(sz) }, *color);
            }
            Prim::Glyph { rect, name, color } => {
                let r = tr(*rect);
                if r.intersects(clip) {
                    if let Some(id) = tex.get(p.ctx(), packs, name, Some(*color), r.width() * ppp) {
                        image(id, r);
                    }
                }
            }
            Prim::Pack { rect, key } => {
                let r = tr(*rect);
                if r.intersects(clip) {
                    if let Some(id) = tex.get(p.ctx(), packs, key, None, r.width() * ppp) {
                        image(id, r);
                    }
                }
            }
        }
    }
}

fn corners(r: Rect) -> [Pos2; 4] {
    [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()]
}

impl App {
    fn ports(&self, r: Rect) -> [Pos2; 4] {
        let d = 11.0;
        [pos2(r.left() - d, r.center().y), pos2(r.right() + d, r.center().y), pos2(r.center().x, r.top() - d), pos2(r.center().x, r.bottom() + d)]
    }

    /// Topmost visible node under a page position. Containers only react on their frame and header,
    /// so their inside behaves like empty canvas.
    fn node_at(&self, p: Pos2, inside_boxes: bool) -> Option<String> {
        let page = self.page();
        let shown = page.stand_ins();
        let vis = page.nodes.iter().rev().filter(|n| shown[&n.id] == n.id);
        let hit = |n: &&crate::model::Node| {
            if n.is_box() && !n.collapsed && !inside_boxes {
                let r = n.rect();
                let m = (6.0 / self.view.zoom).min(12.0);
                r.expand(m / 2.0).contains(p) && (p.y < r.top() + 34.0 || !r.shrink(m).contains(p))
            } else if catalog::shape_of(&n.kind) == Shape::Icon {
                let mut o = n.rect().expand(2.0);
                o.max.y += scene::caption_height(n);
                o.contains(p)
            } else {
                n.rect().contains(p)
            }
        };
        let (mut plain, mut boxed) = (None, None);
        for n in vis.filter(hit) {
            if n.is_box() {
                boxed.get_or_insert(n.id.clone());
            } else {
                plain.get_or_insert(n.id.clone());
            }
        }
        plain.or(boxed)
    }

    fn edge_at(&self, p: Pos2) -> Option<String> {
        let tol = 6.0 / self.view.zoom;
        self.routes
            .iter()
            .filter(|r| !r.pts.is_empty())
            .map(|r| {
                let e = &self.page().edges[r.edge];
                let w = scene::text_width(&e.label, 11.0, false).min(170.0) / 2.0;
                let on_label = !e.label.is_empty() && (p.x - r.label_at.x).abs() < w && (p.y - r.label_at.y).abs() < 9.0;
                (if on_label { 0.0 } else { route::distance(&r.pts, p) }, r.edge)
            })
            .filter(|d| d.0 < tol)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|d| self.page().edges[d.1].id.clone())
    }

    pub fn theme(&self) -> Theme {
        if self.settings.dark { Theme::dark() } else { Theme::light() }
    }

    pub fn canvas(&mut self, ui: &mut egui::Ui) {
        let (area, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        self.area = area;
        let ctx = ui.ctx().clone();
        if self.fit_next && area.width() > 100.0 {
            self.fit_next = false;
            if let Some(b) = self.page().bounds() {
                self.view.fit(area, b);
            }
        }
        if let Some(c) = self.center_on.take() {
            if !area.shrink(60.0).contains(self.view.to_screen(area, c)) {
                self.view.origin = c - area.size() / 2.0 / self.view.zoom;
            }
        }
        let theme = self.theme();
        let p = ui.painter_at(area);
        p.rect_filled(area, 0.0, theme.bg);
        if self.settings.grid {
            self.grid(&p, area, theme);
        }

        self.interact(ui, &resp, area);

        // Repaint cache: routing and primitives only change with the page.
        let big_drag = self.page().edges.len() > 120 && matches!(self.drag, Drag::Move { .. } | Drag::Resize { .. });
        let key = (self.rev, self.page_no, self.settings.dark, big_drag, self.packs_rev);
        if self.scene_key != Some(key) {
            self.routes = route::route_page(self.page(), big_drag);
            self.prims = scene::build(&self.doc.pages[self.page_no], &self.routes, theme, &self.packs);
            self.scene_key = Some(key);
        }
        paint(&p, &self.prims, self.view.origin, area.min, self.view.zoom, &mut self.tex, &self.packs);
        self.overlays(ui, &p, area, &resp);
        if self.settings.minimap && self.page().nodes.len() > 12 {
            self.minimap(ui, area);
        }
        self.inline_editor(ui, area);
        self.legend(ui, area);
        if self.page().nodes.is_empty() && self.quick.is_none() {
            self.empty_state(ui, area);
        }
        if !matches!(self.drag, Drag::None) {
            ctx.request_repaint();
        }
    }

    fn grid(&self, p: &egui::Painter, area: Rect, t: Theme) {
        let mut step = 20.0;
        while step * self.view.zoom < 14.0 {
            step *= 2.0;
        }
        let c = if t.dark { Color32::from_rgb(38, 43, 52) } else { Color32::from_rgb(214, 219, 227) };
        let o = self.view.origin;
        let mut x = (o.x / step).floor() * step;
        while (x - o.x) * self.view.zoom < area.width() {
            let mut y = (o.y / step).floor() * step;
            while (y - o.y) * self.view.zoom < area.height() {
                p.circle_filled(self.view.to_screen(area, pos2(x, y)), 1.0, c);
                y += step;
            }
            x += step;
        }
    }

    fn interact(&mut self, ui: &egui::Ui, resp: &egui::Response, area: Rect) {
        let ctx = ui.ctx();
        let (ptr, mods, scroll, zoom, space) = ctx.input(|i| (i.pointer.latest_pos(), i.modifiers, i.smooth_scroll_delta, i.zoom_delta(), i.key_down(Key::Space)));
        let typing = ctx.wants_keyboard_input();
        if let Some(at) = ptr.filter(|_| resp.contains_pointer()) {
            if (zoom - 1.0).abs() > 1e-3 {
                self.view.zoom_at(area, at, zoom);
            } else if scroll != Vec2::ZERO {
                self.view.origin -= scroll / self.view.zoom;
            }
        }
        // Dropping a component dragged from the library.
        if let Some(kind) = self.new_kind.clone() {
            if ctx.input(|i| i.pointer.any_released()) {
                self.new_kind = None;
                if let Some(at) = ptr.filter(|p| area.contains(*p) && resp.contains_pointer()) {
                    let at = self.view.to_page(area, at);
                    let id = self.add_node(&kind, at, None);
                    self.select_only(&id);
                }
            } else if let Some(at) = ptr {
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                let layer = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("ghost")));
                let mut b = scene::Builder { theme: self.theme(), packs: &self.packs, out: vec![] };
                let s = if catalog::shape_of(&kind) == Shape::Icon { vec2(56.0, 56.0) * self.view.zoom.clamp(0.5, 1.5) } else { vec2(90.0, 60.0) };
                b.preview(&kind, Rect::from_center_size(at, s));
                let prims = b.out;
                paint(&layer, &prims, Pos2::ZERO, Pos2::ZERO, 1.0, &mut self.tex, &self.packs);
            }
            return;
        }
        let Some(at) = ptr else { return };
        let page_at = self.view.to_page(area, at);

        if resp.drag_started() {
            let start = ctx.input(|i| i.pointer.press_origin()).unwrap_or(at);
            let s = self.view.to_page(area, start);
            self.commit_edit();
            let pan = resp.dragged_by(PointerButton::Middle) || resp.dragged_by(PointerButton::Secondary) || (space && !typing);
            self.drag = if pan {
                Drag::Pan
            } else if let Some((edge, index)) = self.bend_at(area, start) {
                Drag::Bend { edge, index }
            } else if let Some((id, corner)) = self.handle_at(area, start) {
                let start = self.page().node(&id).unwrap().rect();
                Drag::Resize { id, corner, start }
            } else if let Some(from) = self.port_at(area, start) {
                Drag::Connect { from }
            } else if let Some(id) = self.node_at(s, false) {
                if !self.sel.contains(&id) {
                    if !mods.shift && !mods.command {
                        self.clear_selection();
                    }
                    self.sel.insert(id);
                }
                if mods.alt {
                    // Alt-drag copies.
                    let clip = self.page().extract(&self.sel);
                    self.page_mut().insert(&clip, Vec2::ZERO);
                }
                Drag::Move { grab: s, applied: Vec2::ZERO }
            } else {
                if !mods.shift {
                    self.clear_selection();
                }
                Drag::Marquee(s)
            };
        }

        self.guides.clear();
        match std::mem::take(&mut self.drag) {
            Drag::Pan => {
                self.view.origin -= ctx.input(|i| i.pointer.delta()) / self.view.zoom;
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                self.drag = Drag::Pan;
            }
            Drag::Move { grab, applied } => {
                let want = self.snapped(page_at - grab, applied, mods.command);
                let step = want - applied;
                if step != Vec2::ZERO {
                    let ids: HashSet<String> = self.sel.iter().filter(|i| self.page().node(i).is_some_and(|n| !n.locked)).cloned().collect();
                    self.page_mut().translate(&ids, step);
                    self.touch();
                }
                self.drag = Drag::Move { grab, applied: want };
            }
            Drag::Resize { id, corner, start } => {
                let q = if self.settings.snap { pos2((page_at.x / 10.0).round() * 10.0, (page_at.y / 10.0).round() * 10.0) } else { page_at };
                let c = corners(start);
                let anchor = c[(corner + 2) % 4];
                let icon = self.page().node(&id).is_some_and(|n| catalog::shape_of(&n.kind) == Shape::Icon);
                let mut r = Rect::from_two_pos(anchor, q);
                if icon {
                    // Vendor icons must keep their proportions.
                    let s = r.width().max(r.height()).max(24.0);
                    let dir = vec2(if q.x < anchor.x { -s } else { s }, if q.y < anchor.y { -s } else { s });
                    r = Rect::from_two_pos(anchor, anchor + dir);
                }
                if r.width() >= 16.0 && r.height() >= 16.0 {
                    if let Some(n) = self.page_mut().node_mut(&id) {
                        (n.x, n.y, n.w, n.h) = (r.left(), r.top(), r.width(), r.height());
                    }
                    self.touch();
                }
                self.drag = Drag::Resize { id, corner, start };
            }
            Drag::Bend { edge, index } => {
                let q = if self.settings.snap { [(page_at.x / 10.0).round() * 10.0, (page_at.y / 10.0).round() * 10.0] } else { [page_at.x, page_at.y] };
                if let Some(e) = self.page_mut().edge_mut(&edge) {
                    if index < e.waypoints.len() {
                        e.waypoints[index] = q;
                    }
                }
                self.touch();
                self.drag = Drag::Bend { edge, index };
            }
            d => self.drag = d,
        }

        if resp.drag_stopped() || (!ctx.input(|i| i.pointer.any_down()) && !matches!(self.drag, Drag::None)) {
            match std::mem::take(&mut self.drag) {
                Drag::Move { applied, .. } if applied != Vec2::ZERO => {
                    let ids = self.sel.clone();
                    self.page_mut().reparent(&ids);
                    self.touch();
                }
                Drag::Resize { .. } => {
                    // Enlarging a container adopts whatever is now inside it.
                    let ids: HashSet<String> = self.page().nodes.iter().map(|n| n.id.clone()).filter(|i| !self.sel.contains(i)).collect();
                    let page = self.page_mut();
                    for i in ids {
                        page.reparent(&HashSet::from([i]));
                    }
                    self.touch();
                }
                Drag::Marquee(s) => {
                    let r = Rect::from_two_pos(s, page_at);
                    if r.width() * self.view.zoom > 3.0 || r.height() * self.view.zoom > 3.0 {
                        let page = self.page();
                        let shown = page.stand_ins();
                        let hits: Vec<String> = page
                            .nodes
                            .iter()
                            .filter(|n| shown[&n.id] == n.id && if n.is_box() { r.contains_rect(n.rect()) } else { r.contains(n.rect().center()) })
                            .map(|n| n.id.clone())
                            .collect();
                        self.sel.extend(hits);
                    }
                }
                Drag::Connect { from } => match self.node_at(page_at, false).or_else(|| self.node_at(page_at, true).filter(|n| !self.page().descendants(n).contains(&from))) {
                    Some(to) if to != from => {
                        let id = self.page_mut().connect(&from, &to, "");
                        self.clear_selection();
                        self.sel_edges.insert(id);
                        self.touch();
                    }
                    Some(_) => {}
                    None => self.quick = Some(QuickAdd { at: page_at, from: Some(from), ..Default::default() }),
                },
                _ => {}
            }
        }

        if resp.clicked() || resp.secondary_clicked() {
            self.commit_edit();
            let keep = mods.shift || mods.command;
            let node = self.node_at(page_at, false);
            let edge = if node.is_none() { self.edge_at(page_at) } else { None };
            let already = node.as_ref().is_some_and(|n| self.sel.contains(n));
            if !keep && !(resp.secondary_clicked() && already) {
                self.clear_selection();
            }
            if let Some(n) = node {
                if keep && already && resp.clicked() {
                    self.sel.remove(&n);
                } else {
                    self.sel.insert(n);
                }
            } else if let Some(e) = edge {
                self.sel_edges.insert(e);
            }
            self.menu_at = page_at;
        }
        if resp.double_clicked() {
            if let Some(id) = self.node_at(page_at, false) {
                if self.page().node(&id).is_some_and(|n| n.collapsed) {
                    self.toggle_collapse(&id);
                } else {
                    self.begin_edit(&id);
                }
            } else if let Some(e) = self.edge_at(page_at) {
                self.begin_edit(&e);
            } else {
                self.quick = Some(QuickAdd { at: page_at, ..Default::default() });
            }
        }
        resp.context_menu(|ui| self.context_menu(ui));

        if matches!(self.drag, Drag::None) && resp.hovered() {
            self.hover = self.node_at(page_at, false).or_else(|| self.hover.take().filter(|h| self.page().node(h).is_some_and(|n| n.rect().expand(18.0 / self.view.zoom).contains(page_at))));
            let icon = if let Some((_, c)) = self.handle_at(area, at) {
                if c % 2 == 0 { egui::CursorIcon::ResizeNwSe } else { egui::CursorIcon::ResizeNeSw }
            } else if self.port_at(area, at).is_some() {
                egui::CursorIcon::Crosshair
            } else if self.bend_hint(area, at).is_some() {
                egui::CursorIcon::Grab
            } else if self.node_at(page_at, false).is_some() {
                egui::CursorIcon::Move
            } else if self.edge_at(page_at).is_some() {
                egui::CursorIcon::PointingHand
            } else {
                egui::CursorIcon::Default
            };
            ctx.set_cursor_icon(icon);
        }
    }

    /// Move offset adjusted to line up with neighbours, or to the grid.
    fn snapped(&mut self, raw: Vec2, applied: Vec2, free: bool) -> Vec2 {
        if !self.settings.snap || free {
            return raw;
        }
        let page = self.page();
        let mut moving = self.sel.clone();
        for s in &self.sel {
            moving.extend(page.descendants(s));
        }
        let Some(lead) = self.sel.iter().filter_map(|s| page.node(s)).min_by(|a, b| a.id.cmp(&b.id)) else { return raw };
        let r = lead.rect().translate(raw - applied);
        let tol = 6.0 / self.view.zoom;
        let view = Rect::from_min_size(self.view.origin, self.area.size() / self.view.zoom);
        let (mut bx, mut by) = ((tol, 0.0, None), (tol, 0.0, None));
        for o in page.nodes.iter().filter(|o| !moving.contains(&o.id) && o.parent == lead.parent && view.intersects(o.rect())) {
            let q = o.rect();
            for (a, b) in [(r.center().x, q.center().x), (r.left(), q.left()), (r.right(), q.right())] {
                if (b - a).abs() < bx.0 {
                    bx = ((b - a).abs(), b - a, Some([pos2(b, r.top().min(q.top()) - 10.0), pos2(b, r.bottom().max(q.bottom()) + 10.0)]));
                }
            }
            for (a, b) in [(r.center().y, q.center().y), (r.top(), q.top()), (r.bottom(), q.bottom())] {
                if (b - a).abs() < by.0 {
                    by = ((b - a).abs(), b - a, Some([pos2(r.left().min(q.left()) - 10.0, b), pos2(r.right().max(q.right()) + 10.0, b)]));
                }
            }
        }
        let grid = |v: f32| (v / 10.0).round() * 10.0;
        let dx = if bx.2.is_some() { bx.1 } else { grid(r.left()) - r.left() };
        let dy = if by.2.is_some() { by.1 } else { grid(r.top()) - r.top() };
        self.guides.extend([bx.2, by.2].into_iter().flatten());
        raw + vec2(dx, dy)
    }

    fn handle_at(&self, area: Rect, at: Pos2) -> Option<(String, usize)> {
        if self.sel.len() != 1 {
            return None;
        }
        let n = self.page().node(self.sel.iter().next()?).filter(|n| !n.collapsed && !n.locked)?;
        corners(self.view.rect(area, n.rect()).expand(3.0)).iter().position(|c| c.distance(at) < 8.0).map(|i| (n.id.clone(), i))
    }

    fn port_at(&self, area: Rect, at: Pos2) -> Option<String> {
        let n = self.page().node(self.hover.as_ref()?)?;
        self.ports(self.view.rect(area, n.rect())).iter().any(|p| p.distance(at) < 9.0).then(|| n.id.clone())
    }

    /// Handles of the selected connector: existing bends, and midpoints that create one.
    fn bends(&self) -> Option<(String, Vec<Pos2>, Vec<(usize, Pos2)>)> {
        if self.sel_edges.len() != 1 || !self.sel.is_empty() {
            return None;
        }
        let id = self.sel_edges.iter().next()?;
        let e = self.page().edges.iter().find(|e| e.id == *id)?;
        let r = self.routes.iter().find(|r| self.page().edges.get(r.edge).is_some_and(|x| x.id == *id))?;
        if self.page().node(&e.from)?.kind == "uml.lifeline" {
            return None;
        }
        let way: Vec<Pos2> = e.waypoints.iter().map(|p| pos2(p[0], p[1])).collect();
        let mut stops = vec![*r.pts.first()?];
        stops.extend(&way);
        stops.push(*r.pts.last()?);
        let mids = if way.is_empty() { vec![(0, r.pts[r.pts.len() / 2 - usize::from(r.pts.len() > 2)] + (r.pts[r.pts.len() / 2] - r.pts[r.pts.len() / 2 - usize::from(r.pts.len() > 2)]) * 0.5)] } else { stops.windows(2).enumerate().map(|(i, w)| (i, w[0] + (w[1] - w[0]) * 0.5)).collect() };
        Some((id.clone(), way, mids))
    }
    fn bend_hint(&self, area: Rect, at: Pos2) -> Option<(String, usize, bool, Pos2)> {
        let (id, way, mids) = self.bends()?;
        let near = |p: &Pos2| self.view.to_screen(area, *p).distance(at) < 8.0;
        if let Some(i) = way.iter().position(near) {
            return Some((id, i, false, way[i]));
        }
        mids.iter().find(|m| near(&m.1)).map(|m| (id, m.0, true, m.1))
    }
    fn bend_at(&mut self, area: Rect, at: Pos2) -> Option<(String, usize)> {
        let (id, i, new, p) = self.bend_hint(area, at)?;
        if new {
            self.page_mut().edge_mut(&id)?.waypoints.insert(i, [p.x, p.y]);
            self.touch();
        }
        Some((id, i))
    }

    fn overlays(&mut self, ui: &egui::Ui, p: &egui::Painter, area: Rect, resp: &egui::Response) {
        let v = self.view;
        let page = &self.doc.pages[self.page_no];
        let accent = if self.settings.dark { Color32::from_rgb(60, 199, 214) } else { ACCENT };
        for r in &self.routes {
            if page.edges.get(r.edge).is_some_and(|e| self.sel_edges.contains(&e.id)) {
                let q: Vec<Pos2> = r.pts.iter().map(|x| v.to_screen(area, *x)).collect();
                p.add(egui::Shape::line(q, Stroke::new((1.6 * v.zoom).max(1.0) + 4.0, accent.gamma_multiply(0.35))));
            }
        }
        for n in page.nodes.iter().filter(|n| self.sel.contains(&n.id)) {
            p.rect_stroke(v.rect(area, n.rect()).expand(3.0), if n.is_box() { 12.0 * v.zoom + 3.0 } else { 10.0 }, Stroke::new(1.8_f32, accent), StrokeKind::Middle);
        }
        // Problems found by the design checks or the live comparison.
        let shown = page.stand_ins();
        for n in page.nodes.iter().filter(|n| shown[&n.id] == n.id) {
            let level = self.issues.iter().filter(|i| i.node.as_ref() == Some(&n.id) && i.level != Level::Tip).map(|i| i.level).min();
            let (c, sign) = match (self.drift_mark.get(&n.id), level) {
                (Some(m), _) => *m,
                (_, Some(Level::Error)) => (Color32::from_rgb(214, 48, 49), '!'),
                (_, Some(_)) => (Color32::from_rgb(224, 142, 11), '!'),
                _ => continue,
            };
            let r = v.rect(area, n.rect());
            let at = r.right_top();
            if sign == '×' && r.intersects(area) {
                // Drawn but not running: frame it like something still to be built.
                let q = r.expand(5.0);
                let c4 = [q.left_top(), q.right_top(), q.right_bottom(), q.left_bottom(), q.left_top()];
                p.extend(egui::Shape::dashed_line(&c4, Stroke::new(2.0_f32, c), 6.0, 4.0));
            }
            if area.contains(at) {
                let k = (7.0 * v.zoom.sqrt()).clamp(4.0, 9.0);
                p.circle(at, k, c, Stroke::new(1.5_f32, Color32::WHITE));
                let ink = Stroke::new((k * 0.24).max(1.0), Color32::WHITE);
                match sign {
                    // Drawn rather than typed, so they do not depend on a font.
                    '✓' => {
                        p.add(egui::Shape::line(vec![at + vec2(-0.45, 0.02) * k, at + vec2(-0.12, 0.38) * k, at + vec2(0.48, -0.34) * k], ink));
                    }
                    '×' => {
                        p.line_segment([at + vec2(-0.35, -0.35) * k, at + vec2(0.35, 0.35) * k], ink);
                        p.line_segment([at + vec2(0.35, -0.35) * k, at + vec2(-0.35, 0.35) * k], ink);
                    }
                    s if k > 5.0 => {
                        p.text(at, Align2::CENTER_CENTER, s, bold(k * 1.5), Color32::WHITE);
                    }
                    _ => {}
                }
            }
        }
        if self.sel.len() == 1 {
            if let Some(n) = page.node(self.sel.iter().next().unwrap()).filter(|n| !n.collapsed && !n.locked) {
                for c in corners(v.rect(area, n.rect()).expand(3.0)) {
                    p.rect(Rect::from_center_size(c, Vec2::splat(8.0)), 3.0, Color32::WHITE, Stroke::new(1.4_f32, accent), StrokeKind::Middle);
                }
            }
        }
        if let Some((_, way, mids)) = self.bends() {
            for w in way {
                p.circle(v.to_screen(area, w), 5.0, Color32::WHITE, Stroke::new(1.6_f32, accent));
            }
            for m in mids {
                p.circle(v.to_screen(area, m.1), 4.0, accent.gamma_multiply(0.55), Stroke::new(1.0_f32, Color32::WHITE));
            }
        }
        if let (Some(h), Drag::None) = (&self.hover, &self.drag) {
            if let Some(n) = page.node(h).filter(|_| resp.hovered()) {
                for c in self.ports(v.rect(area, n.rect())) {
                    p.circle(c, 5.0, Color32::WHITE, Stroke::new(2.0_f32, accent));
                }
            }
        }
        for g in &self.guides {
            p.line_segment([v.to_screen(area, g[0]), v.to_screen(area, g[1])], Stroke::new(1.0_f32, Color32::from_rgb(214, 51, 132)));
        }
        let Some(at) = ui.input(|i| i.pointer.latest_pos()) else { return };
        match &self.drag {
            Drag::Marquee(s) => {
                let r = Rect::from_two_pos(v.to_screen(area, *s), at);
                p.rect(r, 0.0, accent.gamma_multiply(0.1), Stroke::new(1.0_f32, accent), StrokeKind::Inside);
            }
            Drag::Connect { from } => {
                if let Some(n) = page.node(from) {
                    p.arrow(v.rect(area, n.rect()).center(), at - v.rect(area, n.rect()).center(), Stroke::new(2.0_f32, accent));
                }
                if let Some(t) = self.node_at(v.to_page(area, at), false).filter(|t| t != from).and_then(|t| page.node(&t)) {
                    p.rect_stroke(v.rect(area, t.rect()).expand(5.0), 12.0, Stroke::new(2.5_f32, accent), StrokeKind::Middle);
                }
            }
            Drag::Move { .. } => {
                // Show which container will receive the selection.
                if let Some(n) = self.sel.iter().next().and_then(|s| page.node(s)) {
                    let mut skip = self.sel.clone();
                    for s in &self.sel {
                        skip.extend(page.descendants(s));
                    }
                    let c = if n.is_box() { n.rect().min + vec2(12.0, 12.0) } else { n.rect().center() };
                    if let Some(t) = page.container_at(c, &skip).filter(|t| n.parent.as_ref() != Some(t)).and_then(|t| page.node(&t)) {
                        p.rect_stroke(v.rect(area, t.rect()), 12.0 * v.zoom, Stroke::new(2.5_f32, accent), StrokeKind::Middle);
                    }
                }
            }
            _ => {}
        }
    }

    fn minimap(&mut self, ui: &mut egui::Ui, area: Rect) {
        let Some(b) = self.page().bounds() else { return };
        let b = b.expand(30.0);
        let k = (190.0 / b.width()).min(130.0 / b.height());
        let r = Rect::from_min_size(area.right_bottom() - b.size() * k - vec2(12.0, 12.0), b.size() * k);
        let resp = ui.interact(r, ui.id().with("minimap"), Sense::click_and_drag());
        if resp.dragged() || resp.clicked() {
            if let Some(q) = resp.interact_pointer_pos() {
                self.view.origin = b.min + (q - r.min) / k - area.size() / 2.0 / self.view.zoom;
            }
        }
        let t = self.theme();
        let p = ui.painter_at(r.expand(2.0));
        p.rect(r, 10.0, t.surface, Stroke::new(1.0_f32, crate::app::look(t.dark).line), StrokeKind::Inside);
        let page = self.page();
        let shown = page.stand_ins();
        for n in page.nodes.iter().filter(|n| shown[&n.id] == n.id) {
            let q = Rect::from_min_max(r.min + (n.rect().min - b.min) * k, r.min + (n.rect().max - b.min) * k);
            let c = catalog::color_of(&n.kind).color();
            if n.is_box() {
                p.rect_stroke(q, 0.0, Stroke::new(0.8_f32, c.gamma_multiply(0.7)), StrokeKind::Middle);
            } else {
                p.rect_filled(q, 1.0, c.gamma_multiply(0.85));
            }
        }
        let view = Rect::from_min_size(r.min + (self.view.origin - b.min) * k, area.size() / self.view.zoom * k);
        p.rect_stroke(view, 0.0, Stroke::new(1.5_f32, ACCENT), StrokeKind::Inside);
    }

    pub fn begin_edit(&mut self, id: &str) {
        let page = self.page();
        let text = page.node(id).map(|n| n.label.clone()).filter(|_| self.sel.contains(id) || self.sel_edges.is_empty()).or_else(|| page.edges.iter().find(|e| e.id == id).map(|e| e.label.clone()));
        if let Some(t) = text {
            self.edit = Some((id.to_string(), t, true));
        }
    }

    pub fn commit_edit(&mut self) {
        let Some((id, text, _)) = self.edit.take() else { return };
        let edge = self.sel_edges.contains(&id);
        let page = self.page_mut();
        if let Some(e) = page.edge_mut(&id).filter(|_| edge) {
            e.label = text;
        } else if let Some(n) = page.node_mut(&id) {
            n.label = text;
        }
        self.touch();
    }

    fn inline_editor(&mut self, ui: &mut egui::Ui, area: Rect) {
        let Some((id, mut text, fresh)) = self.edit.clone() else { return };
        let z = self.view.zoom;
        let page = self.page();
        let edge = self.sel_edges.contains(&id);
        let r = if edge {
            let Some(r) = self.routes.iter().find(|r| page.edges.get(r.edge).is_some_and(|e| e.id == id)) else { return };
            Rect::from_center_size(self.view.to_screen(area, r.label_at), vec2(170.0, 26.0))
        } else {
            let Some(n) = page.node(&id) else { return };
            let q = self.view.rect(area, n.rect());
            match catalog::shape_of(&n.kind) {
                Shape::Icon => Rect::from_center_size(pos2(q.center().x, q.bottom() + 12.0 * z), vec2((130.0 * z).max(150.0), 26.0)),
                Shape::Box => Rect::from_min_size(q.min + vec2(28.0 * z, 3.0), vec2((q.width() - 40.0 * z).clamp(140.0, 320.0), 26.0)),
                Shape::Vector => Rect::from_center_size(q.center(), vec2((q.width() - 10.0).max(130.0), (q.height() - 10.0).clamp(26.0, 90.0))),
            }
        };
        let tall = r.height() > 40.0;
        let te = if tall { egui::TextEdit::multiline(&mut text) } else { egui::TextEdit::singleline(&mut text) };
        let resp = ui.put(r, te.horizontal_align(egui::Align::Center).font(FontId::proportional((13.0 * z).clamp(12.0, 22.0))));
        if fresh {
            resp.request_focus();
            if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), resp.id) {
                st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()))));
                st.store(ui.ctx(), resp.id);
            }
        }
        let (esc, enter) = ui.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::Enter) && !i.modifiers.shift));
        self.edit = Some((id, if tall && enter { text.trim_end_matches('\n').to_string() } else { text }, false));
        if esc {
            self.edit = None;
        } else if enter || (resp.lost_focus() && !fresh) {
            self.commit_edit();
        }
    }
}
