use std::sync::Arc;

use serde::Serialize;
use tauri::State;

use crate::error::AppResult;
use crate::network::{sample_default_route, RouteSample};
use crate::state::AppState;
use crate::storage::history::HistoryRepo;

#[derive(Debug, Serialize, specta::Type)]
pub struct DiagnosticsBundle {
    pub default_route: Option<RouteSample>,
    pub recent_history_count: usize,
}

#[tauri::command]
#[specta::specta]
pub fn run_diagnostics(state: State<'_, Arc<AppState>>) -> AppResult<DiagnosticsBundle> {
    let default_route = sample_default_route().ok();
    let recent_history_count = HistoryRepo::new(&state.db)
        .list(50)
        .map(|v| v.len())
        .unwrap_or(0);

    Ok(DiagnosticsBundle {
        default_route,
        recent_history_count,
    })
}
