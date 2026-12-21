//! The server state as the host the MCP tools run in.

use crate::state::AppState;
use psf_guard_core::catalog::Catalog;

impl psf_guard_mcp::McpHost for AppState {
    fn api_router(&self) -> Option<axum::Router> {
        AppState::api_router(self)
    }

    fn catalogs(&self) -> Vec<Catalog> {
        self.all_databases()
            .iter()
            .map(|database| Catalog::clone(database))
            .collect()
    }

    fn default_color_processing(&self) -> psf_guard_stack_preview::color::StackColorProcessing {
        psf_guard_stack_preview::host::StackHost::default_color_processing(self)
    }
}
