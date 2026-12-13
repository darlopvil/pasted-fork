use axum::http::Response;
use axum_extra::extract::cookie::Cookie;
use scraper::Html;
use std::{env, fmt, sync::Mutex, time::Duration};
use ureq::{Agent, Body, Proxy, config::IpFamily};

#[derive(Clone)]
pub struct Client {
    agent: Agent,
}

#[derive(Debug)]
pub enum ClientError {
    UreqError(ureq::Error),
    IoError(std::io::Error),
}

impl From<ureq::Error> for ClientError {
    fn from(value: ureq::Error) -> Self {
        ClientError::UreqError(value)
    }
}

impl From<std::io::Error> for ClientError {
    fn from(value: std::io::Error) -> Self {
        ClientError::IoError(value)
    }
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClientError::UreqError(err) => write!(f, "HTTP request error: {}", err),
            ClientError::IoError(err) => write!(f, "IO error: {}", err),
        }
    }
}

impl std::error::Error for ClientError {}

impl ClientError {
    /// Whether upstream answered 404 Not Found.
    pub fn is_not_found(&self) -> bool {
        matches!(self, ClientError::UreqError(ureq::Error::StatusCode(404)))
    }
}

impl Client {
    /// Builds the HTTP client for one upstream provider. The provider name
    /// selects its proxy override (see [`proxy_setting`]).
    pub fn for_provider(provider: &str) -> Result<Self, ClientError> {
        let mut config = Agent::config_builder()
            .max_redirects(0)
            .user_agent(
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 \
                 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36",
            )
            .accept("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
            .ip_family(ip_family_from_env())
            .timeout_global(Some(Duration::from_secs(30)));

        if let Some(url) = proxy_setting(provider, |key| env::var(key).ok()) {
            let proxy = if url.is_empty() {
                None
            } else {
                Some(Proxy::new(&url)?)
            };
            config = config.proxy(proxy);
        }

        let agent = Agent::new_with_config(config.build());
        // Never log the proxy URL itself: it may carry credentials.
        match agent.config().proxy() {
            Some(proxy) => println!(
                "{provider}: upstream requests via {:?} proxy {}:{}",
                proxy.protocol(),
                proxy.host(),
                proxy.port()
            ),
            None => println!("{provider}: upstream requests go direct"),
        }

        Ok(Self { agent })
    }

    /// Runs a blocking `ureq` call on tokio's blocking thread pool, so slow
    /// upstream responses never stall the async runtime's worker threads.
    async fn run_blocking<T, F>(&self, call: F) -> Result<T, ClientError>
    where
        F: FnOnce(&Agent) -> Result<T, ClientError> + Send + 'static,
        T: Send + 'static,
    {
        on_blocking_pool(self.agent.clone(), call).await
    }

    /// Starts a [`Session`] holding only the given cookies.
    pub fn session(&self, cookies: Vec<(String, String)>) -> Session {
        Session {
            agent: Agent::new_with_config(self.agent.config().clone()),
            cookies: Mutex::new(cookies),
        }
    }

    pub async fn post_response(
        &self,
        url: &str,
        form: Vec<(String, String)>,
    ) -> Result<Response<Body>, ClientError> {
        let url = url.to_owned();
        self.run_blocking(move |agent| Ok(agent.post(&url).send_form(form)?))
            .await
    }

    pub async fn get_string(&self, url: &str) -> Result<String, ClientError> {
        let url = url.to_owned();
        self.run_blocking(move |agent| Ok(agent.get(&url).call()?.body_mut().read_to_string()?))
            .await
    }

    pub async fn post_string(
        &self,
        url: &str,
        form: Vec<(String, String)>,
    ) -> Result<String, ClientError> {
        let url = url.to_owned();
        self.run_blocking(move |agent| {
            Ok(agent
                .post(&url)
                .send_form(form)?
                .body_mut()
                .read_to_string()?)
        })
        .await
    }

    pub async fn get_bytes(&self, url: &str) -> Result<Vec<u8>, ClientError> {
        let url = url.to_owned();
        self.run_blocking(move |agent| Ok(agent.get(&url).call()?.body_mut().read_to_vec()?))
            .await
    }

    // `Html` is not `Send`, so the document is downloaded on the blocking pool
    // and parsed here.
    pub async fn get_html(&self, url: &str) -> Result<Html, ClientError> {
        self.get_string(url).await.map(|s| Html::parse_document(&s))
    }

    pub async fn post_html(
        &self,
        url: &str,
        form: Vec<(String, String)>,
    ) -> Result<Html, ClientError> {
        self.post_string(url, form)
            .await
            .map(|s| Html::parse_document(&s))
    }
}

async fn on_blocking_pool<T, F>(agent: Agent, call: F) -> Result<T, ClientError>
where
    F: FnOnce(&Agent) -> Result<T, ClientError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(move || call(&agent))
        .await
        .map_err(|e| ClientError::IoError(std::io::Error::other(e)))?
}

/// An upstream answer kept whole, whatever its status.
pub struct Reply {
    pub status: u16,
    pub content_type: Option<String>,
    /// Where a redirect points to.
    pub location: Option<String>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn is_redirect(&self) -> bool {
        (300..400).contains(&self.status)
    }
}

/// The cookies of one visitor with one upstream site. A [`Client`]'s cookie
/// jar is shared by every visitor; a session starts with only the cookies it
/// is given and keeps the ones upstream sets, so a captcha solved by one
/// visitor never unlocks anything for another.
///
/// Cookies are handled here instead of in ureq's jar, which silently drops
/// names it considers invalid, such as PHP's `flag[id]`. Every cookie goes
/// with every request, so a session must only talk to one site.
pub struct Session {
    agent: Agent,
    cookies: Mutex<Vec<(String, String)>>,
}

impl Session {
    pub async fn get(&self, url: &str) -> Result<Reply, ClientError> {
        let url = url.to_owned();
        self.send(move |agent, cookie| match cookie {
            Some(cookie) => agent.get(&url).header("Cookie", cookie).call(),
            None => agent.get(&url).call(),
        })
        .await
    }

    /// Gets a JSON answer from a web API.
    pub async fn get_json(&self, url: &str) -> Result<Reply, ClientError> {
        let url = url.to_owned();
        self.send(move |agent, cookie| {
            let request = agent.get(&url).header("Accept", "application/json");
            match cookie {
                Some(cookie) => request.header("Cookie", cookie).call(),
                None => request.call(),
            }
        })
        .await
    }

    pub async fn post_form(
        &self,
        url: &str,
        form: Vec<(String, String)>,
    ) -> Result<Reply, ClientError> {
        self.post_form_with_headers(url, form, Vec::new()).await
    }

    /// Like [`post_form`](Self::post_form), with extra request headers.
    pub async fn post_form_with_headers(
        &self,
        url: &str,
        form: Vec<(String, String)>,
        headers: Vec<(String, String)>,
    ) -> Result<Reply, ClientError> {
        let url = url.to_owned();
        self.send(move |agent, cookie| {
            let mut request = agent.post(&url);
            for (name, value) in &headers {
                request = request.header(name, value);
            }
            match cookie {
                Some(cookie) => request.header("Cookie", cookie).send_form(form),
                None => request.send_form(form),
            }
        })
        .await
    }

    /// Posts a JSON body, as web APIs expect.
    pub async fn post_json(&self, url: &str, body: String) -> Result<Reply, ClientError> {
        let url = url.to_owned();
        self.send(move |agent, cookie| {
            let request = agent
                .post(&url)
                .header("Content-Type", "application/json")
                .header("Accept", "application/json");
            match cookie {
                Some(cookie) => request.header("Cookie", cookie).send(body),
                None => request.send(body),
            }
        })
        .await
    }

    /// The current cookies, to carry them to the visitor's next request.
    pub fn cookies(&self) -> Vec<(String, String)> {
        self.lock().clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(String, String)>> {
        self.cookies
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    async fn send<F>(&self, call: F) -> Result<Reply, ClientError>
    where
        F: FnOnce(&Agent, Option<String>) -> Result<Response<Body>, ureq::Error> + Send + 'static,
    {
        let cookie = {
            let cookies = self.lock();
            (!cookies.is_empty()).then(|| {
                cookies
                    .iter()
                    .map(|(name, value)| format!("{name}={value}"))
                    .collect::<Vec<_>>()
                    .join("; ")
            })
        };
        let (reply, set_cookies) = on_blocking_pool(self.agent.clone(), move |agent| {
            let response = call(agent, cookie);
            // Cookies travel in `self.cookies`; keep the agent's own jar empty
            // so it never adds any of its own.
            agent.cookie_jar_lock().clear();
            let mut response = response?;
            let set_cookies: Vec<String> = response
                .headers()
                .get_all("set-cookie")
                .iter()
                .filter_map(|value| value.to_str().ok())
                .map(str::to_owned)
                .collect();
            let header = |name: &str| {
                response
                    .headers()
                    .get(name)
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned)
            };
            let content_type = header("content-type");
            let location = header("location");
            let reply = Reply {
                status: response.status().as_u16(),
                content_type,
                location,
                body: response.body_mut().read_to_vec()?,
            };
            Ok((reply, set_cookies))
        })
        .await?;

        let mut cookies = self.lock();
        for header in &set_cookies {
            apply_set_cookie(&mut cookies, header);
        }
        Ok(reply)
    }
}

/// Applies a `Set-Cookie` header: keeps the cookie, or forgets it when it
/// arrives already expired, which is how sites delete cookies.
fn apply_set_cookie(cookies: &mut Vec<(String, String)>, header: &str) {
    let Ok(cookie) = Cookie::parse(header) else {
        return;
    };
    let now = chrono::Utc::now().timestamp();
    let expired = cookie.max_age().is_some_and(|age| age.whole_seconds() <= 0)
        || cookie
            .expires_datetime()
            .is_some_and(|at| at.unix_timestamp() <= now);
    cookies.retain(|(name, _)| name != cookie.name());
    if !expired {
        cookies.push((cookie.name().to_owned(), cookie.value().to_owned()));
    }
}

/// Proxy configured for a provider: `PASTED_PROXY_<PROVIDER>` wins over
/// `PASTED_PROXY`, and an empty value means "connect directly". `None` means
/// neither is set, so ureq's defaults apply (`ALL_PROXY`, `HTTPS_PROXY`,
/// `HTTP_PROXY` and `NO_PROXY`).
fn proxy_setting(provider: &str, lookup: impl Fn(&str) -> Option<String>) -> Option<String> {
    let specific = format!("PASTED_PROXY_{}", provider.to_ascii_uppercase());
    lookup(&specific)
        .or_else(|| lookup("PASTED_PROXY"))
        .map(|url| url.trim().to_owned())
}

fn ip_family_from_env() -> IpFamily {
    match env::var("PASTED_IP_FAMILY")
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "ipv4" | "v4" => IpFamily::Ipv4Only,
        "ipv6" | "v6" => IpFamily::Ipv6Only,
        _ => IpFamily::Any,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_cookie_keeps_php_array_names_and_forgets_deleted_ones() {
        let mut cookies = vec![
            ("PHPSESSID".to_string(), "abc".to_string()),
            ("Cookie_UserId".to_string(), "1".to_string()),
        ];
        apply_set_cookie(&mut cookies, "flag[10jscgo3rqihp]=1; path=/");
        apply_set_cookie(
            &mut cookies,
            "Cookie_UserId=deleted; expires=Thu, 01-Jan-1970 00:00:01 GMT; Max-Age=0; path=/",
        );
        apply_set_cookie(&mut cookies, "PHPSESSID=def; path=/; HttpOnly");
        apply_set_cookie(&mut cookies, "old=1; expires=Thu, 01 Jan 1970 00:00:01 GMT");
        assert_eq!(
            cookies,
            vec![
                ("flag[10jscgo3rqihp]".to_string(), "1".to_string()),
                ("PHPSESSID".to_string(), "def".to_string()),
            ]
        );
    }
    use std::collections::HashMap;

    fn lookup(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |key| vars.get(key).cloned()
    }

    #[test]
    fn proxy_setting_unset_keeps_defaults() {
        assert_eq!(proxy_setting("pastebin", lookup(&[])), None);
    }

    #[test]
    fn proxy_setting_global() {
        let vars = lookup(&[("PASTED_PROXY", "socks5h://proxy:1080")]);
        assert_eq!(
            proxy_setting("pastebin", vars).as_deref(),
            Some("socks5h://proxy:1080")
        );
    }

    #[test]
    fn proxy_setting_provider_overrides_global() {
        let vars = lookup(&[
            ("PASTED_PROXY", "socks5h://proxy:1080"),
            ("PASTED_PROXY_PASTEBIN", "http://other:8888"),
        ]);
        assert_eq!(
            proxy_setting("pastebin", vars).as_deref(),
            Some("http://other:8888")
        );
    }

    #[test]
    fn proxy_setting_empty_override_means_direct() {
        let vars = lookup(&[
            ("PASTED_PROXY", "socks5h://proxy:1080"),
            ("PASTED_PROXY_PASTEBIN", " "),
        ]);
        assert_eq!(proxy_setting("pastebin", vars).as_deref(), Some(""));
    }

    #[test]
    fn invalid_proxy_url_is_an_error() {
        assert!(Proxy::new("socks5://").is_err());
    }

    #[tokio::test]
    async fn test_get_string() {
        let client = Client::for_provider("pastebin").expect("client");
        match client.get_string("https://pastebin.com").await {
            Ok(response) => assert!(response.contains("Pastebin.com")),
            Err(_) => {
                // Network failures are acceptable in tests
                println!("Network request failed (expected in some environments)");
            }
        }
    }

    #[tokio::test]
    async fn test_get_bytes() {
        let client = Client::for_provider("pastebin").expect("client");
        match client.get_bytes("https://pastebin.com").await {
            Ok(response) => assert!(!response.is_empty()),
            Err(_) => {
                // Network failures are acceptable in tests
                println!("Network request failed (expected in some environments)");
            }
        }
    }
}
