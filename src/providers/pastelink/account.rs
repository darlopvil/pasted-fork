//! The instance's own pastelink account, used for pastes that need a captcha
//! or a login, which pastelink skips for logged-in accounts.
//!
//! pastelink keeps accounts logged in with `pslkuid`, a token that is
//! replaced every time it is used: the old value stops working at once. So
//! `PASTELINK_LOGIN` only seeds the chain; from then on the current cookies
//! live in the cache database, updated after every request, and requests go
//! one at a time so a token is never used twice.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sled::{Db, Tree};
use tokio::sync::Mutex;

use crate::client::{Client, ClientError, Reply};

const STATE: &[u8] = b"state";

#[derive(Serialize, Deserialize)]
struct State {
    /// The `PASTELINK_LOGIN` value the chain started from. A different one
    /// starts it over.
    seed: String,
    cookies: Vec<(String, String)>,
}

pub struct Account {
    client: Client,
    tree: Tree,
    seed: String,
    lock: Mutex<()>,
}

impl Account {
    /// The account set up in `PASTELINK_LOGIN`, if any.
    pub fn from_env(client: Client, db: &Db) -> Result<Option<Self>, sled::Error> {
        let seed = std::env::var("PASTELINK_LOGIN")
            .map(|value| value.trim().to_string())
            .unwrap_or_default();
        Self::new(client, db, seed)
    }

    fn new(client: Client, db: &Db, seed: String) -> Result<Option<Self>, sled::Error> {
        if seed.is_empty() {
            println!("pastelink: no account set up (PASTELINK_LOGIN)");
            return Ok(None);
        }
        println!("pastelink: account set up");
        Ok(Some(Self {
            client,
            tree: db.open_tree("pastelink-account")?,
            seed,
            lock: Mutex::new(()),
        }))
    }

    fn state(&self) -> State {
        let stored: Option<State> = self
            .tree
            .get(STATE)
            .ok()
            .flatten()
            .and_then(|value| serde_json::from_slice(&value).ok());
        match stored {
            Some(state) if state.seed == self.seed => state,
            _ => State {
                seed: self.seed.clone(),
                cookies: vec![("pslkuid".to_string(), self.seed.clone())],
            },
        }
    }

    fn save(&self, state: &State) {
        let saved = serde_json::to_vec(state)
            .map_err(|e| e.to_string())
            .and_then(|value| {
                self.tree.insert(STATE, value).map_err(|e| e.to_string())?;
                self.tree.flush().map_err(|e| e.to_string())
            });
        if let Err(e) = saved {
            eprintln!("pastelink: couldn't save the account session: {e}");
        }
    }

    /// Fetches `url` logged in, keeping the session and login token current.
    ///
    /// It runs as a task of its own: a visitor who leaves cancels the request
    /// they made, and a token used up but not saved would log the account out.
    pub async fn get(self: &Arc<Self>, url: &str) -> Result<Reply, ClientError> {
        let account = Arc::clone(self);
        let url = url.to_owned();
        tokio::spawn(async move { account.fetch(&url).await })
            .await
            .map_err(|e| ClientError::IoError(std::io::Error::other(e)))?
    }

    async fn fetch(&self, url: &str) -> Result<Reply, ClientError> {
        let _one_at_a_time = self.lock.lock().await;
        let mut state = self.state();
        let session = self.client.session(state.cookies.clone());
        let reply = session.get(url).await;
        state.cookies = session.cookies();
        self.save(&state);
        reply
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Db {
        sled::Config::new().temporary(true).open().unwrap()
    }

    fn client() -> Client {
        Client::for_provider("pastelink").unwrap()
    }

    #[test]
    fn needs_a_seed() {
        assert!(
            Account::new(client(), &db(), String::new())
                .unwrap()
                .is_none()
        );
    }

    /// The visitor's request is dropped while pastelink answers with a new
    /// token: the token has to be kept all the same.
    #[tokio::test]
    async fn a_visitor_leaving_doesnt_lose_the_token() {
        use std::io::{Read, Write};
        use std::time::Duration;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0; 2048]);
            std::thread::sleep(Duration::from_millis(300));
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nSet-Cookie: pslkuid=next; path=/\r\n\
                  Content-Length: 0\r\nConnection: close\r\n\r\n",
            );
        });
        // Straight to the test server, whatever proxy the environment sets.
        let mut client = client();
        client.connect_directly();
        let account = Arc::new(Account::new(client, &db(), "seed".into()).unwrap().unwrap());

        let visit = tokio::time::timeout(Duration::from_millis(50), account.get(&url)).await;
        assert!(visit.is_err(), "the visitor left before the answer");
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(
            account.state().cookies,
            vec![("pslkuid".to_string(), "next".to_string())]
        );
    }

    #[test]
    fn starts_from_the_seed_and_keeps_later_cookies() {
        let db = db();
        let account = Account::new(client(), &db, "seed1".into())
            .unwrap()
            .unwrap();
        assert_eq!(
            account.state().cookies,
            vec![("pslkuid".to_string(), "seed1".to_string())]
        );

        let rotated = vec![
            ("pslkuid".to_string(), "next".to_string()),
            ("PHPSESSID".to_string(), "s".to_string()),
        ];
        account.save(&State {
            seed: "seed1".into(),
            cookies: rotated.clone(),
        });
        assert_eq!(account.state().cookies, rotated);

        // A fresh PASTELINK_LOGIN starts the chain over.
        let account = Account::new(client(), &db, "seed2".into())
            .unwrap()
            .unwrap();
        assert_eq!(
            account.state().cookies,
            vec![("pslkuid".to_string(), "seed2".to_string())]
        );
    }
}
