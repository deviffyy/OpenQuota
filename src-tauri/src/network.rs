//! A single startup policy for provider, pricing and update requests.
use reqwest::{
    blocking::{Client, ClientBuilder},
    NoProxy, Proxy, Url,
};
use serde::Deserialize;
use std::{path::Path, sync::OnceLock};

static ROUTE: OnceLock<Route> = OnceLock::new();

enum Route {
    Default,
    Proxy(Box<Proxy>),
    Blocked,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    enabled: bool,
    url: Option<String>,
}

pub(crate) fn initialize(app_data: &Path) {
    let route = ROUTE.get_or_init(|| {
        let path = app_data.join("proxy.json");
        match std::env::var("OPENQUOTA_PROXY") {
            Ok(url) => load(Some(&zeroize::Zeroizing::new(url)), &path),
            Err(std::env::VarError::NotPresent) => load(None, &path),
            Err(std::env::VarError::NotUnicode(_)) => Route::Blocked,
        }
    });
    match route {
        Route::Proxy(_) => crate::app_info!("config", "custom network proxy enabled"),
        Route::Blocked => crate::app_warn!(
            "config",
            "invalid proxy configuration, network requests paused"
        ),
        Route::Default => {}
    }
}

pub(crate) fn configuration_error() -> Option<&'static str> {
    matches!(ROUTE.get(), Some(Route::Blocked)).then_some(
        "Network requests are paused. Check OPENQUOTA_PROXY or proxy.json and restart OpenQuota.",
    )
}

fn load(value: Option<&str>, path: &Path) -> Route {
    if let Some(value) = value {
        return if value.eq_ignore_ascii_case("off") {
            Route::Default
        } else {
            route(value)
        };
    }
    let bytes = match std::fs::read(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Route::Default,
        Ok(bytes) => zeroize::Zeroizing::new(bytes),
        Err(_) => return Route::Blocked,
    };
    match serde_json::from_slice::<Config>(&bytes) {
        Ok(Config { enabled: false, .. }) => Route::Default,
        Ok(Config {
            enabled: true,
            url: Some(value),
        }) => route(&zeroize::Zeroizing::new(value)),
        _ => Route::Blocked,
    }
}

fn route(raw: &str) -> Route {
    let Some((_, address)) = raw.split_once("://") else {
        return Route::Blocked;
    };
    if raw.chars().any(|c| c.is_control() || c.is_whitespace())
        || address
            .strip_suffix('/')
            .unwrap_or(address)
            .contains(['/', '\\', '?', '#'])
    {
        return Route::Blocked;
    }
    let Ok(mut url) = Url::parse(raw) else {
        return Route::Blocked;
    };
    if !matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h")
        || url.host_str().is_none()
        || url.port() == Some(0)
    {
        return Route::Blocked;
    }
    if url.scheme().starts_with("socks")
        && url.port().is_none()
        && url.set_port(Some(1080)).is_err()
    {
        return Route::Blocked;
    }
    let Ok(proxy) = Proxy::all(url) else {
        return Route::Blocked;
    };
    Route::Proxy(Box::new(
        proxy.no_proxy(NoProxy::from_string("localhost,127.0.0.0/8,::1")),
    ))
}

// Reject the connection before DNS or TCP if a user explicitly requested an invalid
// proxy. Local history and account settings remain accessible in the desktop app.
fn reject<T>(_: T) -> Result<T, std::io::Error> {
    Err(std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        "Proxy configuration unavailable",
    ))
}

impl Route {
    fn builder(&self) -> ClientBuilder {
        let client = Client::builder();
        match self {
            Self::Default => client,
            Self::Proxy(proxy) => client.proxy(*proxy.clone()),
            Self::Blocked => client.connector_layer(tower::filter::FilterLayer::new(reject)),
        }
    }
}

pub(crate) fn client() -> ClientBuilder {
    ROUTE.get().unwrap_or(&Route::Default).builder()
}

pub(crate) fn configure_update(client: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    update_client(ROUTE.get().unwrap_or(&Route::Default), client)
}

fn update_client(route: &Route, client: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    match route {
        Route::Default => client,
        Route::Proxy(proxy) => client.proxy(*proxy.clone()),
        Route::Blocked => client.connector_layer(tower::filter::FilterLayer::new(reject)),
    }
}

#[cfg(test)]
mod tests;
