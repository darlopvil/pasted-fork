//! Pieces shared by every provider: error pages, rendering helpers, the
//! "can't be shown here" page, instance info and static assets.

use axum::Router;
use sled::Db;

use crate::providers;

pub mod error;
pub mod gone;
pub mod info;
mod public;
pub mod render;
// Not used by Pastebin; the providers that follow rely on it.
#[allow(dead_code)]
pub mod unsupported;

pub fn router(db: Db) -> Result<Router, Box<dyn std::error::Error>> {
    Ok(providers::router(db.clone())?
        .nest("/info", info::get_router(db))
        .merge(public::get_router())
        .fallback(error::error_404))
}
