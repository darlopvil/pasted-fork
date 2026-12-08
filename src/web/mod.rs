//! Pieces shared by every provider: error pages, rendering helpers, the
//! "can't be shown here" page, the media proxy, instance info and static
//! assets.

use axum::Router;
use sled::Db;

use crate::providers;

pub mod error;
pub mod gone;
pub mod info;
pub mod links;
pub mod media;
pub mod paste;
mod public;
pub mod render;
pub mod rich;
pub mod unsupported;
pub mod visitor;

pub fn router(db: Db) -> Result<Router, Box<dyn std::error::Error>> {
    Ok(providers::router(db.clone())?
        .nest("/info", info::get_router(db))
        .merge(media::router()?)
        .merge(public::get_router())
        .fallback(error::error_404))
}
