use baseview::{Size, WindowHandle, WindowOpenOptions, WindowScalePolicy};
use egui_baseview::{EguiWindow, GraphicsConfig};
use raw_window_handle::HasRawWindowHandle;
use std::sync::atomic::Ordering;
use superduper_synth_core::gui as core_gui;
use superduper_synth_core::ui_kit::{card, Ctl};

use crate::presets::PRESETS;
use crate::{try_load_nam, PARAMS, P_DRIVE, P_INPUT, P_MIX, P_OUTPUT, P_TONE, SharedParams};

fn nam_library_dir() -> std::path::PathBuf {
    superduper_synth_core::home_dir().join(".superduper-dsp/nam")
}

/// An entry in the library view — path plus a quick "loadable?" check
/// so the GUI can grey-out broken files and skip them in prev/next.
#[derive(Clone)]
pub struct LibraryEntry {
    pub path: std::path::PathBuf,
    /// `None` if the file loads cleanly; `Some(reason)` if loading would
    /// fail (unsupported arch / FiLM / bad JSON / etc.). Computed once at
    /// scan time so we don't re-parse every frame.
    pub unsupported_reason: Option<String>,
    /// Architecture string from the JSON header if it parsed, otherwise
    /// "?". Shown next to the name as a small badge.
    pub arch: String,
}

/// Refresh the list of available `.nam` files in the user's library.
/// Each entry includes a pre-flight check so unsupported models can be
/// marked clearly in the picker without trying to fully load them.
fn scan_library() -> Vec<LibraryEntry> {
    let dir = nam_library_dir();
    let mut out = Vec::new();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(read) = std::fs::read_dir(&dir) {
        for entry in read.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("nam") {
                continue;
            }
            let (arch, unsupported_reason) = preflight(&path);
            out.push(LibraryEntry {
                path,
                arch,
                unsupported_reason,
            });
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Quick header-only validation — reads the JSON, extracts the
/// architecture, and tries to dispatch through `NamModel::from_nam_file`
/// (which catches FiLM / grouped / unknown-arch issues without
/// running inference).
fn preflight(path: &std::path::Path) -> (String, Option<String>) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return ("?".into(), Some("read failed".into()));
    };
    let Ok(file) = superduper_synth_core::nam::load_from_json(&text) else {
        return ("?".into(), Some("invalid JSON".into()));
    };
    let arch = file.architecture.clone();
    match superduper_synth_core::nam::NamModel::validate(&file) {
        Ok(_) => (arch, None),
        Err(e) => (arch, Some(e.to_string())),
    }
}

/// Copy a `.nam` file the user dropped on the plugin window into the
/// library. Returns the new path in the library. If a file with the
/// same name already exists, the new copy is renamed with a `(2)` /
/// `(3)` / … suffix so we never silently overwrite a user's existing
/// model.
fn import_nam_into_library(src: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    if src.extension().and_then(|s| s.to_str()) != Some("nam") {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a .nam file",
        ));
    }
    let dir = nam_library_dir();
    std::fs::create_dir_all(&dir)?;
    let stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("model");
    let mut candidate = dir.join(format!("{stem}.nam"));
    let mut n = 2;
    while candidate.exists() {
        candidate = dir.join(format!("{stem} ({n}).nam"));
        n += 1;
    }
    std::fs::copy(src, &candidate)?;
    Ok(candidate)
}

/// Open the library directory in the OS file manager. Best-effort —
/// failures are silent (the GUI shows the path so the user can navigate
/// manually if `open` is missing).
fn open_library_in_file_manager() {
    let dir = nam_library_dir();
    let _ = std::fs::create_dir_all(&dir);
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(&dir).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer").arg(&dir).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
    }
}

/// Download a `.nam` from a URL into the library directory. Runs on a
/// detached thread because the network call must not block the GUI
/// loop. Sends the resulting `PathBuf` (or error string) back via the
/// `mpsc::Sender` so the GUI can refresh the library when it lands.
fn download_nam_url(
    url: String,
    tx: std::sync::mpsc::Sender<Result<std::path::PathBuf, String>>,
) {
    std::thread::spawn(move || {
        // Pull the filename off the URL. If the URL doesn't end in .nam
        // we still try, but warn the user.
        let stem = url
            .rsplit('/')
            .next()
            .and_then(|s| s.split('?').next())
            .and_then(|s| s.split('#').next())
            .unwrap_or("download")
            .trim_end_matches(".nam");
        let dir = nam_library_dir();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            let _ = tx.send(Err(format!("create dir: {e}")));
            return;
        }
        let mut candidate = dir.join(format!("{stem}.nam"));
        let mut n = 2;
        while candidate.exists() {
            candidate = dir.join(format!("{stem} ({n}).nam"));
            n += 1;
        }
        // We don't bundle an HTTP client to keep the dep tree small;
        // shell out to `curl` (available on all 3 target OSes).
        let status = std::process::Command::new("curl")
            .args(["-sLf", "--max-time", "60", "-o"])
            .arg(&candidate)
            .arg(&url)
            .status();
        match status {
            Ok(s) if s.success() => {
                // Smoke-validate that it parses as JSON to avoid leaving
                // an HTML 404 page sitting in the library.
                let bytes = std::fs::read_to_string(&candidate).unwrap_or_default();
                if !bytes.trim_start().starts_with('{') {
                    let _ = std::fs::remove_file(&candidate);
                    let _ = tx.send(Err(format!("URL did not return JSON: {url}")));
                    return;
                }
                let _ = tx.send(Ok(candidate));
            }
            Ok(s) => {
                let _ = std::fs::remove_file(&candidate);
                let _ = tx.send(Err(format!("curl exit code {}", s.code().unwrap_or(-1))));
            }
            Err(e) => {
                let _ = tx.send(Err(format!("curl spawn failed: {e}")));
            }
        }
    });
}

pub const DEFAULT_WIDTH: u32 = 680;
pub const DEFAULT_HEIGHT: u32 = 780;
pub const MIN_WIDTH: u32 = 460;
pub const MIN_HEIGHT: u32 = 360;
pub const MAX_WIDTH: u32 = 1400;
pub const MAX_HEIGHT: u32 = 1200;

pub type ResizeBridge = core_gui::ResizeBridge;
pub fn new_resize_bridge() -> ResizeBridge {
    core_gui::new_resize_bridge(DEFAULT_WIDTH, DEFAULT_HEIGHT)
}

struct GuiState {
    shared: SharedParams,
    resize: ResizeBridge,
    applied_size: (u32, u32),
    selected_preset: Option<usize>,
    preset_names: Vec<&'static str>,
    bar: Option<superduper_synth_core::preset_bar::PresetBar>,
    library: Vec<LibraryEntry>,
    picker: Picker,
    last_load_error: Option<String>,
    pending_delete: Option<std::path::PathBuf>,
    url_input: String,
    download_in_flight: Option<String>,
    download_rx: std::sync::mpsc::Receiver<Result<std::path::PathBuf, String>>,
    download_tx: std::sync::mpsc::Sender<Result<std::path::PathBuf, String>>,
    /// Substring filter — only library entries whose name contains
    /// this (case-insensitive) show up in the picker.
    filter: String,
}

pub fn open_window<P: HasRawWindowHandle>(
    parent: &P,
    shared: SharedParams,
    resize: ResizeBridge,
) -> WindowHandle {
    let (initial_w, initial_h) = core_gui::read_bridge(&resize);
    let settings = WindowOpenOptions {
        title: "SuperDuper NAM".to_string(),
        size: Size::new(initial_w as f64, initial_h as f64),
        scale: WindowScalePolicy::SystemScaleFactor,
        gl_config: Some(Default::default()),
    };
    let preset_idx =
        (shared.active_preset.load(Ordering::Relaxed) as usize).min(PRESETS.len().saturating_sub(1));
    let (download_tx, download_rx) = std::sync::mpsc::channel();
    let state = GuiState {
        shared,
        resize,
        applied_size: (initial_w, initial_h),
        selected_preset: Some(preset_idx),
        bar: None,
        preset_names: PRESETS.iter().map(|p| p.name).collect(),
        library: scan_library(),
        picker: Picker::default(),
        last_load_error: None,
        pending_delete: None,
        url_input: String::new(),
        download_in_flight: None,
        download_rx,
        download_tx,
        filter: String::new(),
    };
    EguiWindow::open_parented(
        parent,
        settings,
        GraphicsConfig::default(),
        state,
        |ctx, _, _| core_gui::install_default_style(ctx),
        |ctx, _queue, state| {
            let want = core_gui::read_bridge(&state.resize);
            if want != state.applied_size {
                core_gui::resize_to(ctx, want);
                state.applied_size = want;
            }
            draw(ctx, state);
            ctx.request_repaint();
        },
    )
}

/// The plugin window without a host, for ui-gallery.
pub struct Headless(GuiState);
impl Headless {
    pub fn new(shared: SharedParams) -> Self {
        let preset = shared
            .active_preset
            .load(std::sync::atomic::Ordering::Relaxed) as usize;
        let (download_tx, download_rx) = std::sync::mpsc::channel();
        Self(GuiState {
            shared,
            resize: new_resize_bridge(),
            applied_size: Self::size(),
            selected_preset: Some(preset),
            bar: None,
            preset_names: PRESETS.iter().map(|p| p.name).collect(),
            library: Vec::new(),
            picker: Picker::default(),
            last_load_error: None,
            pending_delete: None,
            url_input: String::new(),
            download_in_flight: None,
            download_rx,
            download_tx,
            filter: String::new(),
        })
    }
    pub fn size() -> (u32, u32) { (DEFAULT_WIDTH, DEFAULT_HEIGHT) }
    pub fn style(ctx: &egui::Context) { core_gui::install_default_style(ctx) }
    pub fn draw(&mut self, ctx: &egui::Context) { draw(ctx, &mut self.0) }
}

fn draw(ctx: &egui::Context, state: &mut GuiState) {
    egui::CentralPanel::default().show(ctx, |ui| {
        if let Some(i) = superduper_synth_core::preset_bar::header_compat(ui, Some(&state.shared.scope), "SuperDuper NAM", env!("SDSP_BUILD_NUM"), &mut state.bar, &state.preset_names, &mut state.selected_preset, superduper_synth_core::preset_bar::PresetIo { params: &state.shared.params, defs: PARAMS, dirty: &state.shared.dirty_params, ab: &state.shared.ab_snapshot, bypass: &state.shared.bypass, ignore: &[] }) {
            if let Some(preset) = PRESETS.get(i) {
                crate::presets::apply(&state.shared, preset);
                state.shared.active_preset.store(i as u32, Ordering::Relaxed);
            }
        }

        draw_model_controls(ui, state);
    });
}

// At most one worker and one waiting selection per window. Never detach
// a loader that could execute plugin code after the library is unloaded.
#[derive(Default)]
struct Picker {
    next: Option<(u64, std::path::PathBuf)>,
    worker: Option<std::thread::JoinHandle<Result<(), String>>>,
}

impl Drop for Picker {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() { let _ = worker.join(); }
    }
}

impl GuiState {
    fn choose(&mut self, path: std::path::PathBuf) {
        let mut id = self.shared.selection.lock();
        *id += 1;
        self.picker.next = Some((*id, path));
        self.last_load_error = None;
    }

    fn poll_picker(&mut self) {
        if self.picker.worker.as_ref().is_some_and(|h| !h.is_finished()) { return; }
        if let Some(h) = self.picker.worker.take() {
            self.last_load_error = h.join().unwrap_or_else(|_| Err("model loader failed".into())).err();
        }
        let Some((id,path)) = self.picker.next.take() else { return };
        let shared = self.shared.clone();
        self.picker.worker = Some(std::thread::spawn(move || {
            let before = crate::stamp(&path);
            let result = try_load_nam(&path);
            let selection = shared.selection.lock();
            if id != *selection { return Ok(()); }
            let (net,name,rate) = result.map_err(|e| format!("{}: {e}", path.display()))?;
            shared.queue_model(net,name,Some(path),rate);
            *shared.loaded_stamp.lock() = before;
            Ok(())
        }));
    }
}

fn draw_model_controls(ui: &mut egui::Ui, state: &mut GuiState) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        // ============= File-drop accept zone ==============
        // egui exposes raw dropped-file events on the context. We accept
        // any .nam path the user drags from Finder / a browser onto the
        // plugin window and copy it into the library.
        let dropped: Vec<egui::DroppedFile> = ui.input(|i| i.raw.dropped_files.clone());
        for f in dropped {
            if let Some(path) = f.path {
                match import_nam_into_library(&path) {
                    Ok(dest) => {
                        state.library = scan_library();
                        // Auto-load whatever the user dropped — most users
                        // want immediate audio feedback.
                        state.choose(dest);
                    }
                    Err(e) => state.last_load_error = Some(format!("import: {e}")),
                }
            }
        }
        // Show hover feedback while files are mid-drag.
        let hovering = ui.input(|i| !i.raw.hovered_files.is_empty());
        if hovering {
            ui.label(
                egui::RichText::new("DROP .nam FILES HERE")
                    .color(core_gui::GREEN_BRIGHT)
                    .monospace()
                    .strong(),
            );
        }

        // ============= Pending downloads pickup ==============
        if let Ok(result) = state.download_rx.try_recv() {
            state.download_in_flight = None;
            match result {
                Ok(path) => {
                    state.library = scan_library();
                    state.choose(path);
                }
                Err(e) => state.last_load_error = Some(e),
            }
        }

        // ============= Filtered library view (used by both header arrows
        // and the list below). Filter is case-insensitive substring match.
        // Prev/next arrows also skip entries we already know are
        // unsupported — no point landing on a model that will only
        // re-display the same error.
        let filter_lower = state.filter.to_lowercase();
        let filtered_indices: Vec<usize> = state
            .library
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                let name = e
                    .path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                if filter_lower.is_empty() || name.contains(&filter_lower) {
                    Some(i)
                } else {
                    None
                }
            })
            .collect();
        // For arrow navigation: same as filtered, but skip unsupported.
        let nav_indices: Vec<usize> = filtered_indices
            .iter()
            .copied()
            .filter(|&i| {
                state
                    .library
                    .get(i)
                    .map(|e| e.unsupported_reason.is_none())
                    .unwrap_or(false)
            })
            .collect();

        // Find current model's position in the navigation view.
        let current_name = state.shared.current_model_name.lock().clone();
        let current_idx_in_nav = nav_indices.iter().position(|&i| {
            state
                .library
                .get(i)
                .map(|e| {
                    e.path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .map(|s| s == current_name)
                        .unwrap_or(false)
                })
                .unwrap_or(false)
        });

        // Load helper closure — invoked by arrow buttons + list clicks.
        let load_by_lib_index = |state: &mut GuiState, lib_idx: usize| {
            if let Some(entry) = state.library.get(lib_idx).cloned() {
                state.choose(entry.path);
            }
        };

        // The model runs at the host rate, unresampled: say so when they differ.
        if let Some(w) = crate::rate_mismatch(
            state.shared.model_sr.load(std::sync::atomic::Ordering::Relaxed),
            state.shared.host_sr.load(std::sync::atomic::Ordering::Relaxed),
        ) {
            ui.label(egui::RichText::new(w).color(egui::Color32::from_rgb(230, 160, 90)).monospace().small());
        }

        // ============= Model header: name + prev/next + position indicator
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(format!("model: {}", current_name))
                    .color(core_gui::GREEN_BRIGHT)
                    .monospace(),
            );
            ui.add_space(8.0);
            // Prev/Next walks through *navigable* entries only
            // (filtered + supported), wraps around. Unsupported files
            // remain visible in the list but you can't accidentally
            // arrow into them.
            let total = nav_indices.len();
            let enabled = total > 0;
            if enabled
                && ui
                    .selectable_label(
                        false,
                        egui::RichText::new("[<]").color(core_gui::GREEN).monospace(),
                    )
                    .on_hover_text("previous loadable model")
                    .clicked()
            {
                let pos = current_idx_in_nav.unwrap_or(0);
                let prev = if pos == 0 { total - 1 } else { pos - 1 };
                load_by_lib_index(state, nav_indices[prev]);
            }
            let pos_text = match current_idx_in_nav {
                Some(p) => format!("[{}/{}]", p + 1, total),
                None if total > 0 => format!("[-/{}]", total),
                None => "[0/0]".to_string(),
            };
            ui.label(
                egui::RichText::new(pos_text)
                    .color(core_gui::GREEN_DIM)
                    .monospace(),
            );
            if enabled
                && ui
                    .selectable_label(
                        false,
                        egui::RichText::new("[>]").color(core_gui::GREEN).monospace(),
                    )
                    .on_hover_text("next loadable model")
                    .clicked()
            {
                let pos = current_idx_in_nav.unwrap_or(usize::MAX);
                let next = if pos == usize::MAX || pos + 1 >= total {
                    0
                } else {
                    pos + 1
                };
                load_by_lib_index(state, nav_indices[next]);
            }
            ui.add_space(8.0);
            if ui
                .selectable_label(
                    false,
                    egui::RichText::new("[reload]").color(core_gui::GREEN).monospace(),
                )
                .clicked()
            {
                state.library = scan_library();
            }
            if ui
                .selectable_label(
                    false,
                    egui::RichText::new("[open folder]")
                        .color(core_gui::GREEN)
                        .monospace(),
                )
                .clicked()
            {
                open_library_in_file_manager();
            }
        });

        // ============= URL paste row ==============
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new("url:")
                    .color(core_gui::GREEN_DIM)
                    .monospace(),
            );
            let resp = ui.add(
                egui::TextEdit::singleline(&mut state.url_input)
                    .desired_width(330.0)
                    .hint_text("paste direct .nam URL"),
            );
            let submitted = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let clicked = ui
                .selectable_label(
                    false,
                    egui::RichText::new("[download]")
                        .color(core_gui::GREEN)
                        .monospace(),
                )
                .clicked();
            if (submitted || clicked)
                && !state.url_input.is_empty()
                && state.download_in_flight.is_none()
            {
                let url = state.url_input.trim().to_string();
                state.download_in_flight = Some(url.clone());
                download_nam_url(url, state.download_tx.clone());
                state.url_input.clear();
            }
            if let Some(ref url) = state.download_in_flight {
                ui.label(
                    egui::RichText::new(format!("downloading: {}", url))
                        .color(core_gui::GREEN_BRIGHT)
                        .monospace()
                        .small(),
                );
            }
        });

        // ============= Library list with filter + scroll + per-row delete
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new("library:")
                    .color(core_gui::GREEN_DIM)
                    .monospace(),
            );
            ui.add(
                egui::TextEdit::singleline(&mut state.filter)
                    .desired_width(180.0)
                    .hint_text("filter…"),
            );
            if !state.filter.is_empty()
                && ui
                    .selectable_label(
                        false,
                        egui::RichText::new("[x]").color(core_gui::GREEN_DIM).monospace(),
                    )
                    .on_hover_text("clear filter")
                    .clicked()
            {
                state.filter.clear();
            }
            ui.label(
                egui::RichText::new(format!("{} of {}", filtered_indices.len(), state.library.len()))
                    .color(core_gui::GREEN_DIM)
                    .monospace()
                    .small(),
            );
        });
        if state.library.is_empty() {
            ui.label(
                egui::RichText::new(
                    "(empty — drag .nam files here, or drop them in ~/.superduper-dsp/nam/)",
                )
                .color(core_gui::GREEN_DIM)
                .monospace()
                .small(),
            );
        } else if filtered_indices.is_empty() {
            ui.label(
                egui::RichText::new(format!("(no matches for `{}`)", state.filter))
                    .color(core_gui::GREEN_DIM)
                    .monospace()
                    .small(),
            );
        }
        // Scrollable area — grows to ~160 px tall, scrolls inside if more.
        egui::ScrollArea::vertical()
            .id_salt("nam_library_scroll")
            .max_height(160.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let entries: Vec<LibraryEntry> = filtered_indices
                    .iter()
                    .filter_map(|&i| state.library.get(i).cloned())
                    .collect();
                for entry in entries.iter() {
                    let label = entry
                        .path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("?")
                        .to_string();
                    let selected = current_name == label;
                    let is_supported = entry.unsupported_reason.is_none();
                    let name_colour = if is_supported {
                        core_gui::GREEN
                    } else {
                        core_gui::GREEN_DIM
                    };
                    ui.horizontal_wrapped(|ui| {
                        // Architecture badge — small dim tag in front of
                        // the name so the user knows what they're picking.
                        ui.label(
                            egui::RichText::new(format!("{:7}", entry.arch))
                                .color(core_gui::GREEN_DIM)
                                .monospace()
                                .small(),
                        );
                        let resp = ui.selectable_label(
                            selected,
                            egui::RichText::new(&label).color(name_colour).monospace(),
                        );
                        if let Some(reason) = entry.unsupported_reason.as_ref() {
                            // Hover tooltip explains why it's unsupported.
                            resp.clone().on_hover_text(format!(
                                "unsupported: {}\n(file kept on disk — won't load)",
                                reason
                            ));
                            ui.label(
                                egui::RichText::new("(unsupported)")
                                    .color(egui::Color32::from_rgb(230, 160, 90))
                                    .monospace()
                                    .small(),
                            );
                        } else if resp.clicked() {
                            state.choose(entry.path.clone());
                        }
                        if ui
                            .selectable_label(
                                false,
                                egui::RichText::new("[×]")
                                    .color(egui::Color32::from_rgb(230, 100, 90))
                                    .monospace(),
                            )
                            .on_hover_text("delete .nam from library")
                            .clicked()
                        {
                            state.pending_delete = Some(entry.path.clone());
                        }
                    });
                }
            });
        // ============= Delete confirm prompt ==============
        if let Some(ref del_path) = state.pending_delete.clone() {
            ui.horizontal_wrapped(|ui| {
                let label = del_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("?");
                ui.label(
                    egui::RichText::new(format!("delete {}?", label))
                        .color(egui::Color32::from_rgb(230, 100, 90))
                        .monospace(),
                );
                if ui
                    .selectable_label(
                        false,
                        egui::RichText::new("[yes]").color(core_gui::GREEN).monospace(),
                    )
                    .clicked()
                {
                    if let Err(e) = std::fs::remove_file(del_path) {
                        state.last_load_error = Some(format!("delete: {e}"));
                    } else {
                        state.library = scan_library();
                    }
                    state.pending_delete = None;
                }
                if ui
                    .selectable_label(
                        false,
                        egui::RichText::new("[no]").color(core_gui::GREEN_DIM).monospace(),
                    )
                    .clicked()
                {
                    state.pending_delete = None;
                }
            });
        }
        if let Some(ref err) = state.last_load_error {
            ui.label(
                egui::RichText::new(format!("error: {}", err))
                    .color(egui::Color32::from_rgb(230, 100, 90))
                    .monospace()
                    .small(),
            );
        }

        let (scope_rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 80.0),
            egui::Sense::hover(),
        );
        core_gui::draw_spectrum_strip(ui, &state.shared.scope, scope_rect, 48_000.0);

        ui.add_space(4.0);

        let sh = &state.shared;
        let ctl = Ctl::new(&sh.params, PARAMS, &sh.dirty_params, &sh.gesture_begin, &sh.gesture_end);
        card(ui, "Network · tone", |ui| ctl.knobs_lead(ui, 1, &[P_INPUT, P_DRIVE, P_TONE]));
        card(ui, "Output", |ui| ctl.knobs(ui, &[P_OUTPUT, P_MIX]));
        ui.add_space(8.0);
        core_gui::help_block_with_links(
            ui,
            "nam_help",
            &[
                (
                    "What is NAM?",
                    "Neural Amp Modeler — neural-network emulation of guitar amps, \
                     tube preamps, and stompboxes. A `.nam` file contains the \
                     trained weights of a small WaveNet or LSTM. Drop one on the \
                     window or paste its URL — the plugin loads it on the fly.",
                    &[],
                ),
                (
                    "Where to find models",
                    "ToneHunt is the biggest library (free account required to \
                     download; once logged in, drag the .nam file off the page). \
                     Tone3000 hosts NAM + AIDA-X models with direct links. NAM \
                     Hub aggregates curator picks. GitHub example_models has the \
                     reference models from sdatkinson.",
                    &[
                        ("ToneHunt", "https://tonehunt.org"),
                        ("Tone3000", "https://tone3000.com"),
                        ("NAM Hub", "https://nam.parametric.audio"),
                        (
                            "GitHub examples",
                            "https://github.com/sdatkinson/NeuralAmpModelerCore/tree/main/example_models",
                        ),
                    ],
                ),
                (
                    "How to load",
                    "1) Drag .nam from the browser/Finder onto this window. \
                     2) Paste a direct .nam URL into the [url] field. \
                     3) Drop files into ~/.superduper-dsp/nam/ and hit [reload]. \
                     All three update the library list below. Clicking a name \
                     switches the model — Input/Drive scale into the network, \
                     Output/Tone shape the result.",
                    &[],
                ),
                (
                    "Supported architectures",
                    "WaveNet: Standard, Lite, Nano, with optional gated/blended \
                     activation and head1x1. LSTM: any number of layers, any \
                     hidden size. FiLM modulation and grouped convolutions are \
                     not supported (no community models use them in practice).",
                    &[],
                ),
                (
                    "Tools",
                    "Run `cargo run --release -p nam-test` from the repo to \
                     smoke-test every file in your library — silence / DC / 1 kHz \
                     sine / 50 Hz→8 kHz sweep probes, with finite + RMS checks.",
                    &[],
                ),
            ],
        );
    });
    state.poll_picker();
    if state.picker.worker.is_some() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(30));
    }
}

#[cfg(test)]
#[test]
fn restore_beats_an_older_picker_job() {
    let p = std::env::temp_dir().join(format!("sdsp-pick-{}.nam", std::process::id()));
    std::fs::write(&p, r#"{"version":"0.5.0","architecture":"Linear","config":{"receptive_field":1,"bias":false},"weights":[0.5]}"#).unwrap();
    let shared = crate::PluginShared::new().shared_handle();
    let mut gui = Headless::new(shared.clone()).0;
    let saved = shared.save_state_json();
    gui.choose(p.clone());
    shared.load_state_json(&saved).unwrap();
    gui.poll_picker();
    gui.picker.worker.take().unwrap().join().unwrap().unwrap();
    assert!(shared.current_model_path.lock().is_none(), "stale load replaced restore");
    gui.choose(p.clone());
    gui.poll_picker();
    gui.picker.worker.take().unwrap().join().unwrap().unwrap();
    assert_eq!(shared.current_model_path.lock().as_ref(), Some(&p));
    let _ = std::fs::remove_file(p);
}
