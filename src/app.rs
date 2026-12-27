//! Fenster, Übersicht, Prozesstabelle und Dialoge.

use crate::actions;
use crate::info::{self, SharedStore, Store};
use crate::lang::{set_english, tr};
use crate::rows::{self, *};
use crate::sampler::{self, Cmd, Key, Shared, Snapshot};
use crate::settings::Settings;
use crate::theme::{self, *};
use crate::trf;
use eframe::egui::{self, *};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Metric {
    Cpu,
    Ram,
    Gpu,
    Disk,
    Net,
}

#[derive(Default)]
struct History {
    cpu: Series,
    ram: Series,
    gpu: Series,
    read: Series,
    write: Series,
    down: Series,
    up: Series,
}

/// Verlauf eines Prozesses: CPU, RAM, GPU, Datenträger.
pub type ProcHistory = [Series; 4];

struct Confirm {
    title: String,
    keys: Vec<Key>,
}

struct Toast {
    text: String,
    ok: bool,
    at: Instant,
}

pub struct App {
    shared: Shared,
    store: SharedStore,
    tx: Sender<Cmd>,
    snap: Arc<Snapshot>,
    history: History,
    pub(crate) proc_history: HashMap<Key, ProcHistory>,
    textures: HashMap<String, TextureHandle>,
    pub(crate) cpu_name: String,
    gpu_name: String,
    pub(crate) set: Settings,
    paused: bool,
    admin: bool,
    glass: bool,

    panel: Option<Metric>,
    view: View,
    filter: Filter,
    search: String,
    sort: Col,
    descending: bool,
    expanded: HashSet<RowId>,
    collapsed: HashSet<Key>,
    pub(crate) selected: Option<RowId>,
    confirm: Option<Confirm>,
    toast: Option<Toast>,
    scroll_to_selected: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::setup(&cc.egui_ctx);
        let glass = theme::enable_glass(cc);
        let set = Settings::load();
        set_english(set.english);
        let admin = actions::is_admin();
        if admin {
            actions::enable_debug_privilege();
        }

        let shared: Shared = Arc::new(Mutex::new(None));
        let store: SharedStore = Arc::new(Mutex::new(Store::default()));
        let (tx, rx) = channel();
        let (s, ctx, ms) = (shared.clone(), cc.egui_ctx.clone(), set.interval);
        std::thread::spawn(move || sampler::run(s, rx, ms, || ctx.request_repaint()));
        let (s, st, ctx) = (shared.clone(), store.clone(), cc.egui_ctx.clone());
        std::thread::spawn(move || info::run(s, st, || ctx.request_repaint()));

        Self {
            shared,
            store,
            tx,
            snap: Arc::default(),
            history: History::default(),
            proc_history: HashMap::new(),
            textures: HashMap::new(),
            cpu_name: crate::win::reg_string(
                r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
                "ProcessorNameString",
            )
            .unwrap_or_else(|| tr("Prozessor", "Processor").into()),
            gpu_name: sampler::gpu_adapter()
                .map_or_else(|| tr("Grafikkarte", "Graphics card").into(), |g| g.0),
            set,
            paused: false,
            admin,
            glass,
            panel: Some(Metric::Ram),
            view: View::Groups,
            filter: Filter::All,
            search: String::new(),
            sort: Col::Ram,
            descending: true,
            expanded: HashSet::new(),
            collapsed: HashSet::new(),
            selected: None,
            confirm: None,
            toast: None,
            scroll_to_selected: false,
        }
    }

    pub(crate) fn interval(&self) -> f32 {
        self.set.interval as f32 / 1000.0
    }

    /// Übernimmt eine neue Messung in Anzeige und Verläufe.
    fn receive(&mut self) {
        let Some(new) = self.shared.lock().unwrap().clone() else { return };
        if new.seq == self.snap.seq {
            return;
        }
        let h = &mut self.history;
        push(&mut h.cpu, new.cpu.total);
        push(&mut h.ram, new.mem.used as f32);
        push(&mut h.gpu, new.gpu.total);
        push(&mut h.read, new.disks.iter().map(|d| d.read).sum::<f64>() as f32);
        push(&mut h.write, new.disks.iter().map(|d| d.write).sum::<f64>() as f32);
        push(&mut h.down, new.nets.iter().map(|n| n.down).sum::<f64>() as f32);
        push(&mut h.up, new.nets.iter().map(|n| n.up).sum::<f64>() as f32);
        let alive: HashSet<Key> = new.procs.iter().map(|p| p.key()).collect();
        self.proc_history.retain(|k, _| alive.contains(k));
        for p in &new.procs {
            let h = self.proc_history.entry(p.key()).or_default();
            push(&mut h[0], p.cpu);
            push(&mut h[1], p.ram as f32);
            push(&mut h[2], p.gpu);
            push(&mut h[3], (p.read + p.write) as f32);
        }
        self.snap = new;
        if let Some(id @ (RowId::Proc(_) | RowId::Group(_))) = &self.selected
            && rows::members(&self.snap, id).is_empty()
        {
            self.selected = None;
        }
    }

    pub(crate) fn say(&mut self, ok: bool, text: impl Into<String>) {
        self.toast = Some(Toast { text: text.into(), ok, at: Instant::now() });
    }

    pub(crate) fn ask_kill(&mut self, id: &RowId, title: &str) {
        let keys: Vec<Key> = rows::members(&self.snap, id).iter().map(|p| p.key()).collect();
        if !keys.is_empty() {
            self.confirm = Some(Confirm { title: title.into(), keys });
        }
    }

    pub(crate) fn texture(&mut self, ctx: &Context, st: &Store, path: &str) -> Option<TextureId> {
        if let Some(t) = self.textures.get(path) {
            return Some(t.id());
        }
        let icon = st.icons.get(path)?;
        let img = ColorImage::from_rgba_unmultiplied(icon.size, &icon.rgba);
        let t = ctx.load_texture(path, img, TextureOptions::LINEAR);
        let id = t.id();
        self.textures.insert(path.to_owned(), t);
        Some(id)
    }
}

impl eframe::App for App {
    fn clear_color(&self, _: &Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.set.save();
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.receive();
        let snap = self.snap.clone();
        let store = self.store.clone();
        let st = store.lock().unwrap();
        let ctx = ui.ctx().clone();

        // Ohne Systemmenü muss das Programm Alt+F4 selbst auswerten.
        if ctx.input(|i| i.modifiers.alt && i.key_pressed(egui::Key::F4)) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }

        let full = ctx.viewport_rect();
        // Ohne Acryl muss der Hintergrund fast deckend sein, sonst scheint der Desktop scharf durch.
        let opacity = if self.glass { self.set.tint } else { self.set.tint.max(0.94) };
        backdrop(ui.painter(), full, opacity);
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if !maximized {
            resize_edges(&ctx, full);
        }

        let pad = 14.0;
        let mut y = full.top();
        let mut strip = |h: f32, gap: f32| {
            let r = Rect::from_min_max(pos2(full.left() + pad, y), pos2(full.right() - pad, y + h));
            y += h + gap;
            r
        };
        let title = strip(46.0, 2.0);
        let cards = strip(92.0, 10.0);
        let open = ctx.animate_bool_with_time(ui.scope_id().with("panel"), self.panel.is_some(), 0.16);
        let detail = strip(204.0 * open, 10.0 * open);
        let tools = strip(30.0, 10.0);
        let body = Rect::from_min_max(pos2(full.left() + pad, y), full.max - vec2(pad, pad));

        self.title_bar(ui, title, maximized);
        self.cards(ui, cards, &snap);
        if let Some(panel) = self.panel
            && open > 0.98
        {
            glass(ui.painter(), detail, 14, 0.9);
            self.metric_panel(ui, detail.shrink2(vec2(18.0, 14.0)), panel, &snap);
        }
        self.toolbar(ui, tools, &snap);

        let mut table = body;
        if let Some(sel) = self.selected.clone() {
            let w = 348.0f32.min(body.width() * 0.45);
            let side = Rect::from_min_max(pos2(body.right() - w, body.top()), body.max);
            table.max.x = side.left() - 10.0;
            glass(ui.painter(), side, 14, 1.0);
            self.details(ui, side.shrink2(vec2(16.0, 14.0)), &sel, &snap, &st);
        }
        glass(ui.painter(), table, 14, 0.75);
        self.table(ui, table.shrink2(vec2(6.0, 4.0)), &snap, &st);

        self.confirm_dialog(&ctx);
        self.draw_toast(&ctx, full);
    }
}

/// Das Fenster hat keinen Windows-Rahmen, also das Ziehen an den Kanten selbst anbieten.
fn resize_edges(ctx: &Context, r: Rect) {
    let Some(p) = ctx.input(|i| i.pointer.interact_pos()) else { return };
    let e = 5.0;
    let (l, t) = (p.x < r.left() + e, p.y < r.top() + e);
    let (ri, b) = (p.x > r.right() - e, p.y > r.bottom() - e);
    use viewport::ResizeDirection as D;
    let (dir, cursor) = match (l, ri, t, b) {
        (true, _, true, _) => (D::NorthWest, CursorIcon::ResizeNwSe),
        (_, true, true, _) => (D::NorthEast, CursorIcon::ResizeNeSw),
        (true, _, _, true) => (D::SouthWest, CursorIcon::ResizeNeSw),
        (_, true, _, true) => (D::SouthEast, CursorIcon::ResizeNwSe),
        (true, ..) => (D::West, CursorIcon::ResizeHorizontal),
        (_, true, ..) => (D::East, CursorIcon::ResizeHorizontal),
        (_, _, true, _) => (D::North, CursorIcon::ResizeVertical),
        (_, _, _, true) => (D::South, CursorIcon::ResizeVertical),
        _ => return,
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
    }
}

impl App {
    fn title_bar(&mut self, ui: &mut Ui, rect: Rect, maximized: bool) {
        let ctx = ui.ctx().clone();
        let drag = ui.interact(rect, ui.scope_id().with("drag"), Sense::click_and_drag());
        if drag.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        }
        let p = ui.painter();
        // Kleines Logo: zwei versetzte Scheiben.
        let c = pos2(rect.left() + 12.0, rect.center().y + 2.0);
        p.rect_filled(Rect::from_center_size(c + vec2(-2.5, -2.5), vec2(13.0, 13.0)), 4, alpha(CPU, 0.9));
        p.rect(
            Rect::from_center_size(c + vec2(2.5, 2.5), vec2(13.0, 13.0)),
            4,
            alpha(HIDDEN, 0.75),
            Stroke::new(1.0, white(110)),
            StrokeKind::Inside,
        );
        text(
            p,
            pos2(rect.left() + 32.0, c.y),
            Align2::LEFT_CENTER,
            "Better Process Explorer",
            semi(15.0),
            TEXT,
            260.0,
        );

        // Fensterknöpfe
        let mut x = rect.right() + 4.0;
        for (icon, what) in [
            (icons::CLOSE, 0),
            (if maximized { icons::RESTORE } else { icons::MAXIMIZE }, 1),
            (icons::MINIMIZE, 2),
        ] {
            let r = Rect::from_min_size(pos2(x - 38.0, rect.top() + 9.0), vec2(36.0, 30.0));
            x = r.left();
            let resp = ui.interact(r, ui.scope_id().with(("win", what)), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(r, 8, if what == 0 { DANGER } else { white(34) });
            }
            ui.painter().text(r.center(), Align2::CENTER_CENTER, icon, icon_font(10.5), TEXT);
            if resp.clicked() {
                ctx.send_viewport_cmd(match what {
                    0 => ViewportCommand::Close,
                    1 => ViewportCommand::Maximized(!maximized),
                    _ => ViewportCommand::Minimized(true),
                });
            }
        }

        let area = Rect::from_min_max(
            pos2(rect.left() + 180.0, rect.top() + 9.0),
            pos2(x - 10.0, rect.top() + 39.0),
        );
        ui.scope_builder(
            UiBuilder::new().max_rect(area).layout(Layout::right_to_left(Align::Center)),
            |ui| {
                let gear = button(ui, icons::SETTINGS, "", None, false).on_hover_text(tr("Einstellungen", "Settings"));
                Popup::menu(&gear).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                    ui.set_width(250.0);
                    ui.label(rich(tr("Aktualisieren alle", "Update every"), 12.0, TEXT2));
                    let opts = [(500, tr("0,5 s", "0.5 s")), (1000, "1 s"), (2000, "2 s"), (5000, "5 s")];
                    if segmented(ui, &mut self.set.interval, &opts) {
                        let _ = self.tx.send(Cmd::Interval(self.set.interval));
                    }
                    ui.add_space(6.0);
                    ui.label(rich(tr("Sprache", "Language"), 12.0, TEXT2));
                    if segmented(ui, &mut self.set.english, &[(false, "Deutsch"), (true, "English")]) {
                        set_english(self.set.english);
                        self.set.save();
                    }
                    ui.add_space(6.0);
                    ui.label(rich(tr("Tönung des Glases", "Glass tint"), 12.0, TEXT2));
                    ui.spacing_mut().slider_width = 230.0;
                    ui.add(Slider::new(&mut self.set.tint, 0.2..=1.0).show_value(false));
                    if !self.glass {
                        ui.label(rich(tr("Der Glas-Effekt braucht Windows 11 (22H2 oder neuer).", "The glass effect needs Windows 11 (22H2 or later)."), 11.5, TEXT3));
                    }
                });
                let (icon, tip) = if self.paused {
                    (icons::PLAY, tr("Messung fortsetzen", "Resume monitoring"))
                } else {
                    (icons::PAUSE, tr("Messung anhalten", "Pause monitoring"))
                };
                if button(ui, icon, "", None, self.paused).on_hover_text(tip).clicked() {
                    self.paused = !self.paused;
                    let _ = self.tx.send(Cmd::Pause(self.paused));
                }
                if self.admin {
                    ui.label(rich("Administrator", 12.0, TEXT3));
                } else if button(ui, icons::SHIELD, tr("Als Admin neu starten", "Restart as admin"), None, false)
                    .on_hover_text(
                        tr("Zeigt auch bei Windows-Diensten Pfad und Benutzer und erlaubt, Prozesse anderer Nutzer zu beenden.", "Also shows path and user for Windows services and lets you end processes of other users."),
                    )
                    .clicked()
                {
                    if actions::restart_as_admin() {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    } else {
                        self.say(false, tr("Neustart als Administrator wurde abgebrochen", "Restart as administrator was cancelled"));
                    }
                }
            },
        );
    }

    fn cards(&mut self, ui: &mut Ui, rect: Rect, s: &Snapshot) {
        let h = &self.history;
        let m = &s.mem;
        let read: f64 = s.disks.iter().map(|d| d.read).sum();
        let write: f64 = s.disks.iter().map(|d| d.write).sum();
        let down: f64 = s.nets.iter().map(|n| n.down).sum();
        let up: f64 = s.nets.iter().map(|n| n.up).sum();
        let busiest = s.disks.iter().max_by(|a, b| a.active.total_cmp(&b.active));
        let sum = |a: &Series, b: &Series| a.iter().zip(b).map(|(a, b)| a + b).collect::<Series>();
        let top = |s: &Series| nice_max(s.iter().copied().fold(0.0, f32::max));
        let (disk, net) = (sum(&h.read, &h.write), sum(&h.down, &h.up));

        let cards = [
            (
                Metric::Cpu,
                "CPU",
                CPU,
                percent(s.cpu.total),
                trf!(
                    "{} GHz · {} Prozesse",
                    "{} GHz · {} processes",
                    decimal(s.cpu.mhz / 1000.0, 1),
                    s.procs.len()
                ),
                &h.cpu,
                100.0,
            ),
            (
                Metric::Ram,
                "RAM",
                RAM,
                whole_percent(m.used as f64 / m.total.max(1) as f64 * 100.0),
                if rect.width() < 1080.0 {
                    trf!("{} von {}", "{} of {}", bytes(m.used as f64), bytes(m.total as f64))
                } else {
                    trf!("{} belegt von {}", "{} in use of {}", bytes(m.used as f64), bytes(m.total as f64))
                },
                &h.ram,
                m.total as f32,
            ),
            (
                Metric::Gpu,
                "GPU",
                GPU,
                percent(s.gpu.total),
                trf!(
                    "{} von {} VRAM",
                    "{} of {} VRAM",
                    bytes(s.gpu.vram_used as f64),
                    bytes(s.gpu.vram_total as f64)
                ),
                &h.gpu,
                100.0,
            ),
            (
                Metric::Disk,
                if rect.width() < 1080.0 { "Disk" } else { tr("Datenträger", "Disk") },
                DISK,
                rate(read + write),
                busiest.map_or_else(String::new, |d| {
                    trf!("{} {} aktiv", "{} {} active", d.name, percent(d.active))
                }),
                &disk,
                top(&disk),
            ),
            (
                Metric::Net,
                tr("Netzwerk", "Network"),
                NET,
                rate(down + up),
                format!("↓ {}   ↑ {}", rate(down), rate(up)),
                &net,
                top(&net),
            ),
        ];
        let gap = 10.0;
        let w = (rect.width() - gap * 4.0) / 5.0;
        for (i, (metric, name, color, value, sub, data, max)) in cards.into_iter().enumerate() {
            let r = Rect::from_min_size(rect.min + vec2(i as f32 * (w + gap), 0.0), vec2(w, rect.height()));
            let resp = ui
                .interact(r, ui.scope_id().with(("card", i)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let on = self.panel == Some(metric);
            let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || on, 0.14);
            let p = ui.painter_at(r);
            glass(&p, r, 14, 1.0 + 0.5 * t);
            let second = (metric == Metric::Ram && self.set.show_hidden)
                .then(|| trf!("{} versteckt", "{} hidden", bytes(m.hidden as f64)));
            // Mit zweiter Textzeile beginnt der Verlauf tiefer, damit die Linie nicht durch den Text läuft.
            let plot_top = if second.is_some() { 66.0 } else { 46.0 };
            let plot = Rect::from_min_max(pos2(r.left() + 1.0, r.top() + plot_top), r.max - vec2(1.0, 6.0));
            area(&p.with_clip_rect(r.shrink(1.0)), plot, data, max, alpha(color, 0.75), 0.30);
            if on {
                p.rect_stroke(r, 14, Stroke::new(1.4, alpha(color, 0.9)), StrokeKind::Inside);
            }
            p.circle_filled(pos2(r.left() + 18.0, r.top() + 20.0), 4.0, color);
            let big = if w < 190.0 { 15.0 } else { 18.0 };
            let v = text(
                &p,
                pos2(r.right() - 14.0, r.top() + 20.0),
                Align2::RIGHT_CENTER,
                value,
                semi(big),
                TEXT,
                w * 0.65,
            );
            let room = v.left() - r.left() - 34.0;
            text(
                &p,
                pos2(r.left() + 28.0, r.top() + 20.0),
                Align2::LEFT_CENTER,
                name,
                font(12.5),
                TEXT2,
                room,
            );
            text(
                &p,
                pos2(r.left() + 14.0, r.top() + 42.0),
                Align2::LEFT_CENTER,
                sub,
                font(11.5),
                TEXT2,
                w - 28.0,
            );
            if let Some(second) = second {
                text(
                    &p,
                    pos2(r.left() + 14.0, r.top() + 58.0),
                    Align2::LEFT_CENTER,
                    second,
                    font(11.5),
                    TEXT2,
                    w - 28.0,
                );
            }
            if resp.clicked() {
                self.panel = if on { None } else { Some(metric) };
            }
        }
    }

    fn metric_panel(&mut self, ui: &mut Ui, r: Rect, metric: Metric, s: &Snapshot) {
        let iv = self.interval();
        let h = &self.history;
        let split = r.left() + r.width() * 0.58;
        let left = Rect::from_min_max(r.min, pos2(split - 14.0, r.bottom()));
        let right = Rect::from_min_max(pos2(split + 14.0, r.top()), r.max);
        let title = |ui: &Ui, r: Rect, a: &str, b: &str| {
            let t = text(ui.painter(), r.min, Align2::LEFT_TOP, a, semi(13.5), TEXT, r.width());
            let w = r.right() - t.right() - 10.0;
            text(
                ui.painter(),
                pos2(t.right() + 10.0, t.bottom() - 1.0),
                Align2::LEFT_BOTTOM,
                b,
                font(11.5),
                TEXT3,
                w,
            );
        };
        let plot = Rect::from_min_max(left.min + vec2(0.0, 26.0), left.max);
        let byte_max = |a: &Series, b: &Series| nice_max(a.iter().chain(b).copied().fold(0.0, f32::max));
        let as_percent = |v: f32| percent(v);
        let as_rate = |v: f32| rate(v as f64);
        let p = ui.painter().clone();
        // Zeile rechts: Name, Balken, Wert
        let bar = |i: usize, name: &str, share: f32, color: Color32, value: String| {
            let y = right.top() + 36.0 + i as f32 * 23.0;
            text(&p, pos2(right.left(), y), Align2::LEFT_CENTER, name, font(12.5), TEXT2, 118.0);
            let track =
                Rect::from_min_max(pos2(right.left() + 126.0, y - 4.0), pos2(right.right() - 128.0, y + 4.0));
            meter(&p, track, share, color);
            text(&p, pos2(right.right(), y), Align2::RIGHT_CENTER, value, font(12.5), TEXT, 124.0);
        };
        match metric {
            Metric::Cpu => {
                title(ui, left, tr("Prozessor", "Processor"), &self.cpu_name);
                chart(ui, plot, &[Line { name: "CPU", color: CPU, data: &h.cpu }], 100.0, &as_percent, iv);
                title(
                    ui,
                    right,
                    tr("Kerne", "Cores"),
                    &trf!("{} logische Prozessoren", "{} logical processors", s.cpu.cores.len()),
                );
                let area = Rect::from_min_max(right.min + vec2(0.0, 28.0), right.max - vec2(0.0, 44.0));
                let slot = area.width() / s.cpu.cores.len().max(1) as f32;
                for (i, v) in s.cpu.cores.iter().enumerate() {
                    let w = (slot - 4.0).clamp(2.0, 22.0);
                    let x = area.left() + slot * (i as f32 + 0.5);
                    let track =
                        Rect::from_min_max(pos2(x - w / 2.0, area.top()), pos2(x + w / 2.0, area.bottom()));
                    p.rect_filled(track, 4, white(14));
                    let mut fill = track;
                    fill.min.y = track.bottom() - (track.height() * v / 100.0).max(2.0);
                    p.rect_filled(fill, 4, CPU);
                    ui.interact(track, ui.scope_id().with(("core", i)), Sense::hover()).on_hover_text(trf!(
                        "Kern {i}: {}",
                        "Core {i}: {}",
                        percent(*v)
                    ));
                }
                let up = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() } / 1000;
                let facts = [
                    (tr("Prozesse", "Processes"), count(s.procs.len() as u32)),
                    ("Threads", count(s.threads)),
                    ("Handles", count(s.handles)),
                    (tr("Läuft seit", "Uptime"), duration(up)),
                ];
                for (i, (k, v)) in facts.into_iter().enumerate() {
                    let x = right.left() + right.width() / 4.0 * i as f32;
                    let w = right.width() / 4.0 - 6.0;
                    text(&p, pos2(x, right.bottom() - 18.0), Align2::LEFT_BOTTOM, k, font(11.5), TEXT3, w);
                    text(&p, pos2(x, right.bottom()), Align2::LEFT_BOTTOM, v, semi(13.0), TEXT, w);
                }
            }
            Metric::Ram => self.ram_panel(ui, left, right, s),
            Metric::Gpu => {
                title(ui, left, tr("Grafikkarte", "Graphics card"), &self.gpu_name);
                chart(ui, plot, &[Line { name: "GPU", color: GPU, data: &h.gpu }], 100.0, &as_percent, iv);
                title(ui, right, tr("Speicher und Aufgaben", "Memory and workloads"), "");
                let g = &s.gpu;
                let vram = g.vram_used as f32 / g.vram_total.max(1) as f32;
                bar(
                    0,
                    tr("Eigener Speicher", "Dedicated"),
                    vram,
                    GPU,
                    format!("{} / {}", bytes(g.vram_used as f64), bytes(g.vram_total as f64)),
                );
                let half = s.mem.total.max(1) as f32 / 2.0;
                bar(
                    1,
                    tr("Geliehen vom RAM", "Borrowed from RAM"),
                    g.shared_used as f32 / half,
                    GPU,
                    bytes(g.shared_used as f64),
                );
                for (i, (name, v)) in g.engines.iter().take(4).enumerate() {
                    bar(i + 2, engine_name(name), v / 100.0, GPU, percent(*v));
                }
            }
            Metric::Disk => {
                title(
                    ui,
                    left,
                    tr("Datenträger", "Disk"),
                    tr("alle Laufwerke zusammen", "all drives combined"),
                );
                let lines = [
                    Line { name: tr("Lesen", "Read"), color: DISK, data: &h.read },
                    Line { name: tr("Schreiben", "Write"), color: SECOND, data: &h.write },
                ];
                chart(ui, plot, &lines, byte_max(&h.read, &h.write), &as_rate, iv);
                title(
                    ui,
                    right,
                    tr("Aktive Zeit", "Active time"),
                    tr("100 % = voll ausgelastet", "100% = fully busy"),
                );
                for (i, d) in s.disks.iter().take(6).enumerate() {
                    bar(
                        i,
                        &d.name,
                        d.active / 100.0,
                        DISK,
                        format!("{} · {}", percent(d.active), rate(d.read + d.write)),
                    );
                }
            }
            Metric::Net => {
                title(
                    ui,
                    left,
                    tr("Netzwerk", "Network"),
                    tr("alle Anschlüsse zusammen", "all adapters combined"),
                );
                let lines = [
                    Line { name: tr("Empfangen", "Receive"), color: NET, data: &h.down },
                    Line { name: tr("Senden", "Send"), color: SECOND, data: &h.up },
                ];
                chart(ui, plot, &lines, byte_max(&h.down, &h.up), &as_rate, iv);
                title(ui, right, tr("Anschlüsse", "Adapters"), "");
                for (i, n) in s.nets.iter().take(5).enumerate() {
                    let y = right.top() + 36.0 + i as f32 * 24.0;
                    let v = format!("↓ {}   ↑ {}", rate(n.down), rate(n.up));
                    let t =
                        text(&p, pos2(right.right(), y), Align2::RIGHT_CENTER, v, font(12.5), TEXT, 240.0);
                    let w = t.left() - right.left() - 12.0;
                    text(&p, pos2(right.left(), y), Align2::LEFT_CENTER, &n.name, font(12.5), TEXT2, w);
                }
            }
        }
    }

    fn ram_panel(&mut self, ui: &mut Ui, left: Rect, right: Rect, s: &Snapshot) {
        let m = &s.mem;
        let p = ui.painter().clone();
        let t = text(
            &p,
            left.min,
            Align2::LEFT_TOP,
            tr("Wohin geht dein RAM?", "Where does your RAM go?"),
            semi(13.5),
            TEXT,
            left.width(),
        );
        let reserved = m.installed.saturating_sub(m.total);
        let sub = trf!("{} von {} belegt", "{} of {} in use", bytes(m.used as f64), bytes(m.total as f64));
        text(
            &p,
            pos2(t.right() + 10.0, t.bottom() - 1.0),
            Align2::LEFT_BOTTOM,
            sub,
            font(11.5),
            TEXT3,
            220.0,
        );

        let mut parts = vec![(
            tr("Programme", "Programs"),
            RAM,
            m.programs,
            tr(
                "Gehört eindeutig einem Prozess. Das ist die Summe der RAM-Spalte in der Tabelle.",
                "Belongs to exactly one process. This is the sum of the RAM column in the table.",
            )
            .to_owned(),
        )];
        if self.set.show_hidden {
            parts.push((
                tr("Versteckt", "Hidden"),
                HIDDEN,
                m.hidden,
                tr("Belegt, taucht aber bei keinem Prozess auf: Windows-Kern, Treiber, komprimierter und geteilter Speicher.", "In use, but not shown by any process: Windows kernel, drivers, compressed and shared memory.").into(),
            ));
        } else {
            parts.push((
                tr("Sonstiges", "Other"),
                Color32::from_rgb(160, 168, 196),
                m.hidden,
                tr(
                    "Belegt, aber keinem Prozess zugeordnet. Mit \"Verstecktes RAM\" unten aufschlüsseln.",
                    "In use, but not assigned to any process. Use \"Hidden RAM\" below to break it down.",
                )
                .into(),
            ));
        }
        parts.push((
            "Cache",
            Color32::from_rgb(104, 113, 146),
            m.standby,
            tr("Zuletzt benutzte Dateien. Windows gibt diesen Speicher sofort frei, wenn ihn ein Programm braucht.", "Recently used files. Windows frees this memory immediately when a program needs it.").into(),
        ));
        parts.push((
            tr("Frei", "Free"),
            Color32::from_rgb(64, 71, 98),
            m.free,
            trf!(
                "Völlig ungenutzt. Weitere {} sind für Hardware reserviert.",
                "Completely unused. Another {} is reserved for hardware.",
                bytes(reserved as f64)
            ),
        ));

        let bar = Rect::from_min_size(left.min + vec2(0.0, 36.0), vec2(left.width(), 28.0));
        let usable = bar.width() - 2.0 * (parts.len() - 1) as f32;
        let total = m.total.max(1) as f32;
        let mut x = bar.left();
        let col = left.width() / parts.len() as f32;
        let last = parts.len() - 1;
        for (i, (name, color, size, hint)) in parts.into_iter().enumerate() {
            let w = (usable * size as f32 / total).max(2.0).min(bar.right() - x);
            let seg = Rect::from_min_size(pos2(x, bar.top()), vec2(w, bar.height()));
            x += w + 2.0;
            let (a, b) = (if i == 0 { 6 } else { 1 }, if i == last { 6 } else { 1 });
            p.rect_filled(seg, CornerRadius { nw: a, sw: a, ne: b, se: b }, color);

            let key = Rect::from_min_size(
                pos2(left.left() + col * i as f32, bar.bottom() + 16.0),
                vec2(col - 8.0, 40.0),
            );
            p.rect_filled(Rect::from_min_size(key.min + vec2(0.0, 3.0), vec2(10.0, 10.0)), 3, color);
            text(&p, key.min + vec2(16.0, 0.0), Align2::LEFT_TOP, name, font(12.0), TEXT2, col - 24.0);
            text(
                &p,
                key.min + vec2(16.0, 18.0),
                Align2::LEFT_TOP,
                bytes(size as f64),
                semi(15.0),
                TEXT,
                col - 24.0,
            );
            let tip = format!(
                "{name}: {} ({})\n{hint}",
                bytes(size as f64),
                whole_percent((size as f32 / total * 100.0) as f64)
            );
            for (r, what) in [(seg, "seg"), (key, "key")] {
                ui.interact(r, ui.scope_id().with(("ram", i, what)), Sense::hover()).on_hover_text(&tip);
            }
        }
        let commit = m.commit as f32 / m.commit_limit.max(1) as f32;
        let y = left.bottom() - 8.0;
        let label = text(
            &p,
            pos2(left.left(), y),
            Align2::LEFT_CENTER,
            tr("Zugesagter Speicher", "Committed memory"),
            font(12.0),
            TEXT2,
            140.0,
        );
        let value = trf!("{} von {}", "{} of {}", bytes(m.commit as f64), bytes(m.commit_limit as f64));
        let v = text(&p, pos2(left.right(), y), Align2::RIGHT_CENTER, value, font(12.0), TEXT, 170.0);
        meter(
            &p,
            Rect::from_min_max(pos2(label.right() + 12.0, y - 3.0), pos2(v.left() - 12.0, y + 3.0)),
            commit,
            RAM,
        );
        ui.interact(
            Rect::from_min_max(pos2(left.left(), y - 10.0), pos2(left.right(), y + 10.0)),
            ui.scope_id().with("commit"),
            Sense::hover(),
        )
        .on_hover_text(tr("RAM plus Auslagerungsdatei, die Windows den Programmen versprochen hat. Ist die Grenze erreicht, stürzen Programme ab.", "RAM plus page file that Windows has promised to programs. Programs crash once the limit is reached."));

        if !self.set.show_hidden {
            text(
                &p,
                right.min,
                Align2::LEFT_TOP,
                tr("Verstecktes RAM", "Hidden RAM"),
                semi(13.5),
                TEXT,
                right.width(),
            );
            let area = Rect::from_min_max(right.min + vec2(0.0, 30.0), right.max);
            ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
                ui.label(rich(
                    trf!(
                        "{} sind belegt, ohne dass ein Prozess sie anzeigt.",
                        "{} is in use without any process showing it.",
                        bytes(m.hidden as f64)
                    ),
                    12.5,
                    TEXT2,
                ));
                ui.add_space(4.0);
                if button(ui, icons::EYE, tr("Einblenden", "Show"), Some(HIDDEN), false).clicked() {
                    self.set.show_hidden = true;
                }
            });
            return;
        }
        let t = text(
            &p,
            right.min,
            Align2::LEFT_TOP,
            tr("Verstecktes RAM", "Hidden RAM"),
            semi(13.5),
            TEXT,
            right.width(),
        );
        text(
            &p,
            pos2(t.right() + 10.0, t.bottom() - 1.0),
            Align2::LEFT_BOTTOM,
            trf!("{}, die kein Prozess anzeigt", "{} that no process shows", bytes(m.hidden as f64)),
            font(11.5),
            TEXT3,
            right.right() - t.right() - 10.0,
        );
        let max = m.hidden_parts.iter().map(|p| p.bytes).max().unwrap_or(1).max(1) as f32;
        for (i, (idx, part)) in rows::sorted_parts(s).into_iter().enumerate() {
            let y = right.top() + 35.0 + i as f32 * 21.5;
            text(&p, pos2(right.left(), y), Align2::LEFT_CENTER, part.name.get(), font(12.0), TEXT2, 160.0);
            let track =
                Rect::from_min_max(pos2(right.left() + 168.0, y - 4.0), pos2(right.right() - 64.0, y + 4.0));
            meter(&p, track, part.bytes as f32 / max, HIDDEN);
            text(
                &p,
                pos2(right.right(), y),
                Align2::RIGHT_CENTER,
                bytes(part.bytes as f64),
                font(12.0),
                TEXT,
                62.0,
            );
            let row = Rect::from_min_max(pos2(right.left(), y - 10.0), pos2(right.right(), y + 10.0));
            ui.interact(row, ui.scope_id().with(("part", idx)), Sense::hover())
                .on_hover_text(part.hint.get());
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, rect: Rect, s: &Snapshot) {
        ui.scope_builder(
            UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)),
            |ui| {
                let (r, _) = ui.allocate_exact_size(
                    vec2((rect.width() * 0.22).clamp(150.0, 280.0), 30.0),
                    Sense::hover(),
                );
                ui.painter().rect(
                    r,
                    9,
                    Color32::from_black_alpha(60),
                    Stroke::new(1.0, white(28)),
                    StrokeKind::Inside,
                );
                ui.painter().text(
                    r.left_center() + vec2(17.0, 0.0),
                    Align2::CENTER_CENTER,
                    icons::SEARCH,
                    icon_font(12.0),
                    TEXT3,
                );
                let field = Rect::from_min_max(r.min + vec2(30.0, 5.0), r.max - vec2(8.0, 4.0));
                let edit = ui.put(
                    field,
                    TextEdit::singleline(&mut self.search)
                        .id(egui::Id::unique("search"))
                        .frame(Frame::NONE)
                        .background_color(Color32::TRANSPARENT)
                        .hint_text(tr("Name, Fenster, Dienst oder PID", "Name, window, service or PID"))
                        .desired_width(field.width()),
                );
                if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F)) {
                    edit.request_focus();
                }
                segmented(
                    ui,
                    &mut self.filter,
                    &[
                        (Filter::All, tr("Alle", "All")),
                        (Filter::Apps, "Apps"),
                        (Filter::Background, tr("Hintergrund", "Background")),
                        (Filter::Windows, "Windows"),
                    ],
                );
                segmented(
                    ui,
                    &mut self.view,
                    &[
                        (View::Groups, tr("Gruppiert", "Grouped")),
                        (View::Tree, tr("Baum", "Tree")),
                        (View::List, tr("Liste", "List")),
                    ],
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let on = self.set.show_hidden;
                    let label = trf!("Verstecktes RAM  {}", "Hidden RAM  {}", bytes(s.mem.hidden as f64));
                    let icon = if on { icons::EYE } else { icons::HIDDEN };
                    let tip = if on {
                        tr("Versteckten RAM wieder ausblenden", "Hide the hidden RAM again")
                    } else {
                        tr(
                            "Versteckten RAM als eigene Zeile und Spalte einfügen",
                            "Add hidden RAM as its own row and column",
                        )
                    };
                    if button(ui, icon, &label, on.then_some(HIDDEN), false).on_hover_text(tip).clicked() {
                        self.set.show_hidden = !on;
                        if on && matches!(self.selected, Some(RowId::Hidden | RowId::Part(_))) {
                            self.selected = None;
                        }
                        if on && self.sort == Col::Hidden {
                            self.sort = Col::Ram;
                        }
                    }
                });
            },
        );
    }

    fn table(&mut self, ui: &mut Ui, rect: Rect, snap: &Snapshot, st: &Store) {
        let rows = rows::build(
            snap,
            st,
            &rows::Options {
                view: self.view,
                filter: self.filter,
                search: &self.search,
                sort: self.sort,
                descending: self.descending,
                show_hidden: self.set.show_hidden,
                expanded: &self.expanded,
                collapsed: &self.collapsed,
            },
        );

        // Spalten von rechts nach links, bei wenig Platz fallen unwichtige weg.
        let disk_tip = if snap.disk_exact {
            tr("Lesen und Schreiben auf Datenträgern", "Reads and writes on disks")
        } else {
            tr(
                "Alles, was der Prozess liest und schreibt, auch Netzwerk. Reine Datenträgerwerte liefert diese Windows-Version nur mit Adminrechten.",
                "Everything the process reads and writes, including network. This Windows version only provides pure disk values with admin rights.",
            )
        };
        let disk_name =
            if snap.disk_exact { tr("Datenträger", "Disk") } else { tr("Lesen/Schreiben", "Read/Write") };
        let mut cols = vec![
            (
                Col::Cpu,
                "CPU",
                72.0,
                tr("Anteil an der gesamten Rechenleistung", "Share of total processing power"),
            ),
            (
                Col::Ram,
                "RAM",
                86.0,
                tr(
                    "RAM, der nur diesem Prozess gehört (wie im Task-Manager)",
                    "RAM that belongs only to this process (as in Task Manager)",
                ),
            ),
        ];
        if self.set.show_hidden {
            cols.push((
                Col::Hidden,
                tr("Versteckt", "Hidden"),
                92.0,
                tr("Reserviert, aber in der RAM-Spalte nicht sichtbar: ausgelagert, komprimiert oder noch nie benutzt", "Reserved, but not visible in the RAM column: paged out, compressed or never used yet"),
            ));
        }
        cols.push((
            Col::Gpu,
            "GPU",
            72.0,
            tr("Auslastung der am stärksten genutzten Grafikeinheit", "Load of the busiest GPU engine"),
        ));
        if rect.width() > 800.0 {
            cols.push((
                Col::Vram,
                "VRAM",
                86.0,
                tr("Belegter Speicher auf der Grafikkarte", "Memory in use on the graphics card"),
            ));
        }
        if rect.width() > 620.0 {
            cols.push((Col::Disk, disk_name, 120.0, disk_tip));
        }
        if rect.width() > 890.0 {
            cols.push((Col::Pid, "PID", 70.0, tr("Prozessnummer", "Process number")));
        }
        let mut edges = Vec::new();
        let mut x = rect.right() - 12.0;
        for c in cols.iter().rev() {
            edges.push((c.0, x - c.2, x));
            x -= c.2;
        }
        edges.reverse();
        let name_right = x - 8.0;

        // Kopfzeile
        let head = Rect::from_min_size(rect.min, vec2(rect.width(), 32.0));
        let all = std::iter::once((Col::Name, "Name", "", head.left() + 12.0, name_right))
            .chain(cols.iter().zip(&edges).map(|(c, e)| (c.0, c.1, c.3, e.1, e.2)));
        for (col, label, tip, l, r) in all {
            let cell = Rect::from_min_max(pos2(l, head.top()), pos2(r, head.bottom()));
            let mut resp = ui.interact(cell, ui.scope_id().with(("head", label)), Sense::click());
            if !tip.is_empty() {
                resp = resp.on_hover_text(tip);
            }
            let active = self.sort == col;
            let color = if active || resp.hovered() { TEXT } else { TEXT3 };
            let f = if active { semi(12.0) } else { font(12.0) };
            let p = ui.painter();
            let arrow = if self.descending { icons::DOWN } else { icons::UP };
            let y = cell.center().y;
            if col == Col::Name {
                let t = text(p, pos2(l, y), Align2::LEFT_CENTER, label, f, color, r - l);
                if active {
                    p.text(pos2(t.right() + 10.0, y), Align2::CENTER_CENTER, arrow, icon_font(8.0), color);
                }
            } else {
                let t = text(p, pos2(r - 8.0, y), Align2::RIGHT_CENTER, label, f, color, r - l - 8.0);
                if active {
                    p.text(pos2(t.left() - 9.0, y), Align2::CENTER_CENTER, arrow, icon_font(8.0), color);
                }
            }
            if resp.clicked() {
                if active {
                    self.descending = !self.descending;
                } else {
                    self.sort = col;
                    self.descending = !matches!(col, Col::Name | Col::Pid);
                }
            }
        }
        ui.painter().hline(rect.shrink(6.0).x_range(), head.bottom(), Stroke::new(1.0, white(24)));

        self.keyboard(ui, &rows);

        const H: f32 = 34.0;
        let list = Rect::from_min_max(pos2(rect.left(), head.bottom() + 1.0), rect.max);
        if rows.is_empty() {
            let msg = if snap.procs.is_empty() {
                tr("Messung läuft …", "Measuring …")
            } else {
                tr("Kein Prozess passt zu Suche und Filter", "No process matches search and filter")
            };
            ui.painter().text(list.center(), Align2::CENTER_CENTER, msg, font(13.5), TEXT3);
            return;
        }
        // Skala der Farbhinterlegung: der größte Wert je Spalte, mit sinnvoller Untergrenze.
        let procs = rows.iter().filter(|r| !matches!(r.id, RowId::Hidden | RowId::Part(_)));
        let mut top = Values {
            cpu: 25.0,
            ram: 1 << 30,
            hidden: 1 << 30,
            gpu: 25.0,
            vram: 1 << 30,
            read: 2e7,
            write: 0.0,
        };
        for r in procs {
            top.cpu = top.cpu.max(r.v.cpu);
            top.ram = top.ram.max(r.v.ram);
            top.hidden = top.hidden.max(r.v.hidden);
            top.gpu = top.gpu.max(r.v.gpu);
            top.vram = top.vram.max(r.v.vram);
            top.read = top.read.max(r.v.read + r.v.write);
        }

        ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut area = ScrollArea::vertical().auto_shrink(false).id_salt("rows");
            if std::mem::take(&mut self.scroll_to_selected)
                && let Some(i) = rows.iter().position(|r| Some(&r.id) == self.selected.as_ref())
            {
                let offset = ui.data(|d| d.get_temp::<f32>(egui::Id::unique("offset"))).unwrap_or(0.0);
                let (a, b) = (i as f32 * H, (i + 1) as f32 * H);
                if a < offset {
                    area = area.vertical_scroll_offset(a);
                } else if b > offset + list.height() {
                    area = area.vertical_scroll_offset(b - list.height());
                }
            }
            let out = area.show_rows(ui, H, rows.len(), |ui, range| {
                for row in &rows[range] {
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), H), Sense::hover());
                    self.row(ui, r, row, &edges, name_right, &top, st);
                }
            });
            ui.data_mut(|d| d.insert_temp(egui::Id::unique("offset"), out.state.clamped_offset().y));
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        row: &Row,
        edges: &[(Col, f32, f32)],
        name_right: f32,
        top: &Values,
        st: &Store,
    ) {
        let resp = ui.interact(r, ui.scope_id().with(("row", &row.id)), Sense::click());
        let selected = self.selected.as_ref() == Some(&row.id);
        let special = matches!(row.id, RowId::Hidden | RowId::Part(_));
        let texture = row.icon.as_ref().and_then(|path| self.texture(ui.ctx(), st, path));
        let p = ui.painter().clone();
        let bg = r.shrink2(vec2(2.0, 1.0));
        if selected {
            p.rect(bg, 8, alpha(CPU, 0.24), Stroke::new(1.0, alpha(CPU, 0.6)), StrokeKind::Inside);
        } else if resp.hovered() {
            p.rect_filled(bg, 8, white(16));
        } else if row.id == RowId::Hidden {
            p.rect_filled(bg, 8, alpha(HIDDEN, 0.10));
        }

        let y = r.center().y;
        let mut x = r.left() + 8.0 + row.depth as f32 * 18.0;
        if let Some(open) = row.open {
            let hit = Rect::from_center_size(pos2(x + 7.0, y), vec2(22.0, H_HIT));
            let c = ui.interact(hit, ui.scope_id().with(("open", &row.id)), Sense::click());
            let icon = if open { icons::DOWN } else { icons::RIGHT };
            p.text(
                hit.center(),
                Align2::CENTER_CENTER,
                icon,
                icon_font(9.0),
                if c.hovered() { TEXT } else { TEXT2 },
            );
            if c.clicked() {
                self.toggle(&row.id, !open);
            }
        }
        x += 20.0;
        let icon = Rect::from_center_size(pos2(x + 10.0, y), vec2(20.0, 20.0));
        if row.id == RowId::Hidden {
            p.text(icon.center(), Align2::CENTER_CENTER, icons::HIDDEN, icon_font(16.0), HIDDEN);
        } else if special {
            p.circle_filled(icon.center(), 3.5, HIDDEN);
        } else if let Some(t) = texture {
            p.image(t, icon, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        } else {
            p.text(icon.center(), Align2::CENTER_CENTER, icons::APP, icon_font(15.0), TEXT3);
        }
        x += 29.0;

        let f = if row.id == RowId::Hidden { semi(13.0) } else { font(13.0) };
        let title_color = if row.suspended { TEXT3 } else { TEXT };
        let mut t =
            text(&p, pos2(x, y), Align2::LEFT_CENTER, &row.title, f, title_color, (name_right - x).max(20.0));
        if row.count > 1 && t.right() + 34.0 < name_right {
            let g = p.layout_no_wrap(row.count.to_string(), font(11.0), TEXT2);
            let pill = Rect::from_min_size(pos2(t.right() + 8.0, y - 8.5), vec2(g.size().x + 12.0, 17.0));
            p.rect_filled(pill, 8, white(24));
            p.galley(pill.center() - g.size() / 2.0, g, TEXT2);
            t.max.x = pill.right();
        }
        let sub = if row.suspended { tr("angehalten", "suspended") } else { &row.sub };
        let same = row.sub.strip_suffix(".exe").unwrap_or(&row.sub).eq_ignore_ascii_case(&row.title);
        if !sub.is_empty() && (!same || row.suspended) && name_right - t.right() > 50.0 {
            text(
                &p,
                pos2(t.right() + 9.0, y + 0.5),
                Align2::LEFT_CENTER,
                sub,
                font(11.5),
                TEXT3,
                name_right - t.right() - 9.0,
            );
        }

        let v = &row.v;
        for &(col, l, right) in edges {
            let (value, share, color) = match col {
                _ if special && col != Col::Ram => continue,
                Col::Cpu => (percent(v.cpu), v.cpu / top.cpu, CPU),
                Col::Ram => {
                    (bytes(v.ram as f64), v.ram as f32 / top.ram as f32, if special { HIDDEN } else { RAM })
                }
                Col::Hidden => (bytes(v.hidden as f64), v.hidden as f32 / top.hidden as f32, HIDDEN),
                Col::Gpu => (percent(v.gpu), v.gpu / top.gpu, GPU),
                Col::Vram => (bytes(v.vram as f64), v.vram as f32 / top.vram as f32, GPU),
                Col::Disk => (rate(v.read + v.write), ((v.read + v.write) / top.read) as f32, DISK),
                Col::Pid | Col::Name => (row.pid.map_or_else(String::new, |p| p.to_string()), 0.0, TEXT3),
            };
            let zero = match col {
                Col::Cpu => v.cpu < 0.05,
                Col::Gpu => v.gpu < 0.05,
                Col::Vram => v.vram < 1 << 19,
                Col::Disk => v.read + v.write < 512.0,
                Col::Hidden => v.hidden < 1 << 19,
                Col::Pid => true,
                _ => false,
            };
            let cell = Rect::from_min_max(pos2(l + 3.0, r.top() + 4.0), pos2(right, r.bottom() - 4.0));
            if share > 0.01 {
                p.rect_filled(cell, 6, alpha(color, 0.06 + 0.50 * share.min(1.0).sqrt()));
            }
            let shown = if zero && col != Col::Pid { "–".into() } else { value };
            let c = if zero { TEXT3 } else { TEXT };
            text(&p, pos2(right - 8.0, y), Align2::RIGHT_CENTER, shown, font(12.5), c, cell.width() - 6.0);
        }

        if resp.clicked() || resp.secondary_clicked() {
            self.selected = Some(row.id.clone());
            ui.memory_mut(|m| m.stop_text_input());
        }
        if resp.double_clicked()
            && let Some(open) = row.open
        {
            self.toggle(&row.id, !open);
        }
        if !special {
            resp.context_menu(|ui| {
                ui.set_min_width(190.0);
                if ui.button(tr("Beenden …", "End …")).clicked() {
                    self.ask_kill(&row.id, &row.title);
                    ui.close();
                }
                if let Some(path) = &row.icon {
                    if ui.button(tr("Dateipfad öffnen", "Open file location")).clicked() {
                        actions::reveal(path);
                        ui.close();
                    }
                    if ui.button(tr("Pfad kopieren", "Copy path")).clicked() {
                        ui.ctx().copy_text(path.clone());
                        ui.close();
                    }
                }
            });
        }
    }

    fn toggle(&mut self, id: &RowId, open: bool) {
        match id {
            RowId::Proc(k) if open => _ = self.collapsed.remove(k),
            RowId::Proc(k) => _ = self.collapsed.insert(*k),
            id if open => _ = self.expanded.insert(id.clone()),
            id => _ = self.expanded.remove(id),
        }
    }

    /// Pfeiltasten, Entf und Esc, solange nicht getippt wird.
    fn keyboard(&mut self, ui: &Ui, rows: &[Row]) {
        use egui::Key as K;
        if self.confirm.is_some() {
            return;
        }
        if ui.input(|i| i.key_pressed(K::Escape)) && !Popup::is_any_open(ui.ctx()) {
            if self.search.is_empty() {
                self.selected = None;
            } else {
                self.search.clear();
            }
        }
        if ui.ctx().egui_wants_keyboard_input() || rows.is_empty() {
            return;
        }
        let at = rows.iter().position(|r| Some(&r.id) == self.selected.as_ref());
        let (up, down, left, right, del) = ui.input(|i| {
            (
                i.key_pressed(K::ArrowUp),
                i.key_pressed(K::ArrowDown),
                i.key_pressed(K::ArrowLeft),
                i.key_pressed(K::ArrowRight),
                i.key_pressed(K::Delete),
            )
        });
        if up || down {
            let next = match at {
                None => 0,
                Some(i) if down => (i + 1).min(rows.len() - 1),
                Some(i) => i.saturating_sub(1),
            };
            self.selected = Some(rows[next].id.clone());
            self.scroll_to_selected = true;
        }
        let Some(row) = at.map(|i| &rows[i]) else { return };
        if (left && row.open == Some(true)) || (right && row.open == Some(false)) {
            self.toggle(&row.id, right);
        }
        if del {
            self.ask_kill(&row.id, &row.title);
        }
    }

    fn confirm_dialog(&mut self, ctx: &Context) {
        let Some(c) = &self.confirm else { return };
        let frame = Frame::new()
            .fill(Color32::from_rgba_unmultiplied(26, 30, 52, 250))
            .stroke(Stroke::new(1.0, white(46)))
            .corner_radius(16)
            .inner_margin(22)
            .shadow(Shadow { offset: [0, 12], blur: 40, spread: 0, color: Color32::from_black_alpha(140) });
        let (mut go, mut cancel) = (false, false);
        let modal = Modal::new(egui::Id::unique("confirm"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(120))
            .show(ctx, |ui| {
                ui.set_width(380.0);
                let n = c.keys.len();
                ui.label(RichText::new(trf!("{} beenden?", "End {}?", c.title)).font(semi(17.0)));
                ui.add_space(2.0);
                let what = if n == 1 {
                    tr("Das Programm wird sofort geschlossen. Nicht gespeicherte Daten gehen verloren.", "The program closes immediately. Unsaved data will be lost.").to_owned()
                } else {
                    trf!("Alle {n} Prozesse werden sofort geschlossen. Nicht gespeicherte Daten gehen verloren.", "All {n} processes close immediately. Unsaved data will be lost.")
                };
                ui.label(rich(what, 13.0, TEXT2));
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    go = button(ui, icons::STOP, tr("Beenden", "End"), Some(DANGER), false).clicked();
                    cancel = button(ui, "", tr("Abbrechen", "Cancel"), None, false).clicked();
                });
            });
        go |= ctx.input(|i| i.key_pressed(egui::Key::Enter));
        if go {
            let c = self.confirm.take().unwrap();
            let results: Vec<_> = c.keys.iter().map(|k| actions::kill(*k)).collect();
            let failed: Vec<_> = results.iter().filter_map(|r| r.as_ref().err()).collect();
            match failed.first() {
                None => self.say(true, trf!("{} wurde beendet", "{} was ended", c.title)),
                Some(e) if c.keys.len() == 1 => self.say(false, format!("{}: {e}", c.title)),
                Some(e) => self.say(
                    false,
                    trf!(
                        "{} von {} Prozessen nicht beendet: {e}",
                        "{} of {} processes could not be ended: {e}",
                        failed.len(),
                        c.keys.len()
                    ),
                ),
            }
        } else if cancel || modal.should_close() {
            self.confirm = None;
        }
    }

    fn draw_toast(&mut self, ctx: &Context, full: Rect) {
        let Some(t) = &self.toast else { return };
        let age = t.at.elapsed().as_secs_f32();
        let life = if t.ok { 3.0 } else { 6.0 };
        if age > life {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after_secs(if age > life - 0.4 { 0.016 } else { life - 0.4 - age });
        let fade = ((life - age) / 0.4).min(1.0);
        let mut p = ctx.layer_painter(LayerId::new(Order::Foreground, egui::Id::unique("toast")));
        p.set_opacity(fade);
        let g = p.layout(t.text.clone(), font(13.0), TEXT, (full.width() - 120.0).min(520.0));
        let size = g.size() + vec2(54.0, 22.0);
        let r =
            Rect::from_min_size(pos2(full.center().x - size.x / 2.0, full.bottom() - size.y - 26.0), size);
        p.rect(r, 12, Color32::from_rgb(28, 33, 56), Stroke::new(1.0, white(50)), StrokeKind::Inside);
        let (icon, color) = if t.ok { (icons::CHECK, GOOD) } else { (icons::WARNING, NET) };
        p.text(pos2(r.left() + 20.0, r.center().y), Align2::CENTER_CENTER, icon, icon_font(15.0), color);
        p.galley(pos2(r.left() + 38.0, r.top() + 11.0), g, TEXT);
    }
}

const H_HIT: f32 = 28.0;

fn engine_name(name: &str) -> &str {
    match name {
        "3D" => tr("3D-Grafik", "3D graphics"),
        "Copy" => tr("Kopieren", "Copy"),
        "VideoDecode" => tr("Video abspielen", "Video playback"),
        "VideoEncode" => tr("Video aufnehmen", "Video encoding"),
        "VideoProcessing" => tr("Videobearbeitung", "Video processing"),
        n if n.starts_with("Compute") => tr("Berechnungen", "Compute"),
        "" => tr("Sonstiges", "Other"),
        n => n,
    }
}
