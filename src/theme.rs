//! Glas-Optik: Fenstereffekt, Farben, Schriften, Zahlenformate und Zeichenhilfen.

use crate::lang::{english, tr};
use crate::trf;
use eframe::egui::{self, *};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::collections::VecDeque;
use std::sync::Arc;

pub const TEXT: Color32 = Color32::from_rgb(240, 242, 250);
pub const TEXT2: Color32 = Color32::from_rgb(184, 190, 212);
pub const TEXT3: Color32 = Color32::from_rgb(142, 150, 178);

// Auf Farbfehlsichtigkeit und Kontrast vor dunklem Grund geprüft.
pub const CPU: Color32 = Color32::from_rgb(0x33, 0x8c, 0xed);
pub const RAM: Color32 = Color32::from_rgb(0x98, 0x87, 0xef);
pub const HIDDEN: Color32 = Color32::from_rgb(0xe2, 0x4d, 0x8b);
pub const GPU: Color32 = Color32::from_rgb(0x00, 0xa8, 0x88);
pub const DISK: Color32 = Color32::from_rgb(0xd2, 0x8e, 0x05);
pub const NET: Color32 = Color32::from_rgb(0xe7, 0x66, 0x24);
pub const SECOND: Color32 = Color32::from_rgb(0xb4, 0xbc, 0xd6);
pub const DANGER: Color32 = Color32::from_rgb(0xdc, 0x3c, 0x3d);
pub const GOOD: Color32 = Color32::from_rgb(0x0a, 0xac, 0x23);

pub const HISTORY: usize = 120;

pub fn alpha(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a.clamp(0.0, 1.0))
}

pub fn white(a: u8) -> Color32 {
    Color32::from_white_alpha(a)
}

pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}
pub fn semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semi".into()))
}
pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

pub fn setup(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let dir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()) + r"\Fonts\";
    let mut load = |name: &str, files: &[&str]| {
        let data = files.iter().find_map(|f| std::fs::read(format!("{dir}{f}")).ok());
        data.map(|d| fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(d)))).is_some()
    };
    let regular = load("segoe", &["segoeui.ttf"]);
    let bold = load("segoe-semi", &["seguisb.ttf", "segoeui.ttf"]);
    // Windows 11 bringt "Segoe Fluent Icons" mit, Windows 10 den Vorgänger mit gleichen Codes.
    let icons = load("segoe-icons", &["SegoeIcons.ttf", "segmdl2.ttf"]);

    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let family = |ok: bool, name: &str| {
        let mut v = fallback.clone();
        if ok {
            v.insert(0, name.into());
        }
        v
    };
    fonts.families.insert(FontFamily::Proportional, family(regular, "segoe"));
    fonts.families.insert(FontFamily::Name("semi".into()), family(bold, "segoe-semi"));
    fonts.families.insert(FontFamily::Name("icons".into()), family(icons, "segoe-icons"));
    ctx.set_fonts(fonts);

    ctx.set_theme(Theme::Dark);
    ctx.all_styles_mut(|s| {
        for (style, size) in [
            (TextStyle::Body, 13.0),
            (TextStyle::Button, 13.0),
            (TextStyle::Small, 11.5),
            (TextStyle::Heading, 18.0),
        ] {
            s.text_styles.insert(style, font(size));
        }
        s.interaction.selectable_labels = false;
        s.interaction.tooltip_delay = 0.35;
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.scroll.floating = true;
        s.spacing.scroll.bar_width = 8.0;
        s.spacing.scroll.floating_allocated_width = 0.0;
        s.spacing.menu_margin = Margin::same(8);

        let v = &mut s.visuals;
        v.override_text_color = Some(TEXT);
        v.window_fill = Color32::from_rgb(26, 30, 52);
        v.window_stroke = Stroke::new(1.0, white(38));
        v.window_corner_radius = CornerRadius::same(14);
        v.menu_corner_radius = CornerRadius::same(10);
        v.popup_shadow =
            Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(110) };
        v.window_shadow = v.popup_shadow;
        v.panel_fill = Color32::TRANSPARENT;
        v.extreme_bg_color = Color32::from_black_alpha(70);
        v.selection.bg_fill = alpha(CPU, 0.55);
        v.selection.stroke = Stroke::new(1.0, TEXT);
        v.slider_trailing_fill = true;
        for (w, fill, stroke) in [
            (&mut v.widgets.noninteractive, 0, 26),
            (&mut v.widgets.inactive, 18, 22),
            (&mut v.widgets.hovered, 34, 52),
            (&mut v.widgets.active, 46, 70),
            (&mut v.widgets.open, 34, 52),
        ] {
            w.bg_fill = white(fill);
            w.weak_bg_fill = white(fill);
            w.bg_stroke = Stroke::new(1.0, white(stroke));
            w.corner_radius = CornerRadius::same(8);
            w.expansion = 0.0;
        }
    });
}

// --- Fenstereffekt ----------------------------------------------------------

/// Schaltet den Acryl-Hintergrund von Windows 11 ein. false: nicht verfügbar.
pub fn enable_glass(window: &impl HasWindowHandle) -> bool {
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Graphics::Dwm::*;
    use windows_sys::Win32::UI::Controls::MARGINS;
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    // Windows zeigt Acryl nur im aktiven Fenster. Ein Monitor liegt aber meist daneben,
    // deshalb wird "inaktiv" für die Darstellung als "aktiv" weitergegeben.
    unsafe extern "system" fn keep_active(
        hwnd: HWND,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        const WM_NCACTIVATE: u32 = 0x0086;
        const WM_STYLECHANGING: u32 = 0x007C;
        if msg == WM_STYLECHANGING && w as isize == GWL_STYLE as isize {
            // Ohne Systemmenü zeichnet Windows keine eigenen Fensterknöpfe hinter das Glas.
            unsafe { (*(l as *mut STYLESTRUCT)).styleNew &= !WS_SYSMENU };
        }
        unsafe { DefSubclassProc(hwnd, msg, if msg == WM_NCACTIVATE { 1 } else { w }, l) }
    }

    let Ok(handle) = window.window_handle() else { return false };
    let RawWindowHandle::Win32(h) = handle.as_raw() else { return false };
    let hwnd = h.hwnd.get() as HWND;
    let set = |attr: u32, value: i32| unsafe {
        DwmSetWindowAttribute(hwnd, attr, (&raw const value).cast(), 4) >= 0
    };
    unsafe {
        let m = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
        DwmExtendFrameIntoClientArea(hwnd, &m);
        SetWindowSubclass(hwnd, Some(keep_active), 1, 0);
        SetWindowLongPtrW(hwnd, GWL_STYLE, GetWindowLongPtrW(hwnd, GWL_STYLE));
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    set(20, 1); // DWMWA_USE_IMMERSIVE_DARK_MODE
    set(33, 2); // DWMWA_WINDOW_CORNER_PREFERENCE: rund
    set(38, 3) // DWMWA_SYSTEMBACKDROP_TYPE: Acryl
}

/// Getönter Hintergrund mit weichen Farbflecken.
pub fn backdrop(p: &Painter, rect: Rect, opacity: f32) {
    let a = (opacity * 255.0) as u8;
    p.add(Shape::gradient_rect(
        rect,
        Direction::TopDown,
        [Color32::from_rgba_unmultiplied(24, 28, 54, a), Color32::from_rgba_unmultiplied(10, 13, 26, a)],
    ));
    let s = rect.size();
    let r = s.x.max(s.y);
    glow(p, rect.min + vec2(s.x * 0.10, 0.0), r * 0.42, alpha(RAM, 0.20));
    glow(p, rect.min + vec2(s.x * 0.92, s.y * 0.12), r * 0.38, alpha(CPU, 0.17));
    glow(p, rect.min + vec2(s.x * 0.60, s.y * 1.05), r * 0.40, alpha(GPU, 0.11));
}

fn glow(p: &Painter, c: Pos2, r: f32, color: Color32) {
    const N: u32 = 48;
    // Mehrere Ringe, damit der Verlauf weich ausläuft statt als Kegel zu wirken.
    const RINGS: [(f32, f32); 5] = [(0.0, 1.0), (0.25, 0.80), (0.5, 0.42), (0.75, 0.12), (1.0, 0.0)];
    let mut m = Mesh::default();
    for (d, a) in RINGS {
        for i in 0..N {
            let t = i as f32 / N as f32 * std::f32::consts::TAU;
            m.colored_vertex(c + Vec2::angled(t) * r * d, alpha(color, a));
        }
    }
    for ring in 0..RINGS.len() as u32 - 1 {
        for i in 0..N {
            let j = (i + 1) % N;
            let (a, b) = (ring * N, (ring + 1) * N);
            m.add_triangle(a + i, b + i, b + j);
            m.add_triangle(a + i, b + j, a + j);
        }
    }
    p.add(Shape::mesh(m));
}

/// Glasscheibe: helle Füllung, feiner Rand, Lichtkante oben.
pub fn glass(p: &Painter, rect: Rect, radius: u8, strength: f32) {
    let k = |v: f32| white((v * strength).min(255.0) as u8);
    p.rect(rect, radius, k(13.0), Stroke::new(1.0, k(30.0)), StrokeKind::Inside);
    let y = rect.top() + 0.5;
    let (l, r) = (rect.left() + radius as f32, rect.right() - radius as f32);
    let mid = (l + r) / 2.0;
    let line = |a: f32, b: f32| Rect::from_min_max(pos2(a, y - 0.5), pos2(b, y + 0.7));
    p.add(Shape::gradient_rect(line(l, mid), Direction::LeftToRight, [white(0), k(105.0)]));
    p.add(Shape::gradient_rect(line(mid, r), Direction::LeftToRight, [k(105.0), white(0)]));
}

// --- Text und Zahlen --------------------------------------------------------

/// Einzeiliger Text, der bei Platzmangel mit … endet.
pub fn text(
    p: &Painter,
    pos: Pos2,
    anchor: Align2,
    s: impl Into<String>,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> Rect {
    let mut job = text::LayoutJob::simple_singleline(s.into(), font, color);
    job.wrap = text::TextWrapping::truncate_at_width(max_width.max(0.0));
    let g = p.layout_job(job);
    let rect = anchor.anchor_size(pos, g.size());
    p.galley(rect.min, g, color);
    rect
}

pub fn decimal(v: f64, digits: usize) -> String {
    let s = format!("{v:.digits$}");
    if english() { s } else { s.replace('.', ",") }
}

/// Deutsch mit Leerzeichen vor dem Prozentzeichen, Englisch ohne.
fn with_percent(s: &str) -> String {
    trf!("{s} %", "{s}%")
}

pub fn whole_percent(v: f64) -> String {
    with_percent(&format!("{v:.0}"))
}

pub fn bytes(b: f64) -> String {
    const K: f64 = 1024.0;
    let b = b.max(0.0);
    if b >= K * K * K * K {
        format!("{} TB", decimal(b / K / K / K / K, 1))
    } else if b >= 1000.0 * K * K {
        format!("{} GB", decimal(b / K / K / K, if b >= 100.0 * K * K * K { 0 } else { 1 }))
    } else if b >= 1000.0 * K {
        format!("{} MB", decimal(b / K / K, if b >= 100.0 * K * K { 0 } else { 1 }))
    } else {
        format!("{} KB", decimal(b / K, 0))
    }
}

pub fn rate(b: f64) -> String {
    bytes(b) + "/s"
}

pub fn percent(v: f32) -> String {
    if v < 0.05 {
        whole_percent(0.0)
    } else if v < 10.0 {
        with_percent(&decimal(v as f64, 1))
    } else {
        whole_percent(v as f64)
    }
}

pub fn count(n: u32) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(if english() { ',' } else { '.' });
        }
        out.push(c);
    }
    out
}

pub fn duration(secs: u64) -> String {
    let (d, h, m, s) = (secs / 86400, secs / 3600 % 24, secs / 60 % 60, secs % 60);
    match (d, h, m) {
        (0, 0, 0) => format!("{s} s"),
        (0, 0, _) if s == 0 => format!("{m} min"),
        (0, 0, _) => format!("{m} min {s} s"),
        (0, _, _) => format!("{h} h {m} min"),
        _ => trf!("{d} T {h} h", "{d} d {h} h"),
    }
}

// --- Diagramme --------------------------------------------------------------

pub type Series = VecDeque<f32>;

pub fn push(s: &mut Series, v: f32) {
    if s.len() == HISTORY {
        s.pop_front();
    }
    s.push_back(v);
}

fn points(rect: Rect, s: &Series, max: f32) -> Vec<Pos2> {
    let step = rect.width() / (HISTORY - 1) as f32;
    let n = s.len();
    s.iter()
        .enumerate()
        .map(|(i, v)| {
            let x = rect.right() - (n - 1 - i) as f32 * step;
            pos2(x, rect.bottom() - (v / max).clamp(0.0, 1.0) * rect.height())
        })
        .collect()
}

/// Linie mit zart auslaufender Fläche darunter.
pub fn area(p: &Painter, rect: Rect, s: &Series, max: f32, color: Color32, wash: f32) {
    let pts = points(rect, s, max.max(1e-6));
    if pts.len() < 2 {
        return;
    }
    if wash > 0.0 {
        let mut m = Mesh::default();
        for q in &pts {
            let h = (rect.bottom() - q.y) / rect.height().max(1.0);
            m.colored_vertex(*q, alpha(color, wash * (0.35 + 0.65 * h)));
            m.colored_vertex(pos2(q.x, rect.bottom()), alpha(color, 0.0));
        }
        for i in 0..pts.len() as u32 - 1 {
            m.add_triangle(2 * i, 2 * i + 1, 2 * i + 2);
            m.add_triangle(2 * i + 1, 2 * i + 3, 2 * i + 2);
        }
        p.add(Shape::mesh(m));
    }
    p.line(pts, Stroke::new(1.8, color));
}

/// Nächstgrößerer runder Höchstwert für Byte-Achsen: 100 KB, 200 KB, 500 KB, 1 MB, 2 MB …
pub fn nice_max(v: f32) -> f32 {
    let steps = [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0];
    (1..5)
        .flat_map(|power| steps.map(|s| s * 1024f32.powi(power)))
        .find(|max| *max >= v && *max >= 100.0 * 1024.0)
        .unwrap_or(v)
}

pub struct Line<'a> {
    pub name: &'a str,
    pub color: Color32,
    pub data: &'a Series,
}

/// Verlaufsdiagramm mit Gitter, Legende (ab zwei Linien) und Fadenkreuz.
pub fn chart(
    ui: &mut Ui,
    rect: Rect,
    lines: &[Line<'_>],
    max: f32,
    fmt: &dyn Fn(f32) -> String,
    interval: f32,
) {
    let p = ui.painter().clone();
    let plot = Rect::from_min_max(rect.min + vec2(0.0, 18.0), rect.max - vec2(0.0, 16.0));
    for f in [0.0, 0.5, 1.0] {
        let y = p.round_to_pixel_center(plot.bottom() - plot.height() * f);
        p.hline(plot.x_range(), y, Stroke::new(1.0, white(if f == 0.0 { 46 } else { 20 })));
    }
    text(&p, rect.left_top(), Align2::LEFT_TOP, fmt(max), font(11.0), TEXT3, 120.0);
    let span = duration((HISTORY as f32 * interval) as u64);
    text(
        &p,
        rect.left_bottom(),
        Align2::LEFT_BOTTOM,
        trf!("vor {span}", "{span} ago"),
        font(11.0),
        TEXT3,
        160.0,
    );
    text(&p, rect.right_bottom(), Align2::RIGHT_BOTTOM, tr("jetzt", "now"), font(11.0), TEXT3, 80.0);
    if lines.len() > 1 {
        let mut x = rect.right();
        for l in lines.iter().rev() {
            let r = text(&p, pos2(x, rect.top()), Align2::RIGHT_TOP, l.name, font(11.0), TEXT2, 140.0);
            p.rect_filled(
                Rect::from_center_size(pos2(r.left() - 10.0, r.center().y), vec2(10.0, 3.0)),
                1,
                l.color,
            );
            x = r.left() - 28.0;
        }
    }
    let clip = p.with_clip_rect(plot.expand2(vec2(0.0, 2.0)).intersect(p.clip_rect()));
    for l in lines {
        area(&clip, plot, l.data, max, l.color, if lines.len() > 1 { 0.12 } else { 0.28 });
    }

    let resp = ui.interact(plot, ui.scope_id().with(("chart", lines[0].name)), Sense::hover());
    let Some(pos) = resp.hover_pos() else { return };
    let step = plot.width() / (HISTORY - 1) as f32;
    let back = ((plot.right() - pos.x) / step).round().max(0.0) as usize;
    if lines[0].data.len() <= back {
        return;
    }
    let x = plot.right() - back as f32 * step;
    p.vline(x, plot.y_range(), Stroke::new(1.0, white(90)));
    for l in lines {
        let v = l.data[l.data.len() - 1 - back];
        let y = plot.bottom() - (v / max).clamp(0.0, 1.0) * plot.height();
        p.circle(pos2(x, y), 4.0, l.color, Stroke::new(2.0, Color32::from_rgb(22, 27, 43)));
    }
    resp.on_hover_ui_at_pointer(|ui| {
        let ago = (back as f32 * interval) as u64;
        ui.label(
            RichText::new(if ago == 0 {
                tr("jetzt", "now").into()
            } else {
                trf!("vor {}", "{} ago", duration(ago))
            })
            .size(11.5)
            .color(TEXT3),
        );
        for l in lines {
            let v = l.data[l.data.len() - 1 - back];
            ui.label(format!("{}: {}", l.name, fmt(v)));
        }
    });
}

/// Waagerechter Balken auf dunkler Schiene.
pub fn meter(p: &Painter, rect: Rect, share: f32, color: Color32) {
    let r = (rect.height() / 2.0).min(4.0) as u8;
    p.rect_filled(rect, r, white(16));
    let w = rect.width() * share.clamp(0.0, 1.0);
    if w >= 1.0 {
        p.rect_filled(Rect::from_min_size(rect.min, vec2(w.max(rect.height()), rect.height())), r, color);
    }
}

// --- Bedienelemente ---------------------------------------------------------

/// Schaltfläche mit Symbol und optionalem Text.
pub fn button(ui: &mut Ui, icon: &str, label: &str, tint: Option<Color32>, active: bool) -> Response {
    let label_galley = (!label.is_empty())
        .then(|| ui.painter().layout_no_wrap(label.into(), font(12.5), Color32::PLACEHOLDER));
    let icon_w = if icon.is_empty() { 0.0 } else { 15.0 };
    let gap = if icon.is_empty() || label.is_empty() { 0.0 } else { 7.0 };
    let w = 20.0 + icon_w + gap + label_galley.as_ref().map_or(0.0, |g| g.size().x);
    let (rect, resp) = ui.allocate_exact_size(vec2(w.max(30.0), 30.0), Sense::click());
    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || active, 0.12);
    let p = ui.painter();
    let fill = match tint {
        Some(c) => alpha(c, 0.26 + 0.24 * t),
        None => white((14.0 + 24.0 * t) as u8),
    };
    let stroke = match tint {
        Some(c) => alpha(c, 0.75),
        None => white((24.0 + 36.0 * t) as u8),
    };
    p.rect(rect, 9, fill, Stroke::new(1.0, stroke), StrokeKind::Inside);
    if resp.has_focus() {
        p.rect_stroke(rect.expand(2.0), 11, Stroke::new(1.5, white(150)), StrokeKind::Inside);
    }
    let color = if ui.is_enabled() { TEXT } else { TEXT3 };
    let mut x = rect.center().x - (icon_w + gap + label_galley.as_ref().map_or(0.0, |g| g.size().x)) / 2.0;
    if !icon.is_empty() {
        p.text(pos2(x + icon_w / 2.0, rect.center().y), Align2::CENTER_CENTER, icon, icon_font(14.0), color);
        x += icon_w + gap;
    }
    if let Some(g) = label_galley {
        p.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, color);
    }
    let name = label.to_owned();
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
    resp
}

/// Gruppe nebeneinanderliegender Auswahlmöglichkeiten.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let galleys: Vec<_> = options
        .iter()
        .map(|(_, l)| ui.painter().layout_no_wrap((*l).into(), font(12.5), Color32::PLACEHOLDER))
        .collect();
    let w: f32 = galleys.iter().map(|g| g.size().x + 22.0).sum::<f32>() + 6.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, 30.0), Sense::hover());
    ui.painter().rect(
        rect,
        9,
        Color32::from_black_alpha(50),
        Stroke::new(1.0, white(22)),
        StrokeKind::Inside,
    );
    let mut x = rect.left() + 3.0;
    let mut changed = false;
    for ((v, label), g) in options.iter().zip(galleys) {
        let r = Rect::from_min_size(pos2(x, rect.top() + 3.0), vec2(g.size().x + 22.0, 24.0));
        x = r.right();
        let resp = ui.interact(r, ui.scope_id().with((*label, "seg")), Sense::click());
        let on = *value == *v;
        if on {
            ui.painter().rect(r, 7, white(38), Stroke::new(1.0, white(48)), StrokeKind::Inside);
        } else if resp.hovered() {
            ui.painter().rect_filled(r, 7, white(16));
        }
        let color = if on { TEXT } else { TEXT2 };
        ui.painter().galley(r.center() - g.size() / 2.0, g, color);
        if resp.clicked() && !on {
            *value = *v;
            changed = true;
        }
    }
    changed
}

pub mod icons {
    pub const SEARCH: &str = "\u{E721}";
    pub const CLOSE: &str = "\u{E8BB}";
    pub const MINIMIZE: &str = "\u{E921}";
    pub const MAXIMIZE: &str = "\u{E922}";
    pub const RESTORE: &str = "\u{E923}";
    pub const PAUSE: &str = "\u{E769}";
    pub const PLAY: &str = "\u{E768}";
    pub const FOLDER: &str = "\u{E838}";
    pub const SHIELD: &str = "\u{EA18}";
    pub const RIGHT: &str = "\u{E76C}";
    pub const DOWN: &str = "\u{E70D}";
    pub const UP: &str = "\u{E70E}";
    pub const EYE: &str = "\u{E7B3}";
    pub const HIDDEN: &str = "\u{ED1A}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const STOP: &str = "\u{E711}";
    pub const SPEED: &str = "\u{EC4A}";
    pub const COPY: &str = "\u{E8C8}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const CHECK: &str = "\u{E73E}";
    pub const APP: &str = "\u{ECAA}";
}

pub fn rich(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    egui::RichText::new(s).size(size).color(color)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::set_english;

    // Die Sprache gilt für das ganze Programm, deshalb steht alles Sprachabhängige in einem Test.
    #[test]
    fn formats_numbers_in_both_languages() {
        set_english(false);
        assert_eq!(bytes(0.0), "0 KB");
        assert_eq!(bytes(1.5 * 1048576.0), "1,5 MB");
        assert_eq!(bytes(8.7 * 1073741824.0), "8,7 GB");
        assert_eq!(percent(0.01), "0 %");
        assert_eq!(percent(7.25), "7,2 %");
        assert_eq!(count(1234567), "1.234.567");
        assert_eq!(duration(120), "2 min");
        assert_eq!(duration(90061), "1 T 1 h");
        assert_eq!(bytes(nice_max(0.0) as f64), "100 KB");
        assert_eq!(bytes(nice_max(3.0e6) as f64), "5,0 MB");

        set_english(true);
        assert_eq!(bytes(8.7 * 1073741824.0), "8.7 GB");
        assert_eq!(percent(7.25), "7.2%");
        assert_eq!(percent(42.0), "42%");
        assert_eq!(count(1234567), "1,234,567");
        assert_eq!(duration(90061), "1 d 1 h");
        assert_eq!(tr("Beenden", "End"), "End");
    }

    #[test]
    fn axis_covers_value() {
        for v in [1.0e5, 9.9e6, 7.0e8, 3.0e10] {
            assert!(nice_max(v) >= v);
        }
    }
}
