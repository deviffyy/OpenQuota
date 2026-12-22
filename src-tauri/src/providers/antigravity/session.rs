//! Run the CLI against one private, disposable home. Only the CLI's session
//! file survives between reads, in the account's own keyring entry.
use std::{fs, path::Path, process::Command, time::Duration};
use tempfile::TempDir;
use tokio::sync::oneshot;
use zeroize::Zeroizing;

use super::{cli_path, output_with_timeout, ProviderError, ProviderErrorKind};
use crate::providers::cli_login::{self, wait_for_login};

const TOKEN: &str = "antigravity-oauth-token";
const UNIFIED: &str = "antigravity-oauth-token-unified";
const MARKER: &str = "antigravity-oauth-token-unified-session";
const VERSION_CHECK: &str = "Could not verify the Antigravity CLI version. Check agy --version.";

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
    cli_login::private_home().map_err(|_| folder_error())
}

fn isolated(exe: &Path, home: &Path) -> Command {
    let mut cmd = cli_login::isolated(exe, home);
    cmd.env("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "true")
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true");
    cmd
}

pub(super) fn command(home: &Path) -> Result<Command, ProviderError> {
    let exe = cli_path()?;
    let output = output_with_timeout(
        isolated(&exe, home).arg("--version"),
        Duration::from_secs(5),
    )
    .map_err(|_| {
        ProviderError::new(
            ProviderErrorKind::LocalData,
            "Could not run Antigravity CLI. Check its installation and permissions.",
        )
    })?;
    if !output.status.success() {
        return Err(ProviderError::new(
            ProviderErrorKind::LocalData,
            VERSION_CHECK,
        ));
    }
    check_version(&output.stdout)?;
    Ok(isolated(&exe, home))
}

fn check_version(stdout: &[u8]) -> Result<(), ProviderError> {
    let unreadable = || ProviderError::new(ProviderErrorKind::LocalData, VERSION_CHECK);
    let version = std::str::from_utf8(stdout)
        .map_err(|_| unreadable())?
        .trim();
    let numbers = version
        .split('.')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| unreadable())?;
    let [major, minor, patch] = numbers.as_slice() else {
        return Err(unreadable());
    };
    if numbers.as_slice() < [1, 6, 1].as_slice() {
        return Err(ProviderError::new(
            ProviderErrorKind::LocalData,
            format!("Update Antigravity CLI from {major}.{minor}.{patch} to 1.6.1 or later."),
        ));
    }
    Ok(())
}

pub(super) async fn login_command() -> Result<(TempDir, Command), String> {
    let (home, mut cmd) = tauri::async_runtime::spawn_blocking(|| {
        let home = temporary_home()?;
        let cmd = command(home.path())?;
        Ok::<_, ProviderError>((home, cmd))
    })
    .await
    .map_err(|_| "Could not prepare Antigravity sign-in. Try again.")?
    .map_err(|e| e.to_string())?;
    cmd.arg("login");
    Ok((home, cmd))
}

pub(crate) async fn login(cancel: &mut oneshot::Receiver<()>) -> Result<Option<TempDir>, String> {
    let (home, mut cmd) = login_command().await?;
    cli_login::use_browser_paths(&mut cmd);
    wait_for_login("Antigravity", home, cmd, cancel).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn additional_accounts_distinguish_old_and_unreadable_cli_versions() {
        for version in ["1.6.1\r\n", "1.10.0", "2.0.0"] {
            check_version(version.as_bytes()).unwrap();
        }
        let old = check_version(b"1.5.22").unwrap_err().to_string();
        assert!(old.contains("1.5.22") && old.contains("1.6.1"));
        for bad in ["", "1.6", "1.6.1.0", "sensitive diagnostic text"] {
            assert_eq!(
                check_version(bad.as_bytes()).unwrap_err().to_string(),
                VERSION_CHECK
            );
        }
    }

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
        cli_login::use_browser_paths(&mut cmd);
        #[cfg(windows)]
        cli_login::assert_browser_paths(&cmd, &path);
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
            let wait = wait_for_login("Antigravity", home, cmd, &mut rx);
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
