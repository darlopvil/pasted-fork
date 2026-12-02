use axum::http::Response;
use scraper::Html;
use std::{env, fmt, time::Duration};
use ureq::{Agent, Body, config::IpFamily};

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

impl Client {
    pub fn new() -> Self {
        let config = Agent::config_builder()
            .max_redirects(0)
            .user_agent(
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 \
                 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36",
            )
            .accept("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
            .ip_family(ip_family_from_env())
            .timeout_global(Some(Duration::from_secs(30)))
            .build();

        Self {
            agent: Agent::new_with_config(config),
        }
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

    #[tokio::test]
    async fn test_get_string() {
        let client = Client::new();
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
        let client = Client::new();
        match client.get_bytes("https://pastebin.com").await {
            Ok(response) => assert!(!response.is_empty()),
            Err(_) => {
                // Network failures are acceptable in tests
                println!("Network request failed (expected in some environments)");
            }
        }
    }
}
