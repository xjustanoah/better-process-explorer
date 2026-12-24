//! Baut aus einer Messung die sichtbaren Tabellenzeilen: gruppiert, als Baum oder als Liste.

use crate::info::{Info, Store};
use crate::lang::{english, tr};
use crate::sampler::{Key, Proc, Snapshot};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Groups,
    Tree,
    List,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Apps,
    Background,
    Windows,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Col {
    Name,
    Cpu,
    Ram,
    Hidden,
    Gpu,
    Vram,
    Disk,
    Pid,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum RowId {
    Hidden,
    Part(usize),
    Group(String),
    Proc(Key),
}

#[derive(Clone, Copy, Default)]
pub struct Values {
    pub cpu: f32,
    pub ram: u64,
    pub hidden: u64,
    pub gpu: f32,
    pub vram: u64,
    pub read: f64,
    pub write: f64,
}

impl Values {
    pub fn of(p: &Proc) -> Self {
        Self {
            cpu: p.cpu,
            ram: p.ram,
            hidden: p.hidden(),
            gpu: p.gpu,
            vram: p.vram,
            read: p.read,
            write: p.write,
        }
    }
    pub fn add(&mut self, o: &Self) {
        self.cpu += o.cpu;
        self.ram += o.ram;
        self.hidden += o.hidden;
        self.gpu = (self.gpu + o.gpu).min(100.0);
        self.vram += o.vram;
        self.read += o.read;
        self.write += o.write;
    }
}

pub struct Row {
    pub id: RowId,
    pub depth: usize,
    /// None: nicht aufklappbar.
    pub open: Option<bool>,
    pub title: String,
    pub sub: String,
    pub count: usize,
    pub icon: Option<String>,
    pub v: Values,
    pub pid: Option<u32>,
    pub suspended: bool,
}

pub struct Options<'a> {
    pub view: View,
    pub filter: Filter,
    pub search: &'a str,
    pub sort: Col,
    pub descending: bool,
    pub show_hidden: bool,
    pub expanded: &'a HashSet<RowId>,
    /// Im Baum ist alles offen, hier stehen die Ausnahmen.
    pub collapsed: &'a HashSet<Key>,
}

pub fn is_svchost(p: &Proc) -> bool {
    p.name.eq_ignore_ascii_case("svchost.exe")
}

pub fn group_key(p: &Proc) -> String {
    p.name.to_lowercase()
}

/// Verständlicher Name eines einzelnen Prozesses.
pub fn title(p: &Proc, st: &Store) -> String {
    if is_svchost(p) {
        return match st.services.get(&p.pid).map(Vec::as_slice) {
            Some([one]) => one.clone(),
            Some([first, rest @ ..]) => format!("{first} +{}", rest.len()),
            _ => tr("Windows-Dienst", "Windows service").into(),
        };
    }
    base_title(p, st.info.get(&p.key()).map(|i| &**i))
}

fn base_title(p: &Proc, info: Option<&Info>) -> String {
    match p.name.as_str() {
        "System" => return tr("Windows-Kern", "Windows kernel").into(),
        "Registry" => return tr("Windows-Registrierung", "Windows registry").into(),
        "Secure System" => return tr("Geschützter Windows-Bereich", "Protected Windows area").into(),
        // Geschützte Prozesse verraten weder Pfad noch Beschreibung.
        "MsMpEng.exe" => return "Microsoft Defender".into(),
        "NisSrv.exe" => return tr("Microsoft Defender (Netzwerk)", "Microsoft Defender (network)").into(),
        "dwm.exe" => return tr("Fensterdarstellung", "Desktop window rendering").into(),
        "fontdrvhost.exe" => return tr("Windows-Schriftarten", "Windows fonts").into(),
        "CompatTelRunner.exe" => {
            return tr("Windows-Kompatibilitätsprüfung", "Windows compatibility check").into();
        }
        "csrss.exe" => return tr("Windows-Fensterverwaltung", "Windows client/server runtime").into(),
        "smss.exe" => return tr("Windows-Sitzungen", "Windows session manager").into(),
        "services.exe" => return tr("Windows-Dienststeuerung", "Windows service control").into(),
        "wininit.exe" => return tr("Windows-Start", "Windows startup").into(),
        _ => {}
    }
    info.and_then(
        |i| if english() { i.title_en.clone().or_else(|| i.title.clone()) } else { i.title.clone() },
    )
    .unwrap_or_else(|| p.name.strip_suffix(".exe").unwrap_or(&p.name).to_owned())
}

/// Titel innerhalb einer Gruppe: dort heißen sonst alle gleich.
fn member_title(p: &Proc, st: &Store) -> String {
    if let Some(w) = &p.window {
        return w.clone();
    }
    if is_svchost(p) {
        return title(p, st);
    }
    let info = st.info.get(&p.key());
    // Chromium-Programme (Browser, Discord, Spotify …) verraten die Rolle in der Befehlszeile.
    let role = info.and_then(|i| i.command.as_deref()).and_then(|c| c.split("--type=").nth(1));
    if let Some(role) = role {
        return match role.split([' ', '"']).next().unwrap_or("") {
            "renderer" => tr("Seite oder Tab", "Page or tab"),
            "gpu-process" => tr("Grafikausgabe", "Graphics output"),
            "utility" => tr("Hilfsdienst", "Utility service"),
            "crashpad-handler" => tr("Absturzmelder", "Crash reporter"),
            _ => tr("Unterprozess", "Subprocess"),
        }
        .into();
    }
    title(p, st)
}

/// Kategorie je Programmname: ein Fenster macht die ganze Gruppe zur App.
fn categories(snap: &Snapshot, st: &Store) -> HashMap<String, Filter> {
    let mut map = HashMap::new();
    for p in &snap.procs {
        let c = if p.window.is_some() {
            Filter::Apps
        } else if st.info.get(&p.key()).is_some_and(|i| i.system) {
            Filter::Windows
        } else {
            Filter::Background
        };
        let e = map.entry(group_key(p)).or_insert(c);
        if c == Filter::Apps {
            *e = c;
        }
    }
    map
}

pub fn category(snap: &Snapshot, st: &Store, group: &str) -> Filter {
    categories(snap, st).get(group).copied().unwrap_or(Filter::Background)
}

fn compare(o: &Options<'_>, a: (&Values, &str, u32), b: (&Values, &str, u32)) -> std::cmp::Ordering {
    let name = || a.1.to_lowercase().cmp(&b.1.to_lowercase());
    let ord = match o.sort {
        Col::Name => name(),
        Col::Cpu => a.0.cpu.total_cmp(&b.0.cpu),
        Col::Ram => a.0.ram.cmp(&b.0.ram),
        Col::Hidden => a.0.hidden.cmp(&b.0.hidden),
        Col::Gpu => a.0.gpu.total_cmp(&b.0.gpu),
        Col::Vram => a.0.vram.cmp(&b.0.vram),
        Col::Disk => (a.0.read + a.0.write).total_cmp(&(b.0.read + b.0.write)),
        Col::Pid => a.2.cmp(&b.2),
    };
    let ord = if o.descending { ord.reverse() } else { ord };
    // Gleichstand immer gleich auflösen, sonst springen Zeilen.
    ord.then_with(name).then(a.2.cmp(&b.2))
}

pub fn build(snap: &Snapshot, st: &Store, o: &Options<'_>) -> Vec<Row> {
    let mut rows = Vec::new();
    let query = o.search.trim().to_lowercase();
    if o.show_hidden && query.is_empty() && o.filter == Filter::All {
        hidden_rows(snap, o, &mut rows);
    }
    let cats = categories(snap, st);
    let matches = |p: &Proc| {
        (o.filter == Filter::All || cats.get(&group_key(p)) == Some(&o.filter))
            && (query.is_empty()
                || p.name.to_lowercase().contains(&query)
                || p.pid.to_string() == query
                || title(p, st).to_lowercase().contains(&query)
                || p.window.as_ref().is_some_and(|w| w.to_lowercase().contains(&query))
                || st
                    .services
                    .get(&p.pid)
                    .is_some_and(|s| s.iter().any(|s| s.to_lowercase().contains(&query))))
    };
    let mut procs: Vec<&Proc> = snap.procs.iter().filter(|p| matches(p)).collect();
    let narrowed = !query.is_empty() || o.filter != Filter::All;

    let row = |p: &Proc, title: String, depth: usize, open: Option<bool>| Row {
        id: RowId::Proc(p.key()),
        depth,
        open,
        sub: p.name.clone(),
        title,
        count: 1,
        icon: st.info.get(&p.key()).and_then(|i| i.path.clone()),
        v: Values::of(p),
        pid: Some(p.pid),
        suspended: p.suspended,
    };

    match o.view {
        View::Groups => {
            let mut groups: HashMap<String, (Values, Vec<&Proc>)> = HashMap::new();
            for p in procs {
                let g = groups.entry(group_key(p)).or_default();
                g.0.add(&Values::of(p));
                g.1.push(p);
            }
            let mut groups: Vec<_> = groups
                .into_iter()
                .map(|(key, (v, mut members))| {
                    members.sort_by_key(|p| (p.created, p.pid));
                    let first = members[0];
                    let name = if is_svchost(first) && members.len() > 1 {
                        tr("Windows-Dienste", "Windows services").into()
                    } else {
                        title(first, st)
                    };
                    (key, v, name, members)
                })
                .collect();
            groups.sort_by(|a, b| compare(o, (&a.1, &a.2, a.3[0].pid), (&b.1, &b.2, b.3[0].pid)));
            for (key, v, name, mut members) in groups {
                if members.len() == 1 {
                    rows.push(row(members[0], name, 0, None));
                    continue;
                }
                let id = RowId::Group(key);
                let open = o.expanded.contains(&id);
                rows.push(Row {
                    id,
                    open: Some(open),
                    count: members.len(),
                    title: name,
                    v,
                    pid: None,
                    suspended: members.iter().all(|p| p.suspended),
                    ..row(members[0], String::new(), 0, None)
                });
                if open {
                    let mut m: Vec<_> =
                        members.drain(..).map(|p| (p, Values::of(p), member_title(p, st))).collect();
                    m.sort_by(|a, b| compare(o, (&a.1, &a.2, a.0.pid), (&b.1, &b.2, b.0.pid)));
                    rows.extend(m.into_iter().map(|(p, _, t)| row(p, t, 1, None)));
                }
            }
        }
        // Gefiltert hätte der Baum Lücken, deshalb dann flach.
        View::Tree if !narrowed => {
            let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, *p)).collect();
            let mut children: HashMap<u32, Vec<&Proc>> = HashMap::new();
            let mut roots = Vec::new();
            for p in &procs {
                // Die Eltern-PID kann längst neu vergeben sein: Eltern müssen älter sein.
                match by_pid.get(&p.ppid) {
                    Some(parent) if parent.pid != p.pid && parent.created <= p.created => {
                        children.entry(p.ppid).or_default().push(p)
                    }
                    _ => roots.push(*p),
                }
            }
            let sort = |v: &mut Vec<&Proc>| {
                v.sort_by(|a, b| {
                    compare(o, (&Values::of(a), &title(a, st), a.pid), (&Values::of(b), &title(b, st), b.pid))
                })
            };
            sort(&mut roots);
            children.values_mut().for_each(sort);
            let mut stack: Vec<(&Proc, usize)> = roots.into_iter().rev().map(|p| (p, 0)).collect();
            let mut seen = HashSet::new();
            while let Some((p, depth)) = stack.pop() {
                if !seen.insert(p.pid) {
                    continue;
                }
                let kids = children.get(&p.pid);
                let open = !o.collapsed.contains(&p.key());
                rows.push(row(p, title(p, st), depth, kids.map(|_| open)));
                if let Some(kids) = kids.filter(|_| open) {
                    stack.extend(kids.iter().rev().map(|c| (*c, depth + 1)));
                }
            }
        }
        View::Tree | View::List => {
            procs.sort_by(|a, b| {
                compare(o, (&Values::of(a), &title(a, st), a.pid), (&Values::of(b), &title(b, st), b.pid))
            });
            rows.extend(procs.into_iter().map(|p| row(p, title(p, st), 0, None)));
        }
    }
    rows
}

fn hidden_rows(snap: &Snapshot, o: &Options<'_>, rows: &mut Vec<Row>) {
    let blank = |id, depth, open, title: &str, sub: &str, ram| Row {
        id,
        depth,
        open,
        title: title.into(),
        sub: sub.into(),
        count: 1,
        icon: None,
        v: Values { ram, ..Default::default() },
        pid: None,
        suspended: false,
    };
    let open = o.expanded.contains(&RowId::Hidden);
    rows.push(blank(
        RowId::Hidden,
        0,
        Some(open),
        tr("Verstecktes RAM", "Hidden RAM"),
        tr("belegt, aber bei keinem Prozess sichtbar", "in use, but not shown by any process"),
        snap.mem.hidden,
    ));
    if open {
        for (i, p) in sorted_parts(snap) {
            rows.push(blank(RowId::Part(i), 1, None, p.name.get(), "", p.bytes));
        }
    }
}

/// Anteile des versteckten RAMs, größter zuerst, mit ihrem festen Index.
pub fn sorted_parts(snap: &Snapshot) -> Vec<(usize, &crate::sampler::HiddenPart)> {
    let mut v: Vec<_> = snap.mem.hidden_parts.iter().enumerate().collect();
    v.sort_by_key(|(_, p)| std::cmp::Reverse(p.bytes));
    v
}

/// Alle Prozesse, für die eine Auswahl steht.
pub fn members<'a>(snap: &'a Snapshot, id: &RowId) -> Vec<&'a Proc> {
    match id {
        RowId::Proc(k) => snap.procs.iter().filter(|p| p.key() == *k).collect(),
        RowId::Group(g) => snap.procs.iter().filter(|p| group_key(p) == *g).collect(),
        _ => Vec::new(),
    }
}

pub fn info_of(st: &Store, p: &Proc) -> Arc<Info> {
    st.info.get(&p.key()).cloned().unwrap_or_default()
}
