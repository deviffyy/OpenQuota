use std::time::Duration;

use reqwest::{blocking::Client, StatusCode};
use serde_json::Value;

use super::{
    login::{Session, SERVER},
    OpenCodeError,
};
use crate::{models::QuotaWindow, providers::rate_limit::RateLimits};

const GO_USAGE_URL: &str = "https://opencode.ai/zen/go/v1/usage";

#[derive(Debug)]
pub(super) struct UsageResponse {
    pub(super) status: StatusCode,
    pub(super) retry_after: Option<String>,
    pub(super) body: Value,
}

pub(super) struct OpenCodeClient {
    client: Client,
    usage_url: String,
    console_url: String,
}

impl OpenCodeClient {
    pub(super) fn new() -> Result<Self, OpenCodeError> {
        Self::with_endpoint(GO_USAGE_URL, Duration::from_secs(15))
    }

    fn with_endpoint(usage_url: &str, timeout: Duration) -> Result<Self, OpenCodeError> {
        Ok(Self {
            client: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(8))
                .timeout(timeout)
                .user_agent(concat!("OpenQuota/", env!("CARGO_PKG_VERSION")))
                .build()
                .map_err(|_| OpenCodeError::ConnectionFailed)?,
            usage_url: usage_url.into(),
            console_url: SERVER.to_owned(),
        })
    }

    pub(super) fn quotas(
        &self,
        key: &str,
        limits: &RateLimits,
    ) -> Result<Vec<QuotaWindow>, OpenCodeError> {
        let identity = super::workspaces::fingerprint(key);
        self.scoped_quotas(key, None, &identity, limits)
    }

    pub(super) fn scoped_quotas(
        &self,
        token: &str,
        org: Option<&str>,
        identity: &str,
        limits: &RateLimits,
    ) -> Result<Vec<QuotaWindow>, OpenCodeError> {
        limits.check(identity)?;
        let response = self.fetch_go_usage(token, org)?;
        if response.status == StatusCode::TOO_MANY_REQUESTS {
            return Err(limits
                .record(identity, response.retry_after.as_deref())
                .into());
        }
        let quotas = super::mapper::map_go_usage(response)?;
        limits.clear(identity);
        Ok(quotas)
    }

    pub(super) fn fetch_go_usage(
        &self,
        api_key: &str,
        org: Option<&str>,
    ) -> Result<UsageResponse, OpenCodeError> {
        let started = std::time::Instant::now();
        let mut request = self
            .client
            .get(&self.usage_url)
            .bearer_auth(api_key)
            .header("Accept", "application/json");
        if let Some(org) = org {
            request = request.header("x-opencode-org-id", org);
        }
        let response = request.send().map_err(|_| {
            crate::app_warn!("http", "opencode go usage request failed (transport)");
            OpenCodeError::ConnectionFailed
        })?;
        let status = response.status();
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        crate::app_debug!(
            "http",
            "opencode go usage HTTP {} ({}ms)",
            status.as_u16(),
            started.elapsed().as_millis()
        );
        let body = response
            .text()
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or(Value::Null);
        Ok(UsageResponse {
            status,
            body,
            retry_after,
        })
    }

    pub(super) fn key_workspace(&self, key: &str) -> Result<String, OpenCodeError> {
        // The quota response has no workspace metadata. Only request the
        // management identity when a user explicitly migrates a saved card.
        #[derive(serde::Deserialize)]
        struct Me {
            workspace: Workspace,
        }
        #[derive(serde::Deserialize)]
        struct Workspace {
            id: String,
        }
        let response = self
            .client
            .get(format!("{}/api/v2/me", self.console_url))
            .bearer_auth(key)
            .send()
            .map_err(|_| OpenCodeError::ConnectionFailed)?;
        if !response.status().is_success() {
            return Err(OpenCodeError::RequestFailed(response.status().as_u16()));
        }
        let workspace = response
            .json::<Me>()
            .map_err(|_| OpenCodeError::InvalidResponse)?
            .workspace;
        if workspace.id.is_empty() {
            return Err(OpenCodeError::InvalidResponse);
        }
        Ok(workspace.id)
    }

    pub(super) fn plan(&self, session: &Session) -> Option<String> {
        let response = self
            .client
            .get(format!("{}/api/go/status", self.console_url))
            .bearer_auth(&session.access)
            .header("x-org-id", &session.org)
            .timeout(Duration::from_secs(5))
            .send()
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        let status = response.json::<Value>().ok()?;
        match status.get("product")?.as_str()? {
            "go" => Some("Go".into()),
            "go-plus" => Some("Go Plus".into()),
            _ => None,
        }
    }

    pub(super) fn renew(
        &self,
        session: &mut Session,
        limits: &RateLimits,
    ) -> Result<(), OpenCodeError> {
        #[derive(serde::Deserialize)]
        struct Renewal {
            access_token: String,
            refresh_token: String,
            expires_in: i64,
            org_id: Option<String>,
        }
        let identity = session.identity();
        limits.check(&identity)?;
        // Only renew grants issued to the CLI in the isolated device flow.
        let response = self
            .client
            .post(format!("{}/auth/device/token", self.console_url))
            .form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", session.refresh.as_str()),
                ("client_id", "opencode-cli"),
            ])
            .send()
            .map_err(|_| OpenCodeError::ConnectionFailed)?;
        match response.status().as_u16() {
            200..=299 => {}
            400 | 401 | 403 => return Err(OpenCodeError::InvalidAuth),
            429 => {
                return Err(limits
                    .record(
                        &identity,
                        response
                            .headers()
                            .get("retry-after")
                            .and_then(|v| v.to_str().ok()),
                    )
                    .into())
            }
            code => return Err(OpenCodeError::RequestFailed(code)),
        }
        let next = response
            .json::<Renewal>()
            .map_err(|_| OpenCodeError::InvalidResponse)?;
        if next.org_id.is_some_and(|id| id != session.org)
            || next.access_token.is_empty()
            || next.refresh_token.is_empty()
            || next.expires_in <= 0
        {
            return Err(OpenCodeError::InvalidAuth);
        }
        let expires = next
            .expires_in
            .checked_mul(1000)
            .and_then(|v| chrono::Utc::now().timestamp_millis().checked_add(v))
            .ok_or(OpenCodeError::InvalidResponse)?;
        use zeroize::Zeroize;
        session.access.zeroize();
        session.refresh.zeroize();
        session.access = next.access_token;
        session.refresh = next.refresh_token;
        session.expires = expires;
        Ok(())
    }
}

#[cfg(test)]
impl OpenCodeClient {
    pub(super) fn for_test(url: &str, timeout: Duration) -> Self {
        let mut client =
            Self::with_endpoint(url, timeout).expect("test OpenCode endpoint should be valid");
        client.console_url = url.into();
        client
    }
}
