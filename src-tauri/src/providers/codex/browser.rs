//! Each browser login belongs to its own Codex home. The CLI owns OAuth,
//! credential storage and token rotation. The session label stays separate
//! from the identity hash and the cached quota data.
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use chrono::Utc;
use serde_json::{json, Value};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::oneshot,
    time::timeout,
};

use super::{
    activity::ProfileActivity,
    auth,
    client::{CodexClient, UsageResponse},
    mapper,
    reports::Route,
    CodexError,
};
use crate::models::ProviderSnapshot;

mod reset;
pub(super) use reset::claim_reset;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(25);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(240);

fn cli_path() -> Option<PathBuf> {
    let mut dirs: Vec<_> = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .filter(|dir| dir.is_absolute())
        .collect();
    #[cfg(unix)]
    {
        if let Some(home) = env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join(".local/bin"));
        }
        dirs.extend(["/opt/homebrew/bin".into(), "/usr/local/bin".into()]);
    }
    #[cfg(windows)]
    if let Some(appdata) = env::var_os("APPDATA") {
        dirs.push(PathBuf::from(appdata).join("npm"));
    }
    for dir in dirs.into_iter().filter(|dir| dir.is_absolute()) {
        let executable = dir.join(format!("codex{}", env::consts::EXE_SUFFIX));
        if executable.is_file() {
            return Some(executable);
        }
        // npm installs a .cmd shim. Invoke its native binary without a shell.
        #[cfg(windows)]
        {
            let arch = if cfg!(target_arch = "aarch64") {
                "arm64"
            } else {
                "x64"
            };
            let binary = format!(
                "codex-win32-{arch}/vendor/{}-pc-windows-msvc/bin/codex.exe",
                env::consts::ARCH
            );
            let packages = dir.join("node_modules/@openai");
            for root in [packages.join("codex/node_modules/@openai"), packages] {
                let native = root.join(&binary);
                if native.is_file() {
                    return Some(native);
                }
            }
        }
    }
    None
}

pub(super) fn valid_name(name: &str) -> bool {
    name.strip_prefix("login-").is_some_and(|suffix| {
        suffix.len() == 16 && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

fn private_home(home: &Path) -> bool {
    home.is_absolute()
        && home
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(valid_name)
        && [Some(home), home.parent()].into_iter().all(|p| {
            p.and_then(|p| p.symlink_metadata().ok())
                .is_some_and(|meta| {
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::MetadataExt;
                        if meta.file_attributes() & 0x400 != 0 {
                            return false;
                        }
                    }
                    meta.is_dir()
                })
        })
}

struct Server {
    child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    id: u32,
}

impl Server {
    async fn start(home: &Path) -> Result<Self, CodexError> {
        if !private_home(home) {
            return Err(CodexError::SessionExpired);
        }
        let mut cmd =
            crate::child_process::background_command(cli_path().ok_or(CodexError::CliUnavailable)?);
        for (key, _) in env::vars_os() {
            let name = key.to_string_lossy().to_ascii_uppercase();
            if name.starts_with("CODEX_") || name.starts_with("OPENAI_") {
                cmd.env_remove(key);
            }
        }
        cmd.current_dir(home)
            .env("CODEX_HOME", home)
            .args([
                "-c",
                r#"cli_auth_credentials_store="keyring""#,
                "-c",
                "check_for_update_on_startup=false",
                "-c",
                "analytics.enabled=false",
                "-c",
                "features.plugins=false",
                "-c",
                "features.apps=false",
                "app-server",
                "--listen",
                "stdio://",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = Command::from(cmd)
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| CodexError::CliUnavailable)?;
        let mut server = Self {
            stdin: child.stdin.take().ok_or(CodexError::CliUnavailable)?,
            lines: BufReader::new(child.stdout.take().ok_or(CodexError::CliUnavailable)?).lines(),
            child,
            id: 0,
        };
        // accountSession/list exposes the active member and selected workspace
        // without requiring a successful workspace metadata request.
        let params = json!({
            "clientInfo": {"name":"openquota", "title":"OpenQuota", "version":env!("CARGO_PKG_VERSION")},
            "capabilities": {"experimentalApi":true}
        });
        server
            .call("initialize", params)
            .await
            .map_err(|_| CodexError::CliUnavailable)?;
        server
            .send(json!({"method":"initialized","params":{}}))
            .await?;
        Ok(server)
    }

    async fn send(&mut self, message: Value) -> Result<(), CodexError> {
        self.stdin
            .write_all(format!("{message}\n").as_bytes())
            .await
            .map_err(|_| CodexError::ConnectionFailed)
    }

    async fn next(&mut self) -> Result<Value, CodexError> {
        let line = self
            .lines
            .next_line()
            .await
            .ok()
            .flatten()
            .ok_or(CodexError::ConnectionFailed)?;
        serde_json::from_str(&line).map_err(|_| CodexError::InvalidResponse)
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, CodexError> {
        self.id += 1;
        timeout(REQUEST_TIMEOUT, async {
            self.send(json!({"id":self.id,"method":method,"params":params}))
                .await?;
            loop {
                let mut response = self.next().await?;
                if response["id"] == self.id && response.get("method").is_none() {
                    if let Some(error) = response.get("error") {
                        if method == "account/login/start" && login_port_busy(error) {
                            return Err(CodexError::LoginPortBusy);
                        }
                        return Err(rpc_error(error));
                    }
                    return response
                        .get_mut("result")
                        .map(Value::take)
                        .ok_or(CodexError::InvalidResponse);
                }
            }
        })
        .await
        .map_err(|_| CodexError::ConnectionFailed)?
    }

    async fn login(
        &mut self,
        cancel: &mut oneshot::Receiver<()>,
        device_code: bool,
        open: impl FnOnce(&str, Option<&str>) -> bool,
    ) -> Result<bool, CodexError> {
        let (result, device_code) = tokio::select! {
            biased;
            _ = &mut *cancel => return Ok(false),
            result = start_login(self, device_code) => result?,
        };
        let id = result["loginId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(CodexError::SignInFailed)?;
        let outcome = tokio::select! {
            biased;
            _ = cancel => Ok(false),
            _ = tokio::time::sleep(LOGIN_TIMEOUT) => Err(CodexError::SignInTimeout),
            result = async {
                let (url,code) = login_prompt(&result,device_code).ok_or(CodexError::SignInFailed)?;
                if !open(url,code) { return Err(CodexError::SignInFailed); }
                loop {
                    let event = self.next().await?;
                    if let Some(success) = completion(&event, id) {
                        return success.then_some(true).ok_or(CodexError::SignInFailed);
                    }
                }
            } => result
        };
        if !matches!(outcome, Ok(true)) {
            let _ = timeout(
                Duration::from_secs(2),
                self.call("account/login/cancel", json!({"loginId":id})),
            )
            .await;
        }
        outcome
    }

    async fn read(&mut self) -> Result<Reading, CodexError> {
        let sessions = sessions(self).await?;
        let account = active_session(&sessions)?;
        let limits = self.call("account/rateLimits/read", json!({})).await?;
        reading(account, &limits)
    }

    async fn stop(mut self) {
        drop(self.stdin);
        if timeout(Duration::from_secs(1), self.child.wait())
            .await
            .is_err()
        {
            let _ = self.child.kill().await;
        }
    }
}

// Codex currently has no distinct RPC code for an occupied callback port.
// Match only its exact loopback error before any browser URL has been issued.
fn login_port_busy(error: &Value) -> bool {
    error["code"] == -32603
        && error["data"].is_null()
        && error["message"]
            .as_str()
            .and_then(|s| s.strip_prefix("failed to start login server: Port 127.0.0.1:"))
            .and_then(|s| s.strip_suffix(" is already in use"))
            .and_then(|s| s.parse::<u16>().ok())
            .is_some_and(|port| port > 0)
}

async fn start_login(
    session: &mut impl Session,
    device: bool,
) -> Result<(Value, bool), CodexError> {
    if !device {
        match session
            .request("account/login/start", json!({"type":"chatgpt"}))
            .await
        {
            Ok(result) => return Ok((result, false)),
            Err(CodexError::LoginPortBusy) => {}
            Err(error) => return Err(error),
        }
    }
    let result = session
        .request("account/login/start", json!({"type":"chatgptDeviceCode"}))
        .await?;
    Ok((result, true))
}

// Only interpret structured errors. CLI messages can contain URLs and account metadata.
fn rpc_error(error: &Value) -> CodexError {
    let data = &error["data"];
    let info = &data["codexErrorInfo"];
    let status = data["httpStatusCode"]
        .as_u64()
        .or_else(|| info["httpConnectionFailed"]["httpStatusCode"].as_u64());
    match (error["code"].as_i64(), status) {
        (Some(-32601 | -32602), _) => CodexError::CliUnavailable,
        (_, Some(401)) => CodexError::SessionExpired,
        (Some(-32001), _) | (_, Some(429)) => CodexError::Busy,
        (_, Some(403)) => CodexError::AccessDenied,
        (_, Some(500..=599)) => CodexError::ConnectionFailed,
        _ if info == "unauthorized" => CodexError::SessionExpired,
        _ => CodexError::CliRequestFailed,
    }
}

fn login_prompt(result: &Value, device_code: bool) -> Option<(&str, Option<&str>)> {
    if !device_code {
        let url = result["authUrl"].as_str().filter(|url| trusted_url(url))?;
        return Some((url, None));
    }
    let url = result["verificationUrl"]
        .as_str()
        .filter(|url| trusted_url(url))?;
    let code = result["userCode"].as_str()?.trim();
    if result["type"] != "chatgptDeviceCode"
        || !(6..=32).contains(&code.len())
        || !code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return None;
    }
    Some((url, Some(code)))
}

fn trusted_url(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|url| {
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none()
            && matches!(url.host_str(), Some("auth.openai.com" | "chatgpt.com"))
    })
}

fn completion(event: &Value, id: &str) -> Option<bool> {
    (event["method"] == "account/login/completed" && event["params"]["loginId"] == id)
        .then(|| event["params"]["success"] == true)
}

pub(crate) struct Reading {
    pub identity: String,
    pub workspace_key: String,
    pub account_label: Option<String>,
    pub snapshot: ProviderSnapshot,
}

impl Reading {
    pub fn into_refresh(mut self, id: &str) -> crate::providers::ProviderRefresh {
        self.snapshot.provider_id = id.to_owned();
        crate::providers::ProviderRefresh {
            snapshot: self.snapshot,
            source: crate::models::SnapshotSource::Live,
            cache_identity: Some(self.identity),
            account_label: self.account_label,
            account: None,
        }
    }
}

trait Session {
    async fn request(&mut self, method: &str, params: Value) -> Result<Value, CodexError>;
}

impl Session for Server {
    async fn request(&mut self, method: &str, params: Value) -> Result<Value, CodexError> {
        self.call(method, params).await
    }
}

async fn sessions(session: &mut impl Session) -> Result<Value, CodexError> {
    session
        .request(
            "accountSession/list",
            json!({"refreshWorkspaceMetadata":false}),
        )
        .await
}

fn same_login(account: &Value, current: &Value) -> bool {
    account["sessionId"]
        .as_str()
        .is_some_and(|id| !id.is_empty())
        && current["sessionId"] == account["sessionId"]
        && current["selectedWorkspaceAccountId"] == account["selectedWorkspaceAccountId"]
        && current["userId"] == account["userId"]
}

pub(super) async fn activity(home: &Path, identity: &str) -> Result<ProfileActivity, CodexError> {
    let mut server = Server::start(home).await?;
    let result = read_activity(&mut server, identity).await;
    server.stop().await;
    result
}

async fn read_activity(
    server: &mut impl Session,
    identity: &str,
) -> Result<ProfileActivity, CodexError> {
    let before = verified_session(server, identity).await?;
    let result = server.request("account/usage/read", json!({})).await?;
    let after = sessions(server).await?;
    if !same_login(&before, active_session(&after)?) {
        return Err(CodexError::ProfileChanged);
    }
    ProfileActivity::parse(&result)
}

async fn verified_session(server: &mut impl Session, identity: &str) -> Result<Value, CodexError> {
    let before = sessions(server).await?;
    let account = active_session(&before)?;
    let required = |v: &Value| {
        v.as_str()
            .and_then(auth::nonempty_lowercase)
            .ok_or(CodexError::UnverifiedAccount)
    };
    let user = required(&account["userId"])?;
    let workspace = required(&account["selectedWorkspaceAccountId"])?;
    if auth::member_key_for(&workspace, &user) != identity {
        return Err(CodexError::ProfileChanged);
    }
    Ok(account.clone())
}

// account/usage/read is profile-wide. Use the installed CLI's current ChatGPT
// authorization only for the selected member's first-party workspace report.
// No token is returned to the webview, saved, logged or used to refresh a session.
pub(super) async fn workspace_report(
    home: &Path,
    identity: &str,
    client: CodexClient,
    route: Route,
    end: chrono::NaiveDate,
) -> Result<UsageResponse, CodexError> {
    let mut server = Server::start(home).await?;
    let result = read_workspace(&mut server, identity, client, route, end).await;
    server.stop().await;
    result
}

async fn read_workspace(
    server: &mut impl Session,
    identity: &str,
    client: CodexClient,
    route: Route,
    end: chrono::NaiveDate,
) -> Result<UsageResponse, CodexError> {
    let before = verified_session(server, identity).await?;
    let workspace = before["selectedWorkspaceAccountId"]
        .as_str()
        .ok_or(CodexError::UnverifiedAccount)?
        .to_owned();
    let mut status = server
        .request(
            "getAuthStatus",
            json!({"includeToken":true,"refreshToken":false}),
        )
        .await?;
    if status["authMethod"] != "chatgpt" {
        return Err(CodexError::ReportUnavailable);
    }
    let Value::String(token) = status["authToken"].take() else {
        return Err(CodexError::ReportUnavailable);
    };
    let token = zeroize::Zeroizing::new(token);
    if auth::activity_identity(&token).as_deref() != Some(identity) {
        return Err(CodexError::ProfileChanged);
    }
    let response = tauri::async_runtime::spawn_blocking(move || {
        client.fetch_activity(route, end, &token, &workspace)
    })
    .await
    .map_err(|_| CodexError::ConnectionFailed)??;
    let after = sessions(server).await?;
    if !same_login(&before, active_session(&after)?) {
        return Err(CodexError::ProfileChanged);
    }
    Ok(response)
}

fn active_session(result: &Value) -> Result<&Value, CodexError> {
    let mut active = result["sessions"]
        .as_array()
        .ok_or(CodexError::UnverifiedAccount)?
        .iter()
        .filter(|session| session["isActive"] == true);
    let session = active.next().ok_or(CodexError::SessionExpired)?;
    if active.next().is_some()
        || (!result["activeSessionId"].is_null()
            && result["activeSessionId"] != session["sessionId"])
    {
        return Err(CodexError::UnverifiedAccount);
    }
    Ok(session)
}

fn reading(account: &Value, limits: &Value) -> Result<Reading, CodexError> {
    let required = |v: &Value| {
        v.as_str()
            .and_then(auth::nonempty_lowercase)
            .ok_or(CodexError::UnverifiedAccount)
    };
    let user = required(&account["userId"])?;
    let selected = &account["selectedWorkspaceAccountId"];
    let workspace = if limits["accountId"].is_null() {
        required(selected)?
    } else {
        let reported = required(&limits["accountId"])?;
        if !selected.is_null() && required(selected)? != reported {
            return Err(CodexError::ProfileChanged);
        }
        reported
    };
    let now = Utc::now();
    let mapped = mapper::map_server_usage(limits, now)?;
    if mapped.quotas.is_empty() && mapped.value_metrics.is_empty() {
        return Err(CodexError::InvalidResponse);
    }
    Ok(Reading {
        identity: auth::member_key_for(&workspace, &user),
        account_label: auth::display_email(&account["email"]),
        workspace_key: crate::hashing::sha256_hex(workspace.as_bytes()),
        snapshot: ProviderSnapshot {
            provider_id: String::new(),
            plan: mapped.plan,
            quotas: mapped.quotas,
            value_metrics: mapped.value_metrics,
            status_metrics: vec![],
            notices: vec![],
            usage: Default::default(),
            warnings: vec![],
            refreshed_at: now,
        },
    })
}

pub(crate) async fn sign_in(
    home: &Path,
    cancel: &mut oneshot::Receiver<()>,
    device_code: bool,
    open: impl FnOnce(&str, Option<&str>) -> bool,
) -> Result<Option<Reading>, CodexError> {
    let mut server = Server::start(home).await?;
    let result = match server.login(cancel, device_code, open).await {
        Ok(true) => tokio::select! {
            biased;
            _ = &mut *cancel => Ok(None),
            reading = server.read() => reading.map(Some),
        },
        Ok(false) => Ok(None),
        Err(e) => Err(e),
    };
    if !matches!(result, Ok(Some(_))) {
        let _ = timeout(
            Duration::from_secs(3),
            server.call("account/logout", json!({})),
        )
        .await;
    }
    server.stop().await;
    result
}

pub(super) async fn refresh(home: &Path, expected: &str) -> Result<Reading, CodexError> {
    let mut server = Server::start(home).await?;
    let result = server.read().await;
    server.stop().await;
    let reading = result?;
    if reading.identity != expected {
        return Err(CodexError::ProfileChanged);
    }
    Ok(reading)
}

pub(crate) async fn disconnect(home: &Path) -> bool {
    if !private_home(home) {
        return false;
    }
    let logout = async {
        let mut server = Server::start(home).await.ok()?;
        let result = server.call("account/logout", json!({})).await;
        server.stop().await;
        result.ok()
    };
    let signed_out = matches!(timeout(Duration::from_secs(6), logout).await, Ok(Some(_)));
    if !signed_out {
        crate::app_warn!(
            "auth:codex",
            "Could not confirm sign-out for a disconnected profile"
        );
    }
    if !private_home(home) || fs::remove_dir_all(home).is_err() {
        crate::app_warn!(
            "auth:codex",
            "Could not remove a disconnected profile directory"
        );
        return false;
    }
    signed_out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_reports_verify_the_member_before_fetch_and_the_session_afterwards() {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
        struct Mock {
            authorization: Value,
            switched: bool,
            requested: bool,
        }
        impl Session for Mock {
            async fn request(&mut self, method: &str, params: Value) -> Result<Value, CodexError> {
                match method {
                    "accountSession/list" => Ok(json!({"sessions":[{
                        "isActive":true,"sessionId":if self.requested && self.switched {"two"}else{"one"},
                        "userId":"member","selectedWorkspaceAccountId":"work"
                    }]})),
                    "getAuthStatus" => {
                        assert_eq!(params, json!({"includeToken":true,"refreshToken":false}));
                        self.requested = true;
                        Ok(self.authorization.take())
                    }
                    _ => panic!("unexpected method"),
                }
            }
        }
        let authorization = |workspace: &str, user: &str| {
            let claims = json!({"https://api.openai.com/auth":{"chatgpt_account_id":workspace,"chatgpt_user_id":user}});
            json!({"authMethod":"chatgpt","authToken":format!("mock.{}.test",URL_SAFE_NO_PAD.encode(claims.to_string()))})
        };
        let read = |status: Value, switched: bool, serve: bool| {
            let url = if serve {
                crate::providers::test_http::serve_once(200, &[], "{}")
            } else {
                "http://127.0.0.1:0".to_owned()
            };
            let client =
                CodexClient::with_endpoints(&url, &url, &url, Duration::from_secs(2)).unwrap();
            let mut session = Mock {
                authorization: status,
                switched,
                requested: false,
            };
            tauri::async_runtime::block_on(read_workspace(
                &mut session,
                &auth::member_key_for("work", "member"),
                client,
                Route::Models,
                Utc::now().date_naive(),
            ))
        };
        for bad in [
            authorization("personal", "member"),
            authorization("work", "other"),
        ] {
            assert!(matches!(
                read(bad, false, false),
                Err(CodexError::ProfileChanged)
            ));
        }
        assert!(matches!(
            read(json!({"authMethod":"apikey"}), false, false),
            Err(CodexError::ReportUnavailable)
        ));
        assert!(matches!(
            read(authorization("work", "member"), true, true),
            Err(CodexError::ProfileChanged)
        ));
        assert!(read(authorization("work", "member"), false, true).is_ok());
    }

    #[test]
    fn profile_activity_does_not_cross_a_workspace_switch_or_request_thread_data() {
        struct ActivitySession {
            read: bool,
            switched: bool,
        }
        impl Session for ActivitySession {
            async fn request(&mut self, method: &str, params: Value) -> Result<Value, CodexError> {
                Ok(match method {
                    "accountSession/list" => {
                        let workspace = if self.read && self.switched {
                            "personal"
                        } else {
                            "work"
                        };
                        json!({"sessions":[{"isActive":true,"sessionId":"one","userId":"member","selectedWorkspaceAccountId":workspace}]})
                    }
                    "account/usage/read" => {
                        assert_eq!(params, json!({}));
                        self.read = true;
                        json!({"summary":{"lifetimeTokens":1000}})
                    }
                    _ => panic!("unexpected method"),
                })
            }
        }
        let mut session = ActivitySession {
            read: false,
            switched: true,
        };
        let read = |s: &mut ActivitySession, workspace: &str| {
            tauri::async_runtime::block_on(read_activity(
                s,
                &auth::member_key_for(workspace, "member"),
            ))
        };
        assert!(matches!(
            read(&mut session, "personal"),
            Err(CodexError::ProfileChanged)
        ));
        assert!(!session.read);
        assert!(matches!(
            read(&mut session, "work"),
            Err(CodexError::ProfileChanged)
        ));
        assert!(session.read);
        session.switched = false;
        assert!(read(&mut session, "work").is_ok());
    }

    #[test]
    fn login_only_falls_back_once_for_an_occupied_loopback_port() {
        let message = "failed to start login server: Port 127.0.0.1:1457 is already in use";
        assert!(login_port_busy(&json!({"code":-32603,"message":message})));
        for error in [
            json!({"code":-32603,"message":message,"data":{"httpStatusCode":403}}),
            json!({"code":-32603,"message":message.replace("127.0.0.1","example.com")}),
            json!({"code":-32603,"message":format!("{message} extra")}),
            json!({"code":-32001,"message":message}),
        ] {
            assert!(!login_port_busy(&error));
        }

        struct Login(Option<CodexError>, Vec<String>);
        impl Session for Login {
            async fn request(&mut self, method: &str, params: Value) -> Result<Value, CodexError> {
                assert_eq!(method, "account/login/start");
                self.1.push(params["type"].as_str().unwrap().to_owned());
                self.0.take().map_or(Ok(Value::Null), Err)
            }
        }
        tauri::async_runtime::block_on(async {
            let mut login = Login(Some(CodexError::LoginPortBusy), vec![]);
            assert!(start_login(&mut login, false).await.unwrap().1);
            assert_eq!(login.1, ["chatgpt", "chatgptDeviceCode"]);
            let mut denied = Login(Some(CodexError::AccessDenied), vec![]);
            assert!(matches!(
                start_login(&mut denied, false).await,
                Err(CodexError::AccessDenied)
            ));
            assert_eq!(denied.1, ["chatgpt"]);
            let mut device = Login(Some(CodexError::LoginPortBusy), vec![]);
            assert!(start_login(&mut device, true).await.is_err());
            assert_eq!(device.1, ["chatgptDeviceCode"]);
        });
    }

    #[test]
    fn rpc_errors_use_structured_details_only() {
        assert!(matches!(
            rpc_error(&json!({"code":-32601})),
            CodexError::CliUnavailable
        ));
        assert!(matches!(
            rpc_error(&json!({"code":-32001})),
            CodexError::Busy
        ));
        assert!(matches!(
            rpc_error(
                &json!({"data":{"codexErrorInfo":{"httpConnectionFailed":{"httpStatusCode":429}}}})
            ),
            CodexError::Busy
        ));
        assert!(matches!(
            rpc_error(&json!({"data":{"httpStatusCode":401}})),
            CodexError::SessionExpired
        ));
        assert!(matches!(
            rpc_error(&json!({"message":"401 private@example.invalid"})),
            CodexError::CliRequestFailed
        ));
    }

    #[test]
    fn device_sign_in_requires_a_trusted_url_and_a_short_user_code() {
        let url = "https://auth.openai.com/codex/device";
        let mut prompt =
            json!({"type":"chatgptDeviceCode","verificationUrl":url,"userCode":"EXAM-PLE1"});
        assert_eq!(login_prompt(&prompt, true), Some((url, Some("EXAM-PLE1"))));
        assert!(login_prompt(&prompt, false).is_none());
        prompt["verificationUrl"] = json!("https://invalid.example/device");
        assert!(login_prompt(&prompt, true).is_none());
        prompt["verificationUrl"] = json!(url);
        prompt["userCode"] = json!("unexpected content");
        assert!(login_prompt(&prompt, true).is_none());
    }

    #[test]
    fn login_accepts_only_trusted_urls_and_matching_completions() {
        assert!(trusted_url("https://auth.openai.com/oauth/authorize"));
        for url in [
            "http://auth.openai.com",
            "https://auth.openai.com.example.org/",
            "https://user@chatgpt.com",
            "https://chatgpt.com:8000",
            "file:///tmp/foo",
        ] {
            assert!(!trusted_url(url));
        }
        let event =
            json!({"method":"account/login/completed","params":{"loginId":"two","success":true}});
        assert_eq!(completion(&event, "one"), None);
        assert_eq!(completion(&event, "two"), Some(true));
        assert_eq!(
            completion(&json!({"method":"account/updated"}), "two"),
            None
        );
    }

    #[test]
    fn uses_only_a_single_consistent_active_session() {
        let mut list = json!({"activeSessionId":"b","sessions":[
            {"isActive":false,"sessionId":"a"},{"isActive":true,"sessionId":"b"}
        ]});
        assert_eq!(active_session(&list).unwrap()["sessionId"], "b");
        list["sessions"][0]["isActive"] = json!(true);
        assert!(active_session(&list).is_err());
        list["sessions"][1]["isActive"] = json!(false);
        assert!(active_session(&list).is_err());
        assert!(matches!(
            active_session(&json!({"sessions":[]})),
            Err(CodexError::SessionExpired)
        ));
    }

    #[test]
    fn rejects_cross_workspace_usage_and_accepts_a_verified_selected_workspace() {
        let account = json!({"userId":"u", "selectedWorkspaceAccountId":"personal"});
        let mut limits = json!({"rateLimits":{"primary":{"usedPercent":15}}});
        assert_eq!(
            reading(&account, &limits).unwrap().identity,
            auth::member_key_for("personal", "u")
        );
        limits["accountId"] = json!("work");
        assert!(matches!(
            reading(&account, &limits),
            Err(CodexError::ProfileChanged)
        ));
    }

    #[test]
    fn cli_usage_matches_the_folder_identity_and_preserves_bucket_durations() {
        let account = json!({"userId":" User ", "email":"Member@example.invalid"});
        let limits = json!({
            "accountId":" Work ",
            "rateLimitsByLimitId":{
                "codex":{"planType":"business","primary":{"usedPercent":40,"windowDurationMins":10080,"resetsAt":1900000000},
                    "individualLimit":{"used":"25","limit":"100","resetsAt":1900000000},
                    "credits":{"hasCredits":true,"balance":"18.50"}},
                "codex_spark":{"primary":{"usedPercent":10,"windowDurationMins":300}}
            },
            "rateLimitResetCredits":{"availableCount":1, "credits":[{"status":"available","expiresAt":1900000000}]}
        });
        let result = reading(&account, &limits).unwrap();
        assert_eq!(result.identity, auth::member_key_for("work", "user"));
        assert_eq!(
            result.account_label.as_deref(),
            Some("Member@example.invalid")
        );
        assert!(!serde_json::to_string(&result.snapshot)
            .unwrap()
            .contains("@example.invalid"));
        let snapshot = result.snapshot;
        assert_eq!(
            snapshot
                .quotas
                .iter()
                .map(|q| q.id.as_str())
                .collect::<Vec<_>>(),
            ["weekly", "spark", "creditLimit"]
        );
        assert_eq!(snapshot.quotas[0].period_seconds, 604800);
        assert_eq!(snapshot.quotas[0].used_percent, 40.0);
        assert_eq!(
            snapshot.quotas[0].resets_at.unwrap().timestamp(),
            1900000000
        );
        assert_eq!(snapshot.value_metrics.len(), 2);
        assert!(matches!(
            reading(&account, &json!({})),
            Err(CodexError::UnverifiedAccount)
        ));
        assert!(matches!(
            reading(&json!({"userId":" "}), &limits),
            Err(CodexError::UnverifiedAccount)
        ));
        assert!(matches!(
            reading(&account, &json!({"accountId":"work"})),
            Err(CodexError::InvalidResponse)
        ));
    }

    #[test]
    #[ignore = "requires an installed Codex CLI and a free loopback callback port"]
    fn installed_cli_cancels_without_opening_the_browser() {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::Builder::new()
            .prefix("login-")
            .rand_bytes(16)
            .tempdir_in(root.path())
            .unwrap();
        tauri::async_runtime::block_on(async {
            let (send, mut receive) = oneshot::channel();
            let result = sign_in(home.path(), &mut receive, false, |url, code| {
                assert!(code.is_none());
                assert!(trusted_url(url));
                send.send(()).unwrap();
                true
            })
            .await
            .unwrap();
            assert!(result.is_none());
            let mut server = Server::start(home.path()).await.unwrap();
            assert!(matches!(
                server.read().await,
                Err(CodexError::SessionExpired)
            ));
            server.stop().await;
            assert!(!home.path().join("auth.json").exists());
        });
    }
}
