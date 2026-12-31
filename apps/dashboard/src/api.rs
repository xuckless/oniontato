//! The admin API, typed: protobuf both ways. Every call blocks: run it off the main thread.

use std::time::Duration;

use oniontato_admin_api::{Ack, ApiError, CONTENT_TYPE, PATH, prost::Message};
use reqwest::{Method, Url, blocking::Client, header};

pub struct Api {
    http: Client,
    base: String,
    token: String,
}

/// An error as a sentence to show.
pub type Answer<T> = Result<T, String>;

/// A refusal that names no setting.
pub fn plain(message: impl Into<String>) -> ApiError {
    ApiError {
        message: message.into(),
        field: None,
    }
}

impl Api {
    pub fn new(base: &str, token: &str) -> Answer<Self> {
        let url = Url::parse(base)
            .map_err(|_| "Write the address like https://chat.example.com.".to_owned())?;
        // The token must not cross a network in the clear.
        let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if url.scheme() != "https" && !local {
            return Err("Another computer must be reached over https.".to_owned());
        }
        // Already installed is fine. Without it the client would have no TLS at all.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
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

    pub fn get<T: Message + Default>(&self, path: &str) -> Answer<T> {
        self.call(Method::GET, path, None::<&Ack>)
            .map_err(|refused| refused.message)
    }

    pub fn call<T: Message + Default>(
        &self,
        method: Method,
        path: &str,
        body: Option<&impl Message>,
    ) -> Result<T, ApiError> {
        let mut request = self
            .http
            .request(method, format!("{}/{path}", self.base))
            .bearer_auth(&self.token);
        if let Some(body) = body {
            request = request
                .header(header::CONTENT_TYPE, CONTENT_TYPE)
                .body(body.encode_to_vec());
        }
        let response = request
            .send()
            .map_err(|error| plain(format!("The server doesn't answer: {error}")))?;
        let status = response.status();
        let bytes = response.bytes().map_err(|error| plain(error.to_string()))?;
        if !status.is_success() {
            return Err(ApiError::decode(bytes)
                .ok()
                .filter(|error| !error.message.is_empty())
                .unwrap_or_else(|| plain(format!("The server answered {status}."))));
        }
        T::decode(bytes)
            .map_err(|error| plain(format!("The server's answer can't be read: {error}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dashboard_far_away_offers_the_post_quantum_exchange_first() {
        Api::new("https://chat.example.com", "token").unwrap();
        // What a client built without one of its own takes.
        let provider = rustls::crypto::CryptoProvider::get_default().unwrap();
        assert_eq!(
            provider.kx_groups[0].name(),
            rustls::NamedGroup::X25519MLKEM768
        );
    }
}
