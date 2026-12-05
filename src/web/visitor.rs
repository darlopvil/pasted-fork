//! State a provider keeps for one visitor, such as their upstream cookies,
//! carried in an encrypted cookie of the visitor's own browser. The server
//! keeps nothing about visitors, and the visitor can neither read nor forge
//! what the cookie holds.
//!
//! Each provider brings its own [`Key`](axum_extra::extract::cookie::Key),
//! generated at start-up and only kept in memory: nothing to configure or
//! leak. A restart just makes visitors start over.

use axum_extra::extract::cookie::{Cookie, PrivateCookieJar, SameSite};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

#[derive(Serialize, Deserialize)]
struct Envelope<T> {
    scope: String,
    expires: i64,
    data: T,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Reads what [`store`] saved under `name` for `scope`, unless it expired.
pub fn load<T: DeserializeOwned>(jar: &PrivateCookieJar, name: &str, scope: &str) -> Option<T> {
    let envelope: Envelope<T> = serde_json::from_str(jar.get(name)?.value()).ok()?;
    (envelope.scope == scope && envelope.expires > now()).then_some(envelope.data)
}

/// Saves `data` for `scope`, a path on this site, for `ttl_secs` seconds.
/// The cookie is only sent back to that path and what lies below it.
pub fn store<T: Serialize>(
    jar: PrivateCookieJar,
    name: &str,
    scope: &str,
    data: T,
    ttl_secs: i64,
) -> PrivateCookieJar {
    let envelope = Envelope {
        scope: scope.to_string(),
        expires: now() + ttl_secs,
        data,
    };
    let Ok(value) = serde_json::to_string(&envelope) else {
        return jar;
    };
    // No Max-Age: the browser drops it when closed, and `expires` above ends
    // it sooner on our side.
    jar.add(
        Cookie::build((name.to_string(), value))
            .path(scope.to_string())
            .http_only(true)
            .secure(true)
            .same_site(SameSite::Lax),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum_extra::extract::cookie::Key;

    #[test]
    fn round_trip_only_for_the_same_scope() {
        let key = Key::generate();
        let jar = store(
            PrivateCookieJar::new(key.clone()),
            "x",
            "/a/1",
            vec![1, 2],
            60,
        );
        let cookie = jar.get("x").expect("stored");
        assert_eq!(cookie.path(), Some("/a/1"));
        assert_eq!(cookie.http_only(), Some(true));
        assert_eq!(load::<Vec<i32>>(&jar, "x", "/a/1"), Some(vec![1, 2]));
        assert_eq!(load::<Vec<i32>>(&jar, "x", "/a/2"), None);
    }

    #[test]
    fn expired_state_is_ignored() {
        let jar = store(PrivateCookieJar::new(Key::generate()), "x", "/a", 1, -1);
        assert_eq!(load::<i32>(&jar, "x", "/a"), None);
    }
}
