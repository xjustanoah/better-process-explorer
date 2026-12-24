//! Seitenleiste mit allen Angaben zur ausgewählten Zeile.

use crate::actions;
use crate::app::App;
use crate::info::{Store, explain};
use crate::lang::{english, tr};
use crate::rows::{self, *};
use crate::sampler::{Proc, Snapshot};
use crate::theme::*;
use crate::trf;
use eframe::egui::{self, *};

impl App {
    pub(crate) fn details(&mut self, ui: &mut Ui, rect: Rect, sel: &RowId, snap: &Snapshot, st: &Store) {
        // Etwas breiter als der Inhalt, damit der Bildlaufbalken neben dem Text liegt.
        let outer = Rect::from_min_max(rect.min, rect.max + vec2(12.0, 0.0));
        ui.scope_builder(UiBuilder::new().max_rect(outer), |ui| {
            ui.set_clip_rect(outer.expand2(vec2(8.0, 6.0)).intersect(ui.clip_rect()));
            ScrollArea::vertical().auto_shrink(false).id_salt(("details", sel)).show(ui, |ui| match sel {
                RowId::Hidden => self.hidden_details(ui, snap, None),
                RowId::Part(i) => self.hidden_details(ui, snap, Some(*i)),
                _ => self.process_details(ui, sel, snap, st),
            });
        });
        let close = Rect::from_min_size(pos2(rect.right() - 20.0, rect.top() - 2.0), vec2(26.0, 26.0));
        let resp = ui
            .interact(close, ui.scope_id().with("close-details"), Sense::click())
            .on_hover_text(tr("Schließen (Esc)", "Close (Esc)"));
        if resp.hovered() {
            ui.painter().rect_filled(close, 7, white(30));
        }
        ui.painter().text(close.center(), Align2::CENTER_CENTER, icons::CLOSE, icon_font(9.5), TEXT2);
        if resp.clicked() {
            self.selected = None;
        }
    }

    fn hidden_details(&mut self, ui: &mut Ui, snap: &Snapshot, part: Option<usize>) {
        let m = &snap.mem;
        ui.set_width(ui.available_width() - 12.0);
        ui.label(RichText::new(tr("Verstecktes RAM", "Hidden RAM")).font(semi(17.0)));
        ui.label(RichText::new(bytes(m.hidden as f64)).font(semi(28.0)));
        let share = m.hidden as f64 / m.used.max(1) as f64 * 100.0;
        ui.label(rich(
            trf!(
                "Das sind {share:.0} % des belegten Speichers. Windows und Treiber brauchen ihn, aber kein Prozess in der Liste zeigt ihn an.",
                "That is {share:.0}% of the memory in use. Windows and drivers need it, but no process in the list shows it."
            ),
            12.5,
            TEXT2,
        ));
        heading(ui, tr("So wird gerechnet", "How it is calculated"));
        fact(ui, tr("Belegt", "In use"), &bytes(m.used as f64));
        fact(ui, tr("− Programme", "− Programs"), &bytes(m.programs as f64));
        fact(ui, tr("= Versteckt", "= Hidden"), &bytes(m.hidden as f64));
        heading(ui, tr("Woraus er besteht", "What it consists of"));
        for (i, p) in rows::sorted_parts(snap) {
            let bg = ui.painter().add(Shape::Noop);
            let r = ui
                .vertical(|ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(p.name.get()).font(semi(13.0)));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(bytes(p.bytes as f64)).font(semi(13.0)));
                        });
                    });
                    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
                    meter(ui.painter(), bar, p.bytes as f32 / m.hidden.max(1) as f32, HIDDEN);
                    ui.label(rich(p.hint.get(), 12.0, TEXT2));
                })
                .response
                .rect;
            if part == Some(i) {
                ui.painter().set(bg, Shape::rect_filled(r.expand(7.0), 8, alpha(HIDDEN, 0.18)));
            }
            ui.add_space(8.0);
        }
    }

    fn process_details(&mut self, ui: &mut Ui, sel: &RowId, snap: &Snapshot, st: &Store) {
        let mut procs = rows::members(snap, sel);
        procs.sort_by_key(|p| (p.created, p.pid));
        let Some(&p) = procs.first() else { return };
        let single = procs.len() == 1;
        let info = rows::info_of(st, p);
        let mut v = Values::default();
        procs.iter().for_each(|p| v.add(&Values::of(p)));
        let name = if rows::is_svchost(p) && !single {
            tr("Windows-Dienste", "Windows services").into()
        } else {
            rows::title(p, st)
        };
        ui.set_width(ui.available_width() - 12.0);

        // Kopf
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
            match info.path.as_ref().and_then(|path| self.texture(ui.ctx(), st, path)) {
                Some(t) => {
                    _ = ui.painter().image(
                        t,
                        r.shrink(2.0),
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::WHITE,
                    )
                }
                None => {
                    _ = ui.painter().text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        icons::APP,
                        icon_font(26.0),
                        TEXT2,
                    )
                }
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.set_max_width(ui.available_width() - 26.0);
                ui.add(Label::new(RichText::new(&name).font(semi(16.0))).truncate());
                let sub = if single {
                    format!("{} · PID {}", p.name, p.pid)
                } else {
                    trf!("{} · {} Prozesse", "{} · {} processes", p.name, procs.len())
                };
                ui.add(Label::new(rich(sub, 12.0, TEXT3)).truncate());
            });
        });
        let category = match rows::category(snap, st, &rows::group_key(p)) {
            Filter::Apps => "App",
            Filter::Windows => tr("Teil von Windows", "Part of Windows"),
            _ => tr("Läuft im Hintergrund", "Runs in the background"),
        };
        if let Some(text) = explain(&p.name) {
            ui.label(rich(text, 12.5, TEXT2));
        } else {
            let from = info.company.as_ref().map_or(String::new(), |c| format!(" · {c}"));
            ui.label(rich(format!("{category}{from}"), 12.5, TEXT2));
        }
        if info.critical {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icons::WARNING).font(icon_font(13.0)).color(NET));
                ui.label(rich(
                    tr(
                        "Windows braucht diesen Prozess, er lässt sich nicht beenden.",
                        "Windows needs this process, it cannot be ended.",
                    ),
                    12.0,
                    TEXT2,
                ));
            });
        }

        // Aktionen
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!info.critical, |ui| {
                let label = if single { tr("Beenden", "End") } else { tr("Alle beenden", "End all") };
                if button(ui, icons::STOP, label, Some(DANGER), false).clicked() {
                    self.ask_kill(sel, &name);
                }
                if single {
                    let (icon, label) = if p.suspended {
                        (icons::PLAY, tr("Fortsetzen", "Resume"))
                    } else {
                        (icons::PAUSE, tr("Anhalten", "Suspend"))
                    };
                    let tip = tr(
                        "Friert das Programm ein. Es bleibt offen, verbraucht aber keine CPU mehr.",
                        "Freezes the program. It stays open but no longer uses any CPU.",
                    );
                    if button(ui, icon, label, None, false).on_hover_text(tip).clicked() {
                        match actions::suspend(p.key(), !p.suspended) {
                            Ok(()) => self.say(
                                true,
                                format!(
                                    "{name} {}",
                                    if p.suspended {
                                        tr("läuft weiter", "is running again")
                                    } else {
                                        tr("ist angehalten", "is suspended")
                                    }
                                ),
                            ),
                            Err(e) => self.say(false, format!("{name}: {e}")),
                        }
                    }
                }
            });
            if let Some(path) = &info.path
                && button(ui, icons::FOLDER, "", None, false)
                    .on_hover_text(tr("Dateipfad öffnen", "Open file location"))
                    .clicked()
            {
                actions::reveal(path);
            }
            if single {
                let speed = button(ui, icons::SPEED, "", None, false)
                    .on_hover_text(tr("Priorität ändern", "Change priority"));
                Popup::menu(&speed).show(|ui| {
                    ui.set_min_width(170.0);
                    let now = actions::priority(p.key());
                    for (label, class) in actions::PRIORITIES {
                        let label = label.get();
                        if ui.selectable_label(now == Some(class), label).clicked() {
                            match actions::set_priority(p.key(), class) {
                                Ok(()) => self.say(
                                    true,
                                    trf!("Priorität von {name}: {label}", "Priority of {name}: {label}"),
                                ),
                                Err(e) => self.say(false, format!("{name}: {e}")),
                            }
                            ui.close();
                        }
                    }
                });
            }
        });
        ui.add_space(4.0);

        // Verläufe
        let mut sums: [Series; 4] = Default::default();
        let longest = procs
            .iter()
            .filter_map(|p| self.proc_history.get(&p.key()))
            .map(|h| h[0].len())
            .max()
            .unwrap_or(0);
        for (i, s) in sums.iter_mut().enumerate() {
            s.resize(longest, 0.0);
            for h in procs.iter().filter_map(|p| self.proc_history.get(&p.key())) {
                let off = longest - h[i].len();
                h[i].iter().enumerate().for_each(|(j, x)| s[off + j] += x);
            }
        }
        let peak = |s: &Series, min: f32| s.iter().copied().fold(min, f32::max);
        let disk =
            if snap.disk_exact { tr("Datenträger", "Disk") } else { tr("Lesen/Schreiben", "Read/Write") };
        let tiles = [
            ("CPU", percent(v.cpu), CPU, peak(&sums[0], 5.0)),
            ("RAM", bytes(v.ram as f64), RAM, peak(&sums[1], 1e6) * 1.15),
            ("GPU", percent(v.gpu), GPU, peak(&sums[2], 5.0)),
            (disk, rate(v.read + v.write), DISK, peak(&sums[3], 1e5)),
        ];
        let w = (ui.available_width() - 8.0) / 2.0;
        let (block, _) = ui.allocate_exact_size(vec2(ui.available_width(), 2.0 * 72.0 + 8.0), Sense::hover());
        for (i, (label, value, color, max)) in tiles.into_iter().enumerate() {
            let at = vec2((i % 2) as f32 * (w + 8.0), (i / 2) as f32 * 80.0);
            let r = Rect::from_min_size(block.min + at, vec2(w, 72.0));
            let q = ui.painter_at(r);
            q.rect(r, 10, Color32::from_black_alpha(45), Stroke::new(1.0, white(18)), StrokeKind::Inside);
            area(
                &q,
                Rect::from_min_max(r.min + vec2(1.0, 32.0), r.max - vec2(1.0, 4.0)),
                &sums[i],
                max,
                color,
                0.3,
            );
            let lw =
                text(&q, r.min + vec2(10.0, 15.0), Align2::LEFT_CENTER, label, font(11.5), TEXT2, w * 0.55)
                    .right();
            text(
                &q,
                pos2(r.right() - 10.0, r.top() + 15.0),
                Align2::RIGHT_CENTER,
                value,
                semi(13.5),
                TEXT,
                r.right() - 14.0 - lw,
            );
        }

        heading(ui, tr("Speicher", "Memory"));
        let sum = |f: fn(&Proc) -> u64| bytes(procs.iter().map(|p| f(p)).sum::<u64>() as f64);
        fact_tip(
            ui,
            tr("Im RAM", "In RAM"),
            &sum(|p| p.ram),
            tr(
                "Gehört nur diesem Prozess. Das zeigt auch der Task-Manager.",
                "Belongs only to this process. Task Manager shows the same.",
            ),
        );
        if self.set.show_hidden {
            fact_tip(
                ui,
                tr("Versteckt", "Hidden"),
                &sum(Proc::hidden),
                tr(
                    "Reserviert, aber gerade nicht im RAM sichtbar: ausgelagert, komprimiert oder noch nie benutzt.",
                    "Reserved, but currently not visible in RAM: paged out, compressed or never used yet.",
                ),
            );
            fact_tip(
                ui,
                tr("Im Windows-Kern", "In the Windows kernel"),
                &sum(|p| p.kernel),
                tr(
                    "Speicher, den Windows intern für diesen Prozess führt.",
                    "Memory that Windows keeps internally for this process.",
                ),
            );
        }
        fact_tip(
            ui,
            tr("Geteilt", "Shared"),
            &sum(|p| p.working_set.saturating_sub(p.ram)),
            tr(
                "Bibliotheken und Daten, die mehrere Prozesse gemeinsam nutzen. Zählt bei jedem mit, belegt den RAM aber nur einmal.",
                "Libraries and data used by several processes. Counted for each of them, but occupies RAM only once.",
            ),
        );
        fact(ui, tr("Grafikspeicher", "Graphics memory"), &bytes(v.vram as f64));

        if single {
            if let Some(s) = st.services.get(&p.pid).filter(|s| !s.is_empty()) {
                heading(ui, if s.len() == 1 { tr("Dienst", "Service") } else { tr("Dienste", "Services") });
                for s in s {
                    ui.label(rich(s, 12.5, TEXT));
                }
            }
            heading(ui, tr("Angaben", "Details"));
            if let Some(w) = &p.window {
                fact(ui, tr("Fenster", "Window"), w);
            }
            fact(ui, tr("Gestartet", "Started"), &started(p.created));
            fact(ui, tr("CPU-Zeit", "CPU time"), &duration((p.cpu_time / 10_000_000) as u64));
            if let Some(parent) = snap.procs.iter().find(|q| q.pid == p.ppid && q.created <= p.created) {
                fact(
                    ui,
                    tr("Gestartet von", "Started by"),
                    &format!("{} ({})", rows::title(parent, st), parent.pid),
                );
            }
            if let Some(u) = &info.user {
                fact(ui, tr("Benutzer", "User"), u);
            }
            if let Some(c) = &info.company {
                fact(ui, tr("Hersteller", "Publisher"), c);
            }
        } else {
            heading(ui, tr("Angaben", "Details"));
        }
        fact(ui, "Threads", &count(procs.iter().map(|p| p.threads).sum()));
        fact(ui, "Handles", &count(procs.iter().map(|p| p.handles).sum()));
        if single {
            fact(ui, tr("Sitzung", "Session"), &p.session.to_string());
        }
        if let Some(path) = &info.path {
            long(ui, tr("Pfad", "Path"), path);
        }
        if single && let Some(c) = &info.command {
            long(ui, tr("Befehlszeile", "Command line"), c);
        }
        ui.add_space(6.0);
    }
}

fn heading(ui: &mut Ui, s: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(s).font(semi(13.0)));
}

fn fact(ui: &mut Ui, key: &str, value: &str) {
    fact_tip(ui, key, value, "");
}

fn fact_tip(ui: &mut Ui, key: &str, value: &str, tip: &str) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let k = text(ui.painter(), r.left_center(), Align2::LEFT_CENTER, key, font(12.5), TEXT2, r.width() * 0.5);
    text(
        ui.painter(),
        r.right_center(),
        Align2::RIGHT_CENTER,
        value,
        font(12.5),
        TEXT,
        r.right() - k.right() - 14.0,
    );
    if !tip.is_empty() {
        resp.on_hover_text(tip);
    }
}

/// Langer Text mit Kopierknopf. Sehr lange Befehlszeilen werden gekürzt angezeigt.
fn long(ui: &mut Ui, key: &str, value: &str) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(rich(key, 12.5, TEXT2));
        let copy = Button::new(RichText::new(icons::COPY).font(icon_font(11.5)).color(TEXT2)).frame(false);
        if ui.add(copy).on_hover_text(tr("Kopieren", "Copy")).clicked() {
            ui.ctx().copy_text(value.to_owned());
        }
    });
    let short: String = value.chars().take(400).collect();
    let shown = if short.len() < value.len() { short + " …" } else { short };
    ui.add(egui::Label::new(rich(shown, 12.0, TEXT)).wrap_mode(TextWrapMode::Wrap));
}

/// Windows-Zeitstempel (100-ns-Schritte seit 1601) als "heute 14:05, vor 2 h 3 min".
fn started(created: i64) -> String {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
    const TO_UNIX: i64 = 11_644_473_600;
    if created <= 0 {
        return tr("mit Windows", "with Windows").into();
    }
    let now =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let ago = (now - (created / 10_000_000 - TO_UNIX)).max(0) as u64;
    let utc = FILETIME { dwLowDateTime: created as u32, dwHighDateTime: (created >> 32) as u32 };
    let mut local = utc;
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe {
        FileTimeToLocalFileTime(&utc, &mut local);
        crate::win::FileTimeToSystemTime(&local, (&raw mut t).cast());
    }
    let (day, month, h, m, ago) = (t.wDay, t.wMonth, t.wHour, t.wMinute, duration(ago));
    const MONTHS: [&str; 12] =
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let name = MONTHS[(month as usize).clamp(1, 12) - 1];
    if english() {
        format!("{day} {name} {h:02}:{m:02}, {ago} ago")
    } else {
        format!("{day:02}.{month:02}. {h:02}:{m:02}, vor {ago}")
    }
}
