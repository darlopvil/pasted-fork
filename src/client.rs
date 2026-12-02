use axum::http::Response;
use scraper::Html;
use std::{env, fmt, time::Duration};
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
        let agent = self.agent.clone();
        tokio::task::spawn_blocking(move || call(&agent))
            .await
            .map_err(|e| ClientError::IoError(std::io::Error::other(e)))?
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
