//! The CLI handles the device prompt and workspace selection. Both commands
//! run in the same disposable home, isolated from the user's CLI and daemon.
use std::{
    env,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    process::{Child, ChildStdout, Command},
    sync::oneshot,
    time::timeout,
};
use zeroize::{Zeroize, Zeroizing};

pub(super) const SERVER: &str = "https://opencode.ai/console";
const FAILED: &str = "OpenCode sign-in failed. Try again with the latest OpenCode CLI.";
const INVALID: &str = "OpenCode did not return a verified workspace. Sign in again.";

#[derive(Serialize, Deserialize)]
pub(crate) struct Session {
    pub access: String,
    pub refresh: String,
    pub expires: i64,
    pub user: String,
    pub org: String,
    pub label: Option<String>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.access.zeroize();
        self.refresh.zeroize();
    }
}

impl Session {
    pub fn identity(&self) -> String {
        crate::hashing::sha256_hex(format!("console\0{}\0{}", self.user, self.org).as_bytes())
    }

    pub fn encode(&self) -> Result<Zeroizing<String>, String> {
        serde_json::to_string(self)
            .map(Zeroizing::new)
            .map_err(|_| INVALID.into())
    }
}

#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "integrationID")]
    integration: String,
    value: Grant,
}

#[derive(Deserialize)]
struct Grant {
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "methodID")]
    method: String,
    access: String,
    refresh: String,
    expires: i64,
    metadata: Metadata,
}

#[derive(Deserialize)]
struct Metadata {
    server: String,
    #[serde(rename = "accountID")]
    user: String,
    #[serde(rename = "orgID")]
    org: String,
    #[serde(rename = "orgName")]
    name: Option<String>,
    email: Option<String>,
}

fn decode(bytes: &[u8], server: &str) -> Result<Session, String> {
    let [entry]: [Entry; 1] = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    let grant = entry.value;
    let meta = grant.metadata;
    let valid_id = |s: &str| {
        !s.is_empty() && s.len() <= 256 && !s.chars().any(|c| c.is_control() || c.is_whitespace())
    };
    if entry.integration != "opencode"
        || grant.kind != "oauth"
        || grant.method != "device"
        || meta.server != server
        || !valid_id(&meta.org)
        || !valid_id(&meta.user)
        || grant.access.trim().is_empty()
        || grant.refresh.trim().is_empty()
        || grant.expires <= chrono::Utc::now().timestamp_millis()
    {
        return Err(INVALID.into());
    }
    let label = meta
        .name
        .into_iter()
        .chain(meta.email)
        .map(|s| s.trim().to_string())
        .find(|s| {
            !s.is_empty()
                && s != &meta.org
                && s.chars().count() <= 120
                && !s.chars().any(char::is_control)
        });
    Ok(Session {
        access: grant.access,
        refresh: grant.refresh,
        expires: grant.expires,
        user: meta.user,
        org: meta.org,
        label,
    })
}

fn executable() -> Option<PathBuf> {
    let mut dirs: Vec<_> = env::split_paths(&env::var_os("PATH").unwrap_or_default()).collect();
    #[cfg(unix)]
    {
        if let Some(home) = env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join(".opencode/bin"));
        }
        dirs.extend(["/opt/homebrew/bin".into(), "/usr/local/bin".into()]);
    }
    #[cfg(windows)]
    if let Some(root) = env::var_os("APPDATA") {
        dirs.push(PathBuf::from(root).join("npm"));
    }
    for dir in dirs.into_iter().filter(|path| path.is_absolute()) {
        let file = dir.join(format!("opencode{}", env::consts::EXE_SUFFIX));
        if file.is_file() {
            return Some(file);
        }
        #[cfg(windows)]
        {
            let arch = if cfg!(target_arch = "aarch64") {
                "arm64"
            } else {
                "x64"
            };
            let modules = dir.join("node_modules");
            for root in [modules.join("opencode-ai/node_modules"), modules] {
                let file = root.join(format!("opencode-windows-{arch}/bin/opencode.exe"));
                if file.is_file() {
                    return Some(file);
                }
            }
        }
    }
    None
}

fn isolated(cli: &Path, home: &Path) -> Command {
    let mut cmd = crate::child_process::background_command(cli);
    cmd.env_clear()
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for name in [
        "SystemRoot",
        "WINDIR",
        "PATH",
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "NO_PROXY",
        "SSL_CERT_FILE",
    ] {
        if let Some(value) = env::var_os(name) {
            cmd.env(name, value);
        }
    }
    for name in ["HOME", "USERPROFILE", "TMP", "TEMP", "TMPDIR"] {
        cmd.env(name, home);
    }
    for name in [
        "APPDATA",
        "LOCALAPPDATA",
        "XDG_DATA_HOME",
        "XDG_CONFIG_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
    ] {
        cmd.env(name, home.join(name));
    }
    cmd.env("OPENCODE_DISABLE_AUTOUPDATE", "1")
        .env("OPENCODE_DISABLE_MODELS_FETCH", "1")
        .env("OPENCODE_DISABLE_PROJECT_CONFIG", "1")
        .env("OPENCODE_DISABLE_DEFAULT_PLUGINS", "1")
        .env("NO_COLOR", "1");
    let mut cmd = Command::from(cmd);
    cmd.kill_on_drop(true);
    cmd
}

fn trusted(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && u.host_str() == Some("opencode.ai")
            && u.username().is_empty()
            && u.password().is_none()
            && u.port().is_none()
    })
}

pub(crate) async fn sign_in(
    cancel: &mut oneshot::Receiver<()>,
    open: impl FnOnce(&str, &str) -> bool,
) -> Result<Option<Session>, String> {
    let cli =
        executable().ok_or("Install OpenCode CLI 2.6 or later to sign in, or use a Go API key.")?;
    let home = tempfile::Builder::new()
        .prefix("openquota-")
        .rand_bytes(16)
        .tempdir()
        .map_err(|_| "Could not create a private sign-in folder.")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700))
            .map_err(|_| "Could not secure the OpenCode sign-in folder.")?;
    }
    let result = login(&cli, home.path(), SERVER, cancel, open).await;
    close_home(home).await?;
    result
}

async fn close_home(home: tempfile::TempDir) -> Result<(), String> {
    // The Windows CLI can briefly retain a mapped library after its parent
    // exits. Only retry removal of the directory we just created.
    let path = home.path().to_owned();
    let mut result = home.close();
    for delay in [50, 150, 350, 750, 1500] {
        match &result {
            Ok(_) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(delay)).await;
                result = std::fs::remove_dir_all(&path);
            }
        }
    }
    result.map_err(|_| "Could not remove the temporary OpenCode sign-in folder.".into())
}

// On Windows the child must release its database handles before the temporary
// profile can be deleted. Wait for termination even on cancellation or timeout.
async fn run<T>(
    mut child: Child,
    cancel: &mut oneshot::Receiver<()>,
    limit: Duration,
    read: impl AsyncFnOnce(ChildStdout) -> Result<T, String>,
) -> Result<Option<T>, String> {
    let stdout = child.stdout.take().ok_or(FAILED)?;
    let result = tokio::select! {
        biased;
        _ = cancel => Ok(None),
        result = timeout(limit, async {
            let value = read(stdout).await?;
            if !child.wait().await.map_err(|_| FAILED)?.success() {
                return Err(FAILED.to_string());
            }
            Ok(Some(value))
        }) => result.unwrap_or_else(|_|Err("OpenCode sign-in timed out. Try again.".into())),
    };
    if !matches!(result, Ok(Some(_))) {
        let _ = child.kill().await;
    }
    result
}

async fn login(
    cli: &Path,
    home: &Path,
    server: &str,
    cancel: &mut oneshot::Receiver<()>,
    open: impl FnOnce(&str, &str) -> bool,
) -> Result<Option<Session>, String> {
    let child = isolated(cli, home)
        .args([
            "auth",
            "login",
            "opencode",
            "--method",
            "device",
            "--answer",
            &format!("server={server}"),
            "--standalone",
            "--log-level",
            "none",
        ])
        .spawn()
        .map_err(|_| FAILED)?;
    let completed = run(
        child,
        cancel,
        Duration::from_secs(300),
        async move |stdout| {
            let mut lines = BufReader::new(stdout).lines();
            let mut code = None;
            let mut prompt = Some(open);
            while let Some(line) = lines.next_line().await.map_err(|_| FAILED)? {
                if let Some((_, value)) = line.split_once("Enter code:") {
                    let value = value.trim();
                    if (4..=32).contains(&value.len())
                        && value
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    {
                        code = Some(value.to_string());
                    }
                }
                if let Some(url) = line.split_whitespace().find(|s| s.starts_with("https://")) {
                    let show = prompt.take().ok_or(FAILED)?;
                    let code = code.as_deref().ok_or(FAILED)?;
                    if !trusted(url) || !show(url, code) {
                        return Err("Could not open the OpenCode sign-in page.".into());
                    }
                }
            }
            if prompt.is_some() {
                return Err(FAILED.into());
            }
            Ok(())
        },
    )
    .await?;
    if completed.is_none() {
        return Ok(None);
    }
    let export = isolated(cli, home)
        .args([
            "auth",
            "export",
            "opencode",
            "--standalone",
            "--log-level",
            "none",
        ])
        .spawn()
        .map_err(|_| FAILED)?;
    run(export, cancel, Duration::from_secs(30), async |stdout| {
        let mut bytes = Zeroizing::new(Vec::new());
        stdout
            .take(65536)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| FAILED)?;
        decode(&bytes, server)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_open_the_console_in_the_browser() {
        assert!(trusted(
            "https://opencode.ai/console/device?user_code=TEST-CODE"
        ));
        for url in [
            "http://opencode.ai",
            "https://opencode.ai.example.invalid",
            "https://example.invalid@opencode.ai",
            "https://opencode.ai:8443",
            "file:///tmp/example",
        ] {
            assert!(!trusted(url));
        }
    }

    #[test]
    fn require_a_single_scoped_cli_grant_and_keep_names_out_of_the_identity() {
        let mut data = serde_json::json!([{"integrationID":"opencode","value":{
            "type":"oauth","methodID":"device","access":"fake","refresh":"test",
            "expires":chrono::Utc::now().timestamp_millis()+300_000,
            "metadata":{"server":SERVER,"orgID":"org1","orgName":"Studio","accountID":"user1"}
        }}]);
        let parse = |value: &serde_json::Value| decode(&serde_json::to_vec(value).unwrap(), SERVER);
        let first = parse(&data).unwrap();
        assert_eq!(first.label.as_deref(), Some("Studio"));
        let mut multiple = data.clone();
        multiple.as_array_mut().unwrap().push(data[0].clone());
        assert!(parse(&multiple).is_err());
        data[0]["value"]["metadata"]["orgName"] = "New name".into();
        assert_eq!(parse(&data).unwrap().identity(), first.identity());
        for field in ["accountID", "orgID"] {
            let mut changed = data.clone();
            changed[0]["value"]["metadata"][field] = "other".into();
            assert_ne!(parse(&changed).unwrap().identity(), first.identity());
            changed[0]["value"]["metadata"][field] = serde_json::Value::Null;
            assert!(parse(&changed).is_err());
        }
        data[0]["value"]["metadata"]["server"] = "https://other.invalid".into();
        assert!(parse(&data).is_err());
    }

    #[test]
    #[ignore = "needs OPENQUOTA_TEST_OPENCODE_CLI pointing to the native OpenCode CLI 2.6+"]
    fn isolated_cli_uses_the_selected_workspace_from_a_local_console() {
        let cli = PathBuf::from(env::var_os("OPENQUOTA_TEST_OPENCODE_CLI").unwrap());
        assert!(cli.is_absolute() && cli.is_file());
        let server = super::super::tests::mock_console(|path, _| match path {
            "/auth/device/code" => (
                200,
                r#"{"device_code":"fixture","user_code":"TEST-CODE","verification_uri_complete":"https://opencode.ai/console/device?user_code=TEST-CODE","expires_in":60,"interval":1}"#,
            ),
            "/auth/device/token" => (
                200,
                r#"{"access_token":"fake-access","refresh_token":"fake-refresh","expires_in":3600,"org_id":"org2"}"#,
            ),
            "/api/user" => (200, r#"{"id":"user1","email":"demo@example.invalid"}"#),
            "/api/orgs" => (
                200,
                r#"[{"id":"org1","name":"Other"},{"id":"org2","name":"Studio"}]"#,
            ),
            "/api/v2/config" => (200, "{}"),
            _ => (404, "{}"),
        });
        let home = tempfile::tempdir().unwrap();
        let result = tauri::async_runtime::block_on(async {
            let (_send, mut cancel) = oneshot::channel();
            timeout(
                Duration::from_secs(30),
                login(&cli, home.path(), &server, &mut cancel, |url, code| {
                    code == "TEST-CODE" && url.starts_with("https://opencode.ai/console/device")
                }),
            )
            .await
            .unwrap()
            .unwrap()
        });
        let result = result.unwrap();
        assert_eq!(result.user, "user1");
        assert_eq!(result.org, "org2");
        assert_eq!(result.label.as_deref(), Some("Studio"));
        tauri::async_runtime::block_on(close_home(home)).unwrap();
        let cancelled = tempfile::tempdir().unwrap();
        let (send, mut cancel) = oneshot::channel();
        let result = tauri::async_runtime::block_on(async {
            timeout(
                Duration::from_secs(20),
                login(&cli, cancelled.path(), &server, &mut cancel, |_, code| {
                    assert_eq!(code, "TEST-CODE");
                    send.send(()).unwrap();
                    true
                }),
            )
            .await
            .unwrap()
            .unwrap()
        });
        assert!(result.is_none());
        let path = cancelled.path().to_owned();
        tauri::async_runtime::block_on(close_home(cancelled)).unwrap();
        assert!(!path.exists());
    }
}
