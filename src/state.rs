use sled::{Config, Db, Mode};

use crate::client::Client;

/// State of one provider's routes: its own HTTP client plus the shared cache.
#[derive(Clone)]
pub struct AppState {
    pub client: Client,
    pub db: Db,
}

impl AppState {
    pub fn new(client: Client, db: Db) -> Self {
        Self { client, db }
    }
}

pub fn open_db() -> Result<Db, sled::Error> {
    Config::default()
        .path("cache")
        .flush_every_ms(Some(1000))
        .mode(Mode::HighThroughput)
        .open()
}
