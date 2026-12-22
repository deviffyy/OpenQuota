use std::time::Duration;

use reqwest::{blocking::Client, StatusCode};
use serde_json::Value;

use super::ZaiError;
use crate::providers::rate_limit::RateLimits;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Region {
    Global,
    China,
}

impl Region {
    fn configured(region: Option<&str>) -> Result<Self, ZaiError> {
        match region.unwrap_or("").trim().to_ascii_lowercase().as_str() {
            "" | "global" => Ok(Self::Global),
            "cn" => Ok(Self::China),
            _ => Err(ZaiError::InvalidRegion),
        }
    }

    fn base(self) -> &'static str {
        match self {
            Self::Global => "https://api.z.ai",
            Self::China => "https://open.bigmodel.cn",
        }
    }
}

#[derive(Debug)]
pub struct ZaiResponse {
    pub status: StatusCode,
    pub body: Value,
}

pub struct ZaiClient {
    client: Client,
    limits: RateLimits,
    region: Region,
    subscription_url: String,
    quota_url: String,
}

impl ZaiClient {
    pub fn new() -> Result<Self, ZaiError> {
        let region = Region::configured(std::env::var("OPENQUOTA_ZAI_REGION").ok().as_deref())?;
        let base = region.base();
        Self::with_endpoints(
            region,
            &format!("{base}/api/biz/subscription/list"),
            &format!("{base}/api/monitor/usage/quota/limit"),
            Duration::from_secs(15),
        )
    }

    fn with_endpoints(
        region: Region,
        subscription_url: &str,
        quota_url: &str,
        timeout: Duration,
    ) -> Result<Self, ZaiError> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .timeout(timeout)
            .user_agent(concat!("OpenQuota/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| ZaiError::ConnectionFailed)?;
        Ok(Self {
            client,
            limits: RateLimits::default(),
            region,
            subscription_url: subscription_url.to_owned(),
            quota_url: quota_url.to_owned(),
        })
    }

    pub fn fetch_quota(&self, api_key: &str) -> Result<ZaiResponse, ZaiError> {
        self.fetch(&self.quota_url, api_key, "quota")
    }

    pub fn fetch_subscription(&self, api_key: &str) -> Result<ZaiResponse, ZaiError> {
        self.fetch(&self.subscription_url, api_key, "subscription")
    }

    fn fetch(&self, url: &str, api_key: &str, endpoint: &str) -> Result<ZaiResponse, ZaiError> {
        let started = std::time::Instant::now();
        let request = self.client.get(url);
        let request = match self.region {
            Region::Global => request.bearer_auth(api_key),
            Region::China => request.header(reqwest::header::AUTHORIZATION, api_key),
        };
        let response = self.limits.send_for_key(api_key, endpoint, || {
            request
                .header("Accept", "application/json")
                .send()
                .map_err(|_| {
                    crate::app_warn!("http", "zai {endpoint} request failed (transport)");
                    ZaiError::ConnectionFailed
                })
        })?;
        let status = response.status();
        crate::app_debug!(
            "http",
            "zai {endpoint} HTTP {} ({}ms)",
            status.as_u16(),
            started.elapsed().as_millis()
        );
        let text = response.text().map_err(|_| ZaiError::InvalidResponse)?;
        let body = serde_json::from_str(&text).unwrap_or(Value::Null);
        Ok(ZaiResponse { status, body })
    }
}

#[cfg(test)]
impl ZaiClient {
    pub fn for_test(subscription_url: &str, quota_url: &str, timeout: Duration) -> Self {
        Self::with_endpoints(Region::Global, subscription_url, quota_url, timeout).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::Region;

    #[test]
    fn provider_keys_are_scoped_to_one_selected_region() {
        assert_eq!(Region::configured(None).unwrap().base(), "https://api.z.ai");
        assert_eq!(
            Region::configured(Some(" CN ")).unwrap().base(),
            "https://open.bigmodel.cn"
        );
        assert!(Region::configured(Some("https://example.com")).is_err());
    }
}
