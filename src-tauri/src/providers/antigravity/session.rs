//! Run the CLI against one private, disposable home. Only the CLI's session
//! file survives between reads, in the account's own keyring entry.
use std::{
    env, fs,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use tempfile::TempDir;
use tokio::sync::oneshot;
use zeroize::Zeroizing;

use super::{background_command, cli_path, output_with_timeout, ProviderError, ProviderErrorKind};

const TOKEN: &str = "antigravity-oauth-token";
const UNIFIED: &str = "antigravity-oauth-token-unified";
const MARKER: &str = "antigravity-oauth-token-unified-session";
const INSTALL: &str = "Install Antigravity CLI 1.6.1 or later to connect another account.";

pub(super) fn invalid() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::Authentication,
        "Check this Antigravity account and sign in again.",
    )
    .without_snapshot()
}

pub(super) fn identity(email: &str) -> Result<String, ProviderError> {
    let (name, domain) = email.split_once('@').ok_or_else(invalid)?;
    if email.len() > 254
        || name.is_empty()
        || domain.is_empty()
        || domain.contains('@')
        || email.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(invalid());
    }
    Ok(crate::hashing::sha256_hex(
        format!("antigravity\0{}", email.to_ascii_lowercase()).as_bytes(),
    ))
}

// Only deserialize the account label. The CLI owns the token format and rotation.
#[derive(serde::Deserialize)]
struct Label<'a> {
    id_token_email: &'a str,
}

pub(super) struct Session {
    pub identity: String,
    pub email: String,
    pub encoded: Zeroizing<String>,
}

impl Session {
    fn parse(encoded: Zeroizing<String>) -> Result<Self, ProviderError> {
        let (file, raw) = encoded.split_once('\n').ok_or_else(invalid)?;
        if !matches!(file, TOKEN | UNIFIED) {
            return Err(invalid());
        }
        let label: Label = serde_json::from_str(raw).map_err(|_| invalid())?;
        Ok(Self {
            identity: identity(label.id_token_email)?,
            email: label.id_token_email.into(),
            encoded,
        })
    }

    pub fn saved(value: &str, expected: &str) -> Result<Self, ProviderError> {
        let session = Self::parse(Zeroizing::new(value.into()))?;
        if session.identity != expected {
            return Err(invalid());
        }
        Ok(session)
    }

    pub fn read(home: &Path) -> Result<Self, ProviderError> {
        let dir = home.join(".gemini/antigravity-cli");
        let file = if dir.join(UNIFIED).exists() || dir.join(MARKER).exists() {
            UNIFIED
        } else {
            TOKEN
        };
        let path = dir.join(file);
        let meta = path.symlink_metadata().map_err(|_| invalid())?;
        if !meta.is_file() || meta.len() > 64 * 1024 {
            return Err(invalid());
        }
        let raw = Zeroizing::new(fs::read_to_string(path).map_err(|_| invalid())?);
        Self::parse(Zeroizing::new(format!("{file}\n{}", raw.trim())))
    }

    pub fn restore(&self, home: &Path) -> Result<(), ProviderError> {
        let (file, raw) = self.encoded.split_once('\n').ok_or_else(invalid)?;
        let dir = home.join(".gemini/antigravity-cli");
        fs::create_dir_all(&dir).map_err(|_| folder_error())?;
        use std::io::Write;
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options
            .open(dir.join(file))
            .and_then(|mut f| f.write_all(raw.as_bytes()))
            .map_err(|_| folder_error())?;
        if file == UNIFIED {
            fs::write(dir.join(MARKER), []).map_err(|_| folder_error())?;
        }
        Ok(())
    }
}

fn folder_error() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::LocalData,
        "Could not prepare a private Antigravity folder.",
    )
}

pub(super) fn temporary_home() -> Result<TempDir, ProviderError> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("openquota-agy-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    builder.tempdir().map_err(|_| folder_error())
}

fn isolated(exe: &Path, home: &Path) -> Command {
    let mut cmd = background_command(exe);
    cmd.env_clear().current_dir(home);
    // Keep system browser and networking support, exclude inherited API keys
    // and alternate CLI home, project and credential settings.
    for key in [
        "PATH",
        "SystemRoot",
        "WINDIR",
        "COMSPEC",
        "LANG",
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "DBUS_SESSION_BUS_ADDRESS",
        "XDG_RUNTIME_DIR",
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "NO_PROXY",
        "https_proxy",
        "http_proxy",
        "no_proxy",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
    ] {
        if let Some(value) = env::var_os(key) {
            cmd.env(key, value);
        }
    }
    for key in [
        "HOME",
        "USERPROFILE",
        "LOCALAPPDATA",
        "APPDATA",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        cmd.env(key, home);
    }
    cmd.env("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "true")
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true");
    cmd
}

pub(super) fn command(home: &Path) -> Result<Command, ProviderError> {
    let unavailable = || ProviderError::new(ProviderErrorKind::LocalData, INSTALL);
    let exe = cli_path().ok_or_else(unavailable)?;
    let output = output_with_timeout(
        isolated(&exe, home).arg("--version"),
        Duration::from_secs(5),
    )
    .map_err(|_| unavailable())?;
    let version = String::from_utf8_lossy(&output.stdout);
    let numbers = version
        .trim()
        .split('.')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| unavailable())?;
    if !output.status.success() || numbers.len() != 3 || numbers.as_slice() < [1, 6, 1].as_slice() {
        return Err(unavailable());
    }
    Ok(isolated(&exe, home))
}

pub(crate) async fn login(cancel: &mut oneshot::Receiver<()>) -> Result<Option<TempDir>, String> {
    let (home, mut cmd) = tauri::async_runtime::spawn_blocking(|| {
        let home = temporary_home()?;
        let cmd = command(home.path())?;
        Ok::<_, ProviderError>((home, cmd))
    })
    .await
    .map_err(|_| INSTALL)?
    .map_err(|e| e.to_string())?;
    cmd.arg("login");
    wait_for_login(home, cmd, cancel).await
}

async fn wait_for_login(
    home: TempDir,
    mut cmd: Command,
    cancel: &mut oneshot::Receiver<()>,
) -> Result<Option<TempDir>, String> {
    const FAILED: &str = "Antigravity sign-in failed. Check the CLI and try again.";
    if cancel.try_recv().is_ok() {
        return Ok(None);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = tokio::process::Command::from(cmd)
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| FAILED)?;
    let result = tokio::select! {
        biased;
        _ = cancel => Ok(None),
        status = child.wait() => {
            if status.is_ok_and(|s| s.success()) {
                return Ok(Some(home));
            }
            Err(FAILED.to_owned())
        },
        _ = tokio::time::sleep(Duration::from_secs(300)) => Err("Antigravity sign-in timed out. Try again.".into()),
    };
    let _ = child.kill().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_process_uses_a_private_home_and_cancellation_cleans_it_up() {
        let home = temporary_home().unwrap();
        let path = home.path().to_owned();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        }
        let mut cmd = isolated(
            Path::new(if cfg!(windows) {
                "powershell.exe"
            } else {
                "sleep"
            }),
            &path,
        );
        let env = cmd.get_envs().collect::<std::collections::HashMap<_, _>>();
        for name in ["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA"] {
            assert_eq!(env[std::ffi::OsStr::new(name)], Some(path.as_os_str()));
        }
        assert_eq!(
            env[std::ffi::OsStr::new("AGY_CLI_FORCE_FILE_TOKEN_STORAGE")],
            Some(std::ffi::OsStr::new("true"))
        );
        #[cfg(windows)]
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Start-Sleep -Seconds 15",
        ]);
        #[cfg(unix)]
        cmd.arg("15");
        tauri::async_runtime::block_on(async {
            let (tx, mut rx) = oneshot::channel();
            let wait = wait_for_login(home, cmd, &mut rx);
            tokio::pin!(wait);
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(100)) => {},
                _ = &mut wait => panic!("process exited before cancellation"),
            }
            tx.send(()).unwrap();
            assert!(wait.await.unwrap().is_none());
        });
        assert!(!path.exists());
    }
}
