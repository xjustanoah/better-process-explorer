#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod app;
mod details;
mod info;
mod lang;
mod pdh;
mod rows;
mod sampler;
mod settings;
mod theme;
mod win;

use eframe::egui::{IconData, ViewportBuilder};

fn main() -> eframe::Result {
    if std::env::args().any(|a| a == "--dump") {
        dump();
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("Better Process Explorer")
            .with_icon(icon())
            .with_inner_size([1240.0, 820.0])
            .with_min_inner_size([900.0, 600.0])
            .with_decorations(false)
            .with_transparent(true),
        centered: true,
        ..Default::default()
    };
    eframe::run_native("Better Process Explorer", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}

/// Zwei versetzte Glasscheiben, wie oben links im Fenster.
fn icon() -> IconData {
    const N: usize = 64;
    let mut rgba = vec![0u8; N * N * 4];
    let mut pane = |x0: f32, y0: f32, size: f32, radius: f32, c: [f32; 3], a: f32| {
        for y in 0..N {
            for x in 0..N {
                // Abstand zu einem Rechteck mit runden Ecken, weich gekantet.
                let h = size / 2.0;
                let dx = ((x as f32 + 0.5 - x0 - h).abs() - h + radius).max(0.0);
                let dy = ((y as f32 + 0.5 - y0 - h).abs() - h + radius).max(0.0);
                let cover = (radius - dx.hypot(dy) + 0.5).clamp(0.0, 1.0) * a;
                let px = &mut rgba[(y * N + x) * 4..][..4];
                let under = px[3] as f32 / 255.0;
                let out = cover + under * (1.0 - cover);
                if out > 0.0 {
                    for i in 0..3 {
                        px[i] = ((c[i] * cover + px[i] as f32 * under * (1.0 - cover)) / out) as u8;
                    }
                    px[3] = (out * 255.0) as u8;
                }
            }
        }
    };
    pane(4.0, 4.0, 40.0, 11.0, [51.0, 140.0, 237.0], 1.0);
    pane(20.0, 20.0, 40.0, 11.0, [226.0, 77.0, 139.0], 0.82);
    IconData { rgba, width: N as u32, height: N as u32 }
}

/// Gibt eine Messung als Text aus, zum Vergleichen mit anderen Werkzeugen.
fn dump() {
    let mut s = sampler::Sampler::new();
    s.sample();
    std::thread::sleep(std::time::Duration::from_secs(1));
    let t = std::time::Instant::now();
    let snap = s.sample();
    let took = t.elapsed();
    let mb = |b: u64| b as f64 / 1048576.0;
    println!("Messdauer {took:?}");
    println!("CPU {:.1} %  {:.0} MHz  {} Kerne", snap.cpu.total, snap.cpu.mhz, snap.cpu.cores.len());
    let m = &snap.mem;
    println!("RAM eingebaut {:.0}  nutzbar {:.0}  belegt {:.0} MB", mb(m.installed), mb(m.total), mb(m.used));
    println!("  Programme {:.0}  versteckt {:.0} MB", mb(m.programs), mb(m.hidden));
    for p in &m.hidden_parts {
        println!("    {:<28}{:>8.0} MB", p.name.get(), mb(p.bytes));
    }
    println!(
        "  Standby {:.0}  frei {:.0}  Commit {:.0}/{:.0} MB",
        mb(m.standby),
        mb(m.free),
        mb(m.commit),
        mb(m.commit_limit)
    );
    println!(
        "GPU {:.1} %  VRAM {:.0}/{:.0} MB  geteilt {:.0} MB  {:?}",
        snap.gpu.total,
        mb(snap.gpu.vram_used),
        mb(snap.gpu.vram_total),
        mb(snap.gpu.shared_used),
        snap.gpu.engines
    );
    for d in &snap.disks {
        println!(
            "Disk {}  aktiv {:.1} %  lesen {:.0}  schreiben {:.0} B/s",
            d.name, d.active, d.read, d.write
        );
    }
    for n in &snap.nets {
        println!("Netz {}  ab {:.0}  auf {:.0} B/s", n.name, n.down, n.up);
    }
    println!(
        "{} Prozesse  {} Threads  {} Handles  Datenträger exakt: {}",
        snap.procs.len(),
        snap.threads,
        snap.handles,
        snap.disk_exact
    );
    let mut procs = snap.procs.clone();
    procs.sort_by_key(|p| std::cmp::Reverse(p.ram));
    for p in procs.iter().take(12) {
        println!(
            "{:>7} {:<32} CPU {:>5.1}  RAM {:>7.1}  WS {:>7.1}  versteckt {:>7.1}  GPU {:>4.1}  VRAM {:>6.0}  {}",
            p.pid,
            p.name,
            p.cpu,
            mb(p.ram),
            mb(p.working_set),
            mb(p.hidden()),
            p.gpu,
            mb(p.vram),
            p.window.as_deref().map_or("", |_| "[Fenster]")
        );
    }
}
