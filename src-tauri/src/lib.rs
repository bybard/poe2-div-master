mod capture;
mod hotkey;
mod parser;
mod rate_limit;
mod stats;
mod trade;

use parser::parse_item;
use serde::Serialize;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use trade::{ItemView, SearchRequest, SearchResult, TradeClient, TradeError, DEFAULT_LEAGUE, LEAGUES};

pub struct AppState {
    trade: Arc<TradeClient>,
}

#[derive(Serialize)]
struct InitPayload {
    leagues: Vec<String>,
    default_league: String,
    catalog_ready: bool,
    catalog_error: Option<String>,
}

#[derive(Clone, Serialize)]
struct CapturePayload {
    ok: bool,
    item: Option<ItemView>,
    error: Option<String>,
}

#[tauri::command]
async fn init_app(state: State<'_, AppState>) -> Result<InitPayload, String> {
    let catalog_error = match state.trade.load_catalogs().await {
        Ok(()) => None,
        Err(err) => Some(trade_error_text(err)),
    };
    Ok(InitPayload {
        leagues: LEAGUES.iter().map(|s| s.to_string()).collect(),
        default_league: DEFAULT_LEAGUE.to_string(),
        catalog_ready: catalog_error.is_none(),
        catalog_error,
    })
}

#[tauri::command]
fn parse_item_text(state: State<'_, AppState>, text: String) -> Result<ItemView, String> {
    parse_to_view(&state.trade, &text)
}

#[tauri::command]
fn read_clipboard_item(state: State<'_, AppState>) -> Result<ItemView, String> {
    let text = capture::read_clipboard_once()?;
    parse_to_view(&state.trade, &text)
}

#[tauri::command]
fn capture_item(state: State<'_, AppState>) -> Result<ItemView, String> {
    let text = capture::capture_hovered_item()?;
    parse_to_view(&state.trade, &text)
}

#[tauri::command]
async fn search_listings(
    state: State<'_, AppState>,
    request: SearchRequest,
) -> Result<SearchResult, TradeError> {
    state.trade.search(request).await
}

#[tauri::command]
async fn load_more_listings(state: State<'_, AppState>) -> Result<SearchResult, TradeError> {
    state.trade.load_more().await
}

#[tauri::command]
fn search_wait(state: State<'_, AppState>) -> Option<rate_limit::RateLimitWait> {
    state.trade.search_wait()
}

#[tauri::command]
fn search_budget(state: State<'_, AppState>) -> rate_limit::SearchBudget {
    state.trade.search_budget()
}

fn parse_to_view(trade: &TradeClient, text: &str) -> Result<ItemView, String> {
    let item = parse_item(text, &trade.bases()).map_err(|e| e.message)?;
    Ok(trade.item_view(&item))
}

fn trade_error_text(err: TradeError) -> String {
    match err {
        TradeError::RateLimited { message, .. } => message,
        TradeError::Http { message, .. } => message,
        TradeError::Message { message } => message,
    }
}

pub(crate) fn emit_capture(app: &AppHandle) {
    let state = app.state::<AppState>();
    let payload = match capture::capture_hovered_item() {
        Ok(text) => match parse_to_view(&state.trade, &text) {
            Ok(item) => CapturePayload {
                ok: true,
                item: Some(item),
                error: None,
            },
            Err(error) => CapturePayload {
                ok: false,
                item: None,
                error: Some(error),
            },
        },
        Err(error) => CapturePayload {
            ok: false,
            item: None,
            error: Some(error),
        },
    };
    let _ = app.emit("item-captured", payload);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let trade = TradeClient::new().expect("trade client");
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() != ShortcutState::Pressed {
                        return;
                    }
                    let expected = Shortcut::new(Some(Modifiers::ALT), Code::KeyE);
                    if shortcut == &expected {
                        let handle = app.clone();
                        std::thread::spawn(move || emit_capture(&handle));
                    }
                })
                .build(),
        )
        .manage(AppState {
            trade: Arc::new(trade),
        })
        .setup(|app| {
            #[cfg(windows)]
            {
                // Games often block RegisterHotKey, so watch Alt+E with a low-level hook.
                if let Err(error) = hotkey::install(app.handle().clone()) {
                    eprintln!("{error}");
                    let shortcut = Shortcut::new(Some(Modifiers::ALT), Code::KeyE);
                    app.global_shortcut().register(shortcut)?;
                }
            }
            #[cfg(all(desktop, not(windows)))]
            {
                hotkey::install(app.handle().clone())?;
                let shortcut = Shortcut::new(Some(Modifiers::ALT), Code::KeyE);
                app.global_shortcut().register(shortcut)?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            init_app,
            parse_item_text,
            read_clipboard_item,
            capture_item,
            search_listings,
            load_more_listings,
            search_wait,
            search_budget
        ])
        .run(tauri::generate_context!())
        .expect("error while running Bards Div Master");
}
