//! The admin API, typed. Every call blocks: run it off the main thread.

use std::time::Duration;

use oniontato_admin_api::{ApiError, PATH};
use reqwest::{Method, Url, blocking::Client};
use serde::{Serialize, de::DeserializeOwned};

pub struct Api {
    http: Client,
    base: String,
    token: String,
}

/// An error as a sentence to show.
pub type Answer<T> = Result<T, String>;

impl Api {
    pub fn new(base: &str, token: &str) -> Answer<Self> {
        let url = Url::parse(base)
            .map_err(|_| "Write the address like https://chat.example.com.".to_owned())?;
        // The token must not cross a network in the clear.
        let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if url.scheme() != "https" && !local {
            return Err("Another computer must be reached over https.".to_owned());
        }
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(5))
            // A backup answers only once it is written.
            .timeout(Duration::from_secs(600))
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            http,
            base: format!("{}{PATH}", base.trim_end_matches('/')),
            token: token.to_owned(),
        })
    }

    pub fn get<T: DeserializeOwned>(&self, path: &str) -> Answer<T> {
        self.call(Method::GET, path, None::<&()>)
    }

    /// An answer without a body reads as `()`.
    pub fn call<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&impl Serialize>,
    ) -> Answer<T> {
        let mut request = self
            .http
            .request(method, format!("{}/{path}", self.base))
            .bearer_auth(&self.token);
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request
            .send()
            .map_err(|error| format!("The server doesn't answer: {error}"))?;
        let status = response.status();
        let bytes = response.bytes().map_err(|error| error.to_string())?;
        if !status.is_success() {
            return Err(serde_json::from_slice::<ApiError>(&bytes).map_or_else(
                |_| format!("The server answered {status}."),
                |error| error.message,
            ));
        }
        let json: &[u8] = if bytes.is_empty() { b"null" } else { &bytes };
        serde_json::from_slice(json)
            .map_err(|error| format!("The server's answer can't be read: {error}"))
    }
}
