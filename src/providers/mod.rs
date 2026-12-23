//! Upstream providers. Each one lives in its own module, builds its own
//! router and HTTP client, and only depends on the shared core (`client`,
//! `state`, `web` and the shared templates), never on another provider, so a
//! broken provider can't take the others down.

use axum::Router;
use sled::Db;

pub mod controlc;
pub mod justpaste;
pub mod keeplinks;
pub mod pastebin;
pub mod pastee;
pub mod pastelink;
pub mod pastesio;
pub mod rentry;
pub mod telegraph;

/// Where a link opens here, given its host and the parts of its path.
pub fn open(host: &str, path: &[&str]) -> Option<String> {
    [
        controlc::open,
        justpaste::open,
        keeplinks::open,
        pastebin::open,
        pastee::open,
        pastelink::open,
        pastesio::open,
        rentry::open,
        telegraph::open,
    ]
    .iter()
    .find_map(|open| open(host, path))
}

pub fn router(db: Db) -> Result<Router, Box<dyn std::error::Error>> {
    Ok(Router::new()
        .merge(controlc::router()?)
        .merge(justpaste::router()?)
        .merge(keeplinks::router()?)
        .merge(pastee::router()?)
        .merge(pastesio::router()?)
        .merge(pastelink::router(&db)?)
        .merge(rentry::router()?)
        .merge(telegraph::router()?)
        .merge(pastebin::router(db)?))
}
