use engram_core::{
    compute_live_until_rfc3339, sha256_hex, Note, NoteSummary, Proposal, ProposalKind,
    ProposalStatus, UpdateNotePatch, VaultStore, STAMP_FILE_NAME,
};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::ErrorKind;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

const MAX_HASHES_PER_NOTE: usize = 8;
const SELF_WRITE_TTL: Duration = Duration::from_secs(60);
const PROPOSALS_DEBOUNCE: Duration = Duration::from_millis(150);

/// Deterministic compile-time SHA-256 of the Engram desktop app (`engram-core`, `src-tauri`,
/// and desktop frontend `src/` excluding `src/mcp-app/`) matching Go `internal/buildinfo`.
pub const DESKTOP_SOURCE_HASH: &str = env!("ENGRAM_DESKTOP_SOURCE_HASH");
pub const DESKTOP_SOURCE_HASH_MARKER_PREFIX: &str = "CONNECTOME_SOURCE_HASH=engram-desktop:";
pub const DESKTOP_SOURCE_HASH_MARKER: &str = concat!(
    "CONNECTOME_SOURCE_HASH=engram-desktop:",
    env!("ENGRAM_DESKTOP_SOURCE_HASH"),
    "\0"
);

/// Returns `DESKTOP_SOURCE_HASH` while black-boxing `DESKTOP_SOURCE_HASH_MARKER` so release
/// linkers keep the verbatim PE marker for zero-spawn O(1) freshness checks by `agy-verify`.
pub fn embedded_desktop_source_hash() -> &'static str {
    let marker = std::hint::black_box(DESKTOP_SOURCE_HASH_MARKER);
    marker
        .strip_prefix(DESKTOP_SOURCE_HASH_MARKER_PREFIX)
        .and_then(|s| s.strip_suffix('\0'))
        .unwrap_or(DESKTOP_SOURCE_HASH)
}

#[derive(Default)]
struct SelfWriteTracker {
    hashes: HashMap<String, VecDeque<(String, Instant)>>,
    deletes: HashMap<String, Instant>,
}

impl SelfWriteTracker {
    fn record_hash(&mut self, id: &str, sha256: &str) {
        let now = Instant::now();
        self.prune(now);
        let queue = self.hashes.entry(id.to_string()).or_default();
        if let Some(pos) = queue.iter().position(|(h, _)| h == sha256) {
            queue.remove(pos);
        }
        queue.push_back((sha256.to_string(), now));
        while queue.len() > MAX_HASHES_PER_NOTE {
            queue.pop_front();
        }
        self.deletes.remove(id);
    }

    fn record_delete(&mut self, id: &str) {
        let now = Instant::now();
        self.prune(now);
        self.deletes.insert(id.to_string(), now);
    }

    fn matches_hash(&mut self, id: &str, disk_sha256: &str) -> bool {
        let now = Instant::now();
        self.prune(now);
        self.hashes
            .get(id)
            .map(|queue| queue.iter().any(|(h, _)| h == disk_sha256))
            .unwrap_or(false)
    }

    fn matches_delete(&mut self, id: &str) -> bool {
        let now = Instant::now();
        self.prune(now);
        self.deletes.contains_key(id)
    }

    fn prune(&mut self, now: Instant) {
        self.hashes.retain(|_, queue| {
            while let Some((_, ts)) = queue.front() {
                if now.duration_since(*ts) > SELF_WRITE_TTL {
                    queue.pop_front();
                } else {
                    break;
                }
            }
            !queue.is_empty()
        });
        self.deletes
            .retain(|_, ts| now.duration_since(*ts) <= SELF_WRITE_TTL);
    }
}

struct AppState {
    store: VaultStore,
    self_writes: Arc<Mutex<SelfWriteTracker>>,
    _watcher: Mutex<Option<RecommendedWatcher>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct VaultInfo {
    vault_dir: String,
    total_count: usize,
    live_count: usize,
    hotkey: String,
}

#[tauri::command]
fn get_vault_info(state: State<'_, AppState>) -> Result<VaultInfo, String> {
    let all = state
        .store
        .list_notes(None, false)
        .map_err(|e| e.to_string())?;
    let live_count = all.iter().filter(|n| n.is_live_now()).count();
    Ok(VaultInfo {
        vault_dir: state.store.root().to_string_lossy().to_string(),
        total_count: all.len(),
        live_count,
        hotkey: "Alt+Shift+N".to_string(),
    })
}

#[tauri::command]
fn list_notes(
    state: State<'_, AppState>,
    workspace: Option<String>,
    live_only: Option<bool>,
) -> Result<Vec<NoteSummary>, String> {
    state
        .store
        .list_notes(workspace.as_deref(), live_only.unwrap_or(false))
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn search_notes(
    state: State<'_, AppState>,
    query: String,
    workspace: Option<String>,
    live_only: Option<bool>,
) -> Result<Vec<NoteSummary>, String> {
    state
        .store
        .search_notes(&query, workspace.as_deref(), live_only.unwrap_or(false), 40)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_note(state: State<'_, AppState>, id: String) -> Result<Note, String> {
    state.store.get_note(&id).map_err(|e| e.to_string())
}

#[tauri::command]
fn create_note(
    state: State<'_, AppState>,
    body: Option<String>,
    workspace: Option<String>,
    live: Option<bool>,
) -> Result<Note, String> {
    let tracker = Arc::clone(&state.self_writes);
    state
        .store
        .create_note_with_hook(body, workspace, live.unwrap_or(true), |id, sha| {
            record_self_write_hash(&tracker, id, sha);
        })
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn update_note(
    state: State<'_, AppState>,
    id: String,
    patch: UpdateNotePatch,
) -> Result<Note, String> {
    let tracker = Arc::clone(&state.self_writes);
    state
        .store
        .update_note_with_hook(&id, patch, |note_id, sha| {
            record_self_write_hash(&tracker, note_id, sha);
        })
        .map_err(|e| e.to_string())
}

/// UI-only ephemeral Live toggle: sets `live = false` and `live_until = now + minutes` (default 15m).
#[tauri::command]
fn set_ephemeral_live(
    state: State<'_, AppState>,
    id: String,
    minutes: Option<i64>,
) -> Result<Note, String> {
    let until = compute_live_until_rfc3339(minutes.unwrap_or(15));
    let tracker = Arc::clone(&state.self_writes);
    state
        .store
        .update_note_with_hook(
            &id,
            UpdateNotePatch {
                live: Some(false),
                live_until: Some(Some(until)),
                ..Default::default()
            },
            |note_id, sha| {
                record_self_write_hash(&tracker, note_id, sha);
            },
        )
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn delete_note(state: State<'_, AppState>, id: String) -> Result<(), String> {
    record_self_delete(&state.self_writes, &id);
    state.store.delete_note(&id).map_err(|e| e.to_string())
}

#[tauri::command]
fn list_proposals(state: State<'_, AppState>, note_id: String) -> Result<Vec<Proposal>, String> {
    state
        .store
        .list_proposals(&note_id, Some(ProposalStatus::Pending))
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn accept_proposal(state: State<'_, AppState>, proposal_id: String) -> Result<Note, String> {
    let tracker = Arc::clone(&state.self_writes);
    state
        .store
        .accept_proposal_with_hook(&proposal_id, |note_id, sha| {
            record_self_write_hash(&tracker, note_id, sha);
        })
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn dismiss_proposal(state: State<'_, AppState>, proposal_id: String) -> Result<(), String> {
    state
        .store
        .dismiss_proposal(&proposal_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn add_local_proposal(
    state: State<'_, AppState>,
    note_id: String,
    source: String,
    kind: Option<String>,
    content: String,
) -> Result<Proposal, String> {
    let parsed_kind = kind
        .as_deref()
        .map(ProposalKind::parse)
        .unwrap_or(ProposalKind::Insight);
    state
        .store
        .add_proposal(&note_id, &source, parsed_kind, &content)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn set_always_on_top(app: AppHandle, pinned: bool) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("main") {
        window.set_always_on_top(pinned).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn hide_to_tray(app: AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("main") {
        window.hide().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn start_window_drag(app: AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("main") {
        window.start_dragging().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

fn record_self_write_hash(tracker: &Arc<Mutex<SelfWriteTracker>>, id: &str, sha256: &str) {
    if let Ok(mut guard) = tracker.lock() {
        guard.record_hash(id, sha256);
    }
}

fn record_self_delete(tracker: &Arc<Mutex<SelfWriteTracker>>, id: &str) {
    if let Ok(mut guard) = tracker.lock() {
        guard.record_delete(id);
    }
}

fn is_self_write_echo(
    tracker: &Arc<Mutex<SelfWriteTracker>>,
    stem: &str,
    path: &std::path::Path,
) -> Option<bool> {
    match fs::read(path) {
        Ok(bytes) => {
            let disk_sha = sha256_hex(&bytes);
            if let Ok(mut guard) = tracker.lock() {
                return Some(guard.matches_hash(stem, &disk_sha));
            }
            Some(false)
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {
            if let Ok(mut guard) = tracker.lock() {
                return Some(guard.matches_delete(stem));
            }
            Some(false)
        }
        Err(_) => None,
    }
}

fn spawn_proposals_debouncer(app: AppHandle) -> Arc<(Mutex<Option<Instant>>, Condvar)> {
    let signal = Arc::new((Mutex::new(None::<Instant>), Condvar::new()));
    let worker_signal = Arc::clone(&signal);
    std::thread::spawn(move || {
        let (lock, cvar) = &*worker_signal;
        loop {
            let mut guard = match lock.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            while guard.is_none() {
                guard = match cvar.wait(guard) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
            while let Some(deadline) = *guard {
                let now = Instant::now();
                if now >= deadline {
                    *guard = None;
                    drop(guard);
                    let _ = app.emit("vault://proposals-changed", ());
                    break;
                }
                let remaining = deadline.saturating_duration_since(now);
                let (next_guard, _) = match cvar.wait_timeout(guard, remaining) {
                    Ok(pair) => pair,
                    Err(_) => return,
                };
                guard = next_guard;
            }
        }
    });
    signal
}

fn trigger_proposals_debounce(signal: &Arc<(Mutex<Option<Instant>>, Condvar)>) {
    let (lock, cvar) = &**signal;
    if let Ok(mut guard) = lock.lock() {
        *guard = Some(Instant::now() + PROPOSALS_DEBOUNCE);
        cvar.notify_one();
    }
}

fn toggle_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let visible = window.is_visible().unwrap_or(false);
        let focused = window.is_focused().unwrap_or(false);
        if visible && focused {
            let _ = window.hide();
        } else {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
            let _ = app.emit("app://focused", ());
        }
    }
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        let _ = app.emit("app://focused", ());
    }
}

fn start_vault_watcher(
    app: AppHandle,
    store: VaultStore,
    self_writes: Arc<Mutex<SelfWriteTracker>>,
) -> Option<RecommendedWatcher> {
    let watch_root = store.root().to_path_buf();
    let proposals_signal = spawn_proposals_debouncer(app.clone());

    let watcher_result = notify::recommended_watcher(move |res: notify::Result<Event>| {
        let Ok(event) = res else { return };
        let mut proposals_dirty = false;
        let mut seen_ids: HashSet<String> = HashSet::new();
        let mut external_note_ids: Vec<String> = Vec::new();

        for path in &event.paths {
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if name == STAMP_FILE_NAME {
                proposals_dirty = true;
                continue;
            }
            if name.starts_with('.') {
                continue;
            }
            if let Some(stem) = path
                .extension()
                .and_then(|e| e.to_str())
                .filter(|e| e.eq_ignore_ascii_case("md"))
                .and_then(|_| path.file_stem())
                .and_then(|s| s.to_str())
            {
                if matches!(is_self_write_echo(&self_writes, stem, path), Some(false))
                    && seen_ids.insert(stem.to_string())
                {
                    external_note_ids.push(stem.to_string());
                }
            }
        }

        if proposals_dirty {
            trigger_proposals_debounce(&proposals_signal);
        }
        if !external_note_ids.is_empty() {
            let _ = store.sync_from_disk();
            let _ = app.emit("vault://changed", external_note_ids);
        }
    });

    match watcher_result {
        Ok(mut watcher) => {
            if let Err(err) = watcher.watch(&watch_root, RecursiveMode::NonRecursive) {
                eprintln!("[engram] watcher failed: {err}");
                None
            } else {
                Some(watcher)
            }
        }
        Err(err) => {
            eprintln!("[engram] watcher init error: {err}");
            None
        }
    }
}

fn should_start_hidden<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter().any(|arg| {
        let a = arg.as_ref();
        a.eq_ignore_ascii_case("--hidden")
            || a.eq_ignore_ascii_case("--minimized")
            || a.eq_ignore_ascii_case("--start-hidden")
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = std::hint::black_box(embedded_desktop_source_hash());
    let _ = std::hint::black_box(engram_core::CORE_SOURCE_HASH);
    let start_hidden = should_start_hidden(std::env::args().skip(1));
    let store = VaultStore::open_default().expect("failed to initialize Engram vault");
    let _ = store.ensure_welcome_seed();
    let self_writes = Arc::new(Mutex::new(SelfWriteTracker::default()));

    tauri::Builder::default()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        let target =
                            Shortcut::new(Some(Modifiers::ALT | Modifiers::SHIFT), Code::KeyN);
                        if shortcut == &target {
                            toggle_main_window(app);
                        }
                    }
                })
                .build(),
        )
        .manage(AppState {
            store: store.clone(),
            self_writes: self_writes.clone(),
            _watcher: Mutex::new(None),
        })
        .setup(move |app| {
            let hotkey = Shortcut::new(Some(Modifiers::ALT | Modifiers::SHIFT), Code::KeyN);
            if let Err(err) = app.global_shortcut().register(hotkey) {
                eprintln!("[engram] global shortcut Alt+Shift+N unavailable: {err}");
            }

            let toggle_i = MenuItem::with_id(
                app,
                "toggle",
                "Show / Hide  (Alt+Shift+N)",
                true,
                None::<&str>,
            )?;
            let new_i = MenuItem::with_id(app, "new", "New Scratch Note", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "Quit Engram", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&toggle_i, &new_i, &quit_i])?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("Engram (Alt+Shift+N)")
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "toggle" => toggle_main_window(app),
                    "new" => {
                        show_main_window(app);
                        let _ = app.emit("app://new-note", ());
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        toggle_main_window(tray.app_handle());
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _tray = tray_builder.build(app)?;

            let watcher =
                start_vault_watcher(app.handle().clone(), store.clone(), self_writes.clone());
            if let Some(state) = app.try_state::<AppState>() {
                if let Ok(mut guard) = state._watcher.lock() {
                    *guard = watcher;
                }
            }

            if !start_hidden {
                show_main_window(app.handle());
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_vault_info,
            list_notes,
            search_notes,
            get_note,
            create_note,
            update_note,
            set_ephemeral_live,
            delete_note,
            list_proposals,
            accept_proposal,
            dismiss_proposal,
            add_local_proposal,
            set_always_on_top,
            hide_to_tray,
            start_window_drag,
            quit_app,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Engram");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_write_hash_suppresses_echo_but_not_external_edits() {
        let tracker = Arc::new(Mutex::new(SelfWriteTracker::default()));
        let dir = std::env::temp_dir().join(format!("engram_tauri_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let note_path = dir.join("note1.md");

        let our_bytes = b"---\nid: note1\nlive: true\n---\n\n# Our Write\n";
        let our_sha = sha256_hex(our_bytes);
        record_self_write_hash(&tracker, "note1", &our_sha);
        fs::write(&note_path, our_bytes).unwrap();

        // Repeated watcher notifications for our exact content are suppressed
        assert_eq!(is_self_write_echo(&tracker, "note1", &note_path), Some(true));
        assert_eq!(is_self_write_echo(&tracker, "note1", &note_path), Some(true));

        // Immediate external edit with different content is NOT suppressed!
        let ext_bytes = b"---\nid: note1\nlive: true\n---\n\n# External Edit\n";
        fs::write(&note_path, ext_bytes).unwrap();
        assert_eq!(
            is_self_write_echo(&tracker, "note1", &note_path),
            Some(false)
        );

        // Self-delete suppression
        record_self_delete(&tracker, "note1");
        fs::remove_file(&note_path).unwrap();
        assert_eq!(is_self_write_echo(&tracker, "note1", &note_path), Some(true));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn start_hidden_parses_supported_startup_flags() {
        assert!(!should_start_hidden::<[&str; 0], _>([]));
        assert!(!should_start_hidden(["--other", "hidden"]));
        assert!(should_start_hidden(["--hidden"]));
        assert!(should_start_hidden(["--minimized"]));
        assert!(should_start_hidden(["--start-hidden"]));
        assert!(should_start_hidden(["--foo", "--HIDDEN", "--bar"]));
    }

    #[test]
    fn desktop_source_hash_and_pe_marker_are_valid_sha256_hex() {
        assert_eq!(DESKTOP_SOURCE_HASH.len(), 64);
        assert!(DESKTOP_SOURCE_HASH
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        assert_eq!(embedded_desktop_source_hash(), DESKTOP_SOURCE_HASH);
        assert!(DESKTOP_SOURCE_HASH_MARKER.starts_with(DESKTOP_SOURCE_HASH_MARKER_PREFIX));
        assert!(DESKTOP_SOURCE_HASH_MARKER.ends_with('\0'));
        assert_eq!(engram_core::CORE_SOURCE_HASH.len(), 64);
    }
}
