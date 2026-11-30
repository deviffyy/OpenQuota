use reqwest::blocking::Client;
use serde_json::{json, Value};

use super::{discovery::LanguageServer, AntigravityError};

/// Connect-RPC service exposed on localhost by the official Antigravity client's
/// language server (the IDE's `language_server` process, or the `agy` CLI).
/// All quota data is read from this local endpoint.
const SERVICE: &str = "exa.language_server_pb.LanguageServerService";

pub struct AntigravityClient {
    local: Client,
}

impl AntigravityClient {
    pub fn new() -> Result<Self, AntigravityError> {
        // The language server binds a random localhost port and may serve HTTPS
        // with a self-signed certificate, so local certificates are accepted.
        // Every request this client makes stays on 127.0.0.1.
        let local = Client::builder()
            .danger_accept_invalid_certs(true)
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .map_err(|_| AntigravityError::Unavailable)?;
        Ok(Self { local })
    }

    /// Call one Connect-RPC method on the official client's local language
    /// server and return its JSON response, if any endpoint answers.
    ///
    /// This is the compliant quota source: we read quota state that the running
    /// official Antigravity client already maintains on localhost. We never
    /// read the subscription OAuth credential, never refresh it at Google's
    /// token endpoint, and never call the Cloud Code `v1internal` backend.
    /// Reusing that OAuth login state from a third-party application is not
    /// permitted under Antigravity's terms and can get the Google account
    /// flagged by anti-abuse systems, so the remote path was removed.
    pub fn call_language_server(&self, server: &LanguageServer, method: &str) -> Option<Value> {
        let mut endpoints = Vec::new();
        for port in &server.ports {
            endpoints.push(("https", *port));
            endpoints.push(("http", *port));
        }
        if let Some(port) = server.extension_port {
            endpoints.push(("http", port));
        }
        for (scheme, port) in endpoints {
            let url = format!("{scheme}://127.0.0.1:{port}/{SERVICE}/{method}");
            // `server.csrf` is the language server's local session token taken
            // from its `--csrf_token` process argument, not the subscription
            // OAuth credential. It only authorizes this localhost RPC.
            let response = self
                .local
                .post(url)
                .header("Content-Type", "application/json")
                .header("Connect-Protocol-Version", "1")
                .header("x-codeium-csrf-token", &server.csrf)
                .json(&json!({"metadata": {
                    "ideName": "antigravity",
                    "extensionName": "antigravity",
                    "ideVersion": "unknown",
                    "locale": "en"
                }}))
                .send();
            let Ok(response) = response else {
                crate::app_debug!(
                    "http",
                    "antigravity local language-server request unavailable"
                );
                continue;
            };
            crate::app_debug!(
                "http",
                "antigravity local language-server HTTP {}",
                response.status().as_u16()
            );
            if response.status().is_success() {
                if let Ok(body) = response.json() {
                    return Some(body);
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{AntigravityClient, LanguageServer};
    use crate::providers::test_http;

    fn extension_port(base: &str) -> u16 {
        base.rsplit_once(':')
            .and_then(|(_, port)| port.parse().ok())
            .expect("mock base should carry a port")
    }

    fn server(base: &str) -> LanguageServer {
        LanguageServer {
            csrf: "csrf-token".into(),
            ports: Vec::new(),
            extension_port: Some(extension_port(base)),
        }
    }

    #[test]
    fn reads_quota_from_the_local_language_server() {
        let body = json!({"userStatus": {"userTier": {"name": "Google AI Pro"}}}).to_string();
        let base = test_http::serve_once(200, &[], &body);
        let client = AntigravityClient::new().unwrap();

        let status = client
            .call_language_server(&server(&base), "GetUserStatus")
            .expect("a successful local response should be parsed");
        assert_eq!(
            status.pointer("/userStatus/userTier/name"),
            Some(&json!("Google AI Pro"))
        );
    }

    #[test]
    fn ignores_non_success_local_responses() {
        let base = test_http::serve_once(404, &[], "{}");
        let client = AntigravityClient::new().unwrap();

        assert!(client
            .call_language_server(&server(&base), "GetUserStatus")
            .is_none());
    }
}
