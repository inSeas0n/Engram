use engram_core::{
    Note, NoteSummary, Proposal, ProposalKind, ProposalStatus, UpdateNotePatch, VaultStore,
    STAMP_FILE_NAME,
};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

struct AppState {
    store: VaultStore,
    self_writes: Arc<Mutex<HashMap<String, Instant>>>,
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
    let live_count = all.iter().filter(|n| n.live).count();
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
    let note = state
        .store
        .create_note(body, workspace, live.unwrap_or(true))
        .map_err(|e| e.to_string())?;
    record_self_write(&state.self_writes, &note.id);
    Ok(note)
}

#[tauri::command]
fn update_note(
    state: State<'_, AppState>,
    id: String,
    patch: UpdateNotePatch,
) -> Result<Note, String> {
    record_self_write(&state.self_writes, &id);
    let note = state
        .store
        .update_note(&id, patch)
        .map_err(|e| e.to_string())?;
    record_self_write(&state.self_writes, &id);
    Ok(note)
}

#[tauri::command]
fn delete_note(state: State<'_, AppState>, id: String) -> Result<(), String> {
    record_self_write(&state.self_writes, &id);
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
    let note = state
        .store
        .accept_proposal(&proposal_id)
        .map_err(|e| e.to_string())?;
    record_self_write(&state.self_writes, &note.id);
    Ok(note)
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

fn record_self_write(map: &Arc<Mutex<HashMap<String, Instant>>>, id: &str) {
    if let Ok(mut guard) = map.lock() {
        guard.insert(id.to_string(), Instant::now());
    }
}

fn is_recent_self_write(map: &Arc<Mutex<HashMap<String, Instant>>>, id: &str) -> bool {
    if let Ok(mut guard) = map.lock() {
        let now = Instant::now();
        guard.retain(|_, ts| now.duration_since(*ts) < Duration::from_millis(1200));
        if let Some(ts) = guard.get(id) {
            return now.duration_since(*ts) < Duration::from_millis(950);
        }
    }
    false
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
    self_writes: Arc<Mutex<HashMap<String, Instant>>>,
) -> Option<RecommendedWatcher> {
    let watch_root = store.root().to_path_buf();
    let watcher_result = notify::recommended_watcher(move |res: notify::Result<Event>| {
        let Ok(event) = res else { return };
        let mut proposals_dirty = false;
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
                if !is_recent_self_write(&self_writes, stem) {
                    external_note_ids.push(stem.to_string());
                }
            }
        }

        if proposals_dirty {
            let _ = app.emit("vault://proposals-changed", ());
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let store = VaultStore::open_default().expect("failed to initialize Engram vault");
    let _ = store.ensure_welcome_seed();
    let self_writes = Arc::new(Mutex::new(HashMap::new()));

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

            let watcher = start_vault_watcher(app.handle().clone(), store.clone(), self_writes.clone());
            if let Some(state) = app.try_state::<AppState>() {
                if let Ok(mut guard) = state._watcher.lock() {
                    *guard = watcher;
                }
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
