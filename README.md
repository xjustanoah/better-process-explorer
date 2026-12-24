# Better Process Explorer

A process explorer for Windows with a glass interface, written in Rust. It shows CPU, RAM, GPU, disk and network for every process, and it shows the RAM that no process accounts for.

![Better Process Explorer](docs/screenshot.png)

## Features

- **Overview cards** for CPU, RAM, GPU, disk and network with a two-minute history. Click a card to open its detail panel: per-core load, GPU engines and VRAM, per-drive active time or network adapters.
- **Process table** with CPU, RAM, hidden memory, GPU, VRAM, disk and PID. Values are shaded by size, so the heavy processes stand out.
- **Grouped, tree or list view.** The grouped view combines all processes of one program, for example the 25 processes of a browser.
- **Readable names.** Each process shows its file description instead of only the file name, and common Windows processes come with a short explanation. `svchost.exe` shows the services running inside it.
- **Actions:** end a process or a whole group, suspend and resume, change priority, open the file location. Processes that Windows needs to keep running cannot be ended.
- **Search and filters** by name, window title, service or PID, and by apps, background processes or Windows.
- **German and English.** Switch with the gear icon. On first start the language follows Windows.
- **Lightweight.** One sample takes about 6 ms, and the app uses well under 1% CPU.

## Hidden RAM

Task Manager shows how much RAM is in use, but the numbers of the individual processes add up to far less. On a typical PC several gigabytes are unaccounted for. The **Hidden RAM** button makes that memory visible:

| Display | Meaning |
|---|---|
| "Hidden RAM" row | RAM in use minus the sum of the RAM column. Expands into its parts: compressed memory, kernel pools, Windows code and drivers, active file cache, modified pages and the rest. |
| "Hidden" column | Memory a process has reserved that is not part of its RAM value: paged out, compressed or never touched. |
| RAM panel | Splits all physical memory into programs, hidden, cache and free. |

The row and the column measure different things and cannot be added up. The "Shared, drivers and rest" part covers memory that Windows does not break down further without kernel tools, such as shared libraries, driver-locked memory, virtual machines and page tables.

## Download

Prebuilt executables appear on the [Releases](../../releases) page. The app is a single `.exe` and needs no installation.

## Building from source

Requirements:

- Windows 10 or 11
- [Rust](https://rustup.rs) 1.88 or later with the MSVC toolchain
- Visual Studio Build Tools with the C++ workload

```powershell
git clone https://github.com/xjustanoah/better-process-explorer
cd better-process-explorer
cargo run --release
```

If the linker fails with `LNK1104`, the folder path is too long. Move the project to a shorter path.

`BetterProcessExplorer.exe --dump | more` prints a single measurement as text, which is handy for comparing values with other tools.

## Keyboard shortcuts

| Key | Action |
|---|---|
| Ctrl+F | Search |
| ↑ ↓ | Move selection |
| ← → | Collapse or expand a group |
| Del | End the selected process, with confirmation |
| Esc | Clear the search or close the side panel |
| Alt+F4 | Close the app |

## Notes

- The glass effect needs Windows 11 22H2 or later. On older versions the background is nearly opaque.
- Network usage is shown for the whole PC only. Windows provides it per process only through event tracing with admin rights.
- Without admin rights some protected processes show no path, user or icon. **Restart as admin** in the title bar fixes this and also lets you end processes of other users.
- Settings are stored in `%LOCALAPPDATA%\BetterProcessExplorer\settings.txt`.

## How it measures

| Value | Source |
|---|---|
| Processes, CPU time, memory, per-process disk I/O | `NtQuerySystemInformation` |
| Per-core CPU load | `NtQuerySystemInformation` |
| Memory composition, disks, GPU engines and VRAM | Performance counters (PDH) |
| Network | `GetIfTable2`, physical adapters only |
| Graphics card name and memory size | DXGI |

## Project structure

| File | Contents |
|---|---|
| `src/sampler.rs` | Measurement, runs on its own thread |
| `src/info.rs` | File description, icon, user, services, explanations |
| `src/actions.rs` | End, suspend, priority, admin restart |
| `src/rows.rs` | Grouping, filtering, sorting |
| `src/app.rs`, `src/details.rs` | Window, table, side panel |
| `src/theme.rs` | Glass look, colors, charts |
| `src/lang.rs` | German and English |

## License

[MIT](LICENSE)
