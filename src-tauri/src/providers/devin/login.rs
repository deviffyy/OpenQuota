//! Browser sign-in when Devin CLI is unavailable. The listener belongs to
//! one attempt and closes on callback, cancellation or timeout.
use reqwest::Url;
use std::time::Duration;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    time::timeout,
};
use zeroize::Zeroizing;

use super::auth::DevinAuth;
use crate::providers::cli_login;

const FAILED: &str = "Devin could not complete sign-in. Try again or choose a credentials file.";
const DENIED: &str = "Devin sign-in was declined.";
const TOKEN_URL: &str = "https://api.devin.ai/auth/cli/token";
const PREFIX: &str = "devin-session-token$";

fn callback(target: &str, state: &str) -> Option<Result<String, &'static str>> {
    let params = target.strip_prefix("/callback?")?;
    let url = Url::parse(&format!("http://127.0.0.1/callback?{params}")).ok()?;
    let mut received = None;
    let mut code = None;
    let mut denied = false;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "state" if received.is_none() => received = Some(value),
            "code" if code.is_none() => code = Some(value),
            "error" if !denied => denied = true,
            "state" | "code" | "error" => return None,
            _ => {}
        }
    }
    if received.as_deref() != Some(state) {
        return None;
    }
    if denied {
        return Some(Err(DENIED));
    }
    let code = code?;
    if code.is_empty() || code.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    Some(Ok(code.into_owned()))
}

async fn receive(
    stream: &mut TcpStream,
    host: &str,
    state: &str,
) -> Option<Result<String, &'static str>> {
    let mut input = BufReader::new(stream.take(16 * 1024)).lines();
    let request = input.next_line().await.ok()??;
    let target = request.strip_prefix("GET ")?.strip_suffix(" HTTP/1.1")?;
    let mut matched = false;
    loop {
        let header = input.next_line().await.ok()??;
        if header.is_empty() {
            break;
        }
        let (name, value) = header.split_once(':')?;
        if name.eq_ignore_ascii_case("host") {
            if matched || value.trim() != host {
                return None;
            }
            matched = true;
        }
    }
    if !matched {
        return None;
    }
    callback(target, state)
}

async fn wait_for_code(
    listener: TcpListener,
    host: &str,
    state: &str,
) -> Result<Zeroizing<String>, &'static str> {
    loop {
        let (mut stream, _) = listener.accept().await.map_err(|_| FAILED)?;
        // Ignore unrelated browser requests and incomplete connections.
        let read = timeout(Duration::from_secs(2), receive(&mut stream, host, state)).await;
        let result = read.ok().flatten();
        let (status, text) = match &result {
            Some(Ok(_)) => (
                "200 OK",
                "Return to OpenQuota to finish signing in to Devin.",
            ),
            Some(Err(_)) => ("400 Bad Request", DENIED),
            None => ("404 Not Found", "Unknown sign-in request."),
        };
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{text}",
            text.len()
        );
        let _ = timeout(
            Duration::from_secs(1),
            stream.write_all(response.as_bytes()),
        )
        .await;
        if let Some(result) = result {
            return result.map(Zeroizing::new);
        }
    }
}

pub(crate) async fn sign_in(open: impl FnOnce(&str) -> bool) -> Result<DevinAuth, &'static str> {
    authorize(TOKEN_URL, open).await
}

pub(super) async fn authorize(
    token_url: &str,
    open: impl FnOnce(&str) -> bool,
) -> Result<DevinAuth, &'static str> {
    #[derive(serde::Deserialize)]
    struct Grant {
        token: String,
    }

    let client = cli_login::sign_in_client()?;
    let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|_| {
        "Cannot open the local Devin sign-in page. Choose a credentials file instead."
    })?;
    let host = listener.local_addr().map_err(|_| FAILED)?.to_string();
    let state = uuid::Uuid::new_v4().to_string();
    let (verifier, challenge) = cli_login::pkce()?;
    let mut url = Url::parse("https://app.devin.ai/auth/cli/continue").map_err(|_| FAILED)?;
    url.query_pairs_mut()
        .append_pair("redirect_uri", &format!("http://{host}/callback"))
        .append_pair("state", &state)
        .append_pair("prompt", "select_account")
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("cli_pkce_marker", "1");

    if !open(url.as_str()) {
        return Err("Could not open the Devin sign-in page.");
    }
    let code = timeout(
        Duration::from_secs(300),
        wait_for_code(listener, &host, &state),
    )
    .await
    .map_err(|_| "Devin sign-in timed out. Try again.")??;
    let response = client
        .post(token_url)
        .json(&serde_json::json!({"code":code.as_str(), "code_verifier":verifier.as_str()}))
        .send()
        .await
        .map_err(|_| FAILED)?;
    if !response.status().is_success() {
        return Err(FAILED);
    }
    let grant = response.json::<Grant>().await.map_err(|_| FAILED)?;
    let token = grant.token.strip_prefix(PREFIX).unwrap_or(&grant.token);
    if token.is_empty() || token.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(FAILED);
    }
    Ok(DevinAuth {
        api_key: format!("{PREFIX}{token}"),
        api_server_url: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_denial_for_the_pending_attempt_ends_sign_in() {
        assert_eq!(callback("/callback?error=denied&state=old", "new"), None);
        assert_eq!(
            callback("/callback?state=new&error=denied", "new"),
            Some(Err(DENIED))
        );
        assert_eq!(callback("/callback?state=new&code=", "new"), None);
        assert_eq!(callback("/callback?state=new&code=bad%0Acode", "new"), None);
    }
}
