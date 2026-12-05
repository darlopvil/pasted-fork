//! Upstream providers. Each one lives in its own module, builds its own
//! router and HTTP client, and only depends on the shared core (`client`,
//! `state`, `web` and the shared templates), never on another provider, so a
//! broken provider can't take the others down.

use axum::Router;
use sled::Db;

pub mod keeplinks;
pub mod pastebin;
pub mod pastelink;

pub fn router(db: Db) -> Result<Router, Box<dyn std::error::Error>> {
    Ok(Router::new()
        .merge(keeplinks::router()?)
        .merge(pastelink::router(&db)?)
        .merge(pastebin::router(db)?))
}
