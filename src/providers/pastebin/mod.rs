//! Pastebin (pastebin.com). Its routes stay at the root of the site (`/{id}`,
//! `/archive`, `/u/{user}`, ...) so existing links and redirects keep working.

use axum::Router;
use sled::Db;

use crate::{client::Client, state::AppState};

pub mod constants;
pub mod parsers;
mod routes;

pub fn router(db: Db) -> Result<Router, Box<dyn std::error::Error>> {
    let state = AppState::new(Client::for_provider("pastebin")?, db);

    Ok(Router::new()
        .nest("/archive", routes::archive::get_router(state.clone()))
        .nest("/u", routes::users::get_router(state.clone()))
        .nest("/imgs", routes::imgs::get_router(state.clone()))
        .merge(routes::post::get_router(state.clone()))
        .merge(routes::view::get_router(state)))
}
