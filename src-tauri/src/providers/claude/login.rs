//! Claude Code owns the browser callback and the session. OpenQuota only
//! consumes the CLI's login status, account identity and status line.
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use serde::Deserialize;
use tempfile::TempDir;
use tokio::sync::oneshot;

use super::{accounts, statusline};
use crate::providers::cli_login;

const CHECK: &str = "Could not verify a separate profile. Update Claude Code to 2.1.268 or later, or use manual setup.";
const LOGIN: &str = "Claude Code did not confirm a Claude.ai login for this profile.";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    config_directory: PathBuf,
    logged_in: bool,
    auth_method: String,
}

fn command(exe: &Path, home: &Path, profile: &Path) -> Command {
    let mut cmd = cli_login::isolated(exe, home);
    cli_login::use_browser_paths(&mut cmd);
    cmd.env("CLAUDE_CONFIG_DIR", profile);
    cmd
}

async fn signed_in(mut cmd: Command, profile: &Path) -> Result<bool, &'static str> {
    cmd.args(["auth", "status", "--json"])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    // The CLI exits with 1 for a signed-out profile and still returns JSON.
    let output = tokio::time::timeout(
        Duration::from_secs(15),
        tokio::process::Command::from(cmd)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| CHECK)?
    .map_err(|_| CHECK)?;
    check_status(&output.stdout, output.status.code(), profile)
}

fn check_status(json: &[u8], code: Option<i32>, profile: &Path) -> Result<bool, &'static str> {
    let status: Status = serde_json::from_slice(json).map_err(|_| CHECK)?;
    if !status.config_directory.is_absolute()
        || status.config_directory.canonicalize().ok().as_deref() != Some(profile)
    {
        return Err(CHECK);
    }
    match (status.logged_in, status.auth_method.as_str(), code) {
        (false, "none", Some(1)) => Ok(false),
        (true, "claude.ai", Some(0)) => Ok(true),
        _ => Err(LOGIN),
    }
}

pub(crate) struct SignedInProfile {
    pub folder: TempDir,
    pub path: PathBuf,
    pub identity: String,
}

pub(crate) async fn sign_in(
    home: &Path,
    settings: &str,
    cancel: &mut oneshot::Receiver<()>,
) -> Result<Option<SignedInProfile>, String> {
    let exe = cli_login::executable("claude")
        .ok_or("Install Claude Code to sign in, or use manual setup.")?;
    sign_in_with(&exe, home, settings, cancel).await
}

async fn sign_in_with(
    exe: &Path,
    home: &Path,
    settings: &str,
    cancel: &mut oneshot::Receiver<()>,
) -> Result<Option<SignedInProfile>, String> {
    let scratch = cli_login::private_home().map_err(|_| CHECK)?;
    let (folder, path) = statusline::private_profile(home, settings)?;
    let before = tokio::select! {
        biased;
        _ = &mut *cancel => return Ok(None),
        result = signed_in(command(exe, scratch.path(), &path), &path) => result?,
    };
    if before {
        return Err(CHECK.into());
    }
    let mut cmd = command(exe, scratch.path(), &path);
    cmd.args(["auth", "login", "--claudeai"]);
    let Some(scratch) = cli_login::wait_for_login("Claude Code", scratch, cmd, cancel).await?
    else {
        return Ok(None);
    };
    let after = tokio::select! {
        biased;
        _ = &mut *cancel => return Ok(None),
        result = signed_in(command(exe, scratch.path(), &path), &path) => result?,
    };
    if !after {
        return Err(LOGIN.into());
    }
    let identity = accounts::profile_identity(&path).ok_or(LOGIN)?;
    statusline::start_tracking(&path, identity.clone()).map_err(|e| e.to_string())?;
    Ok(Some(SignedInProfile {
        folder,
        path,
        identity,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn requires_the_expected_directory_exit_code_and_login_method() {
        let home = tempdir().unwrap();
        let other = tempdir().unwrap();
        let profile = home.path().canonicalize().unwrap();
        let check = |dir: &Path, logged_in: bool, method: &str, code| {
            let data = serde_json::json!({
                "configDirectory": dir, "loggedIn": logged_in, "authMethod": method,
            });
            check_status(data.to_string().as_bytes(), Some(code), &profile)
        };
        assert_eq!(check(home.path(), false, "none", 1), Ok(false));
        assert_eq!(check(home.path(), true, "claude.ai", 0), Ok(true));
        assert!(check(other.path(), false, "none", 1).is_err());
        assert!(check(other.path(), true, "claude.ai", 0).is_err());
        assert!(check(home.path(), true, "claude.ai", 1).is_err());
        assert!(check(home.path(), true, "api_key", 0).is_err());
        assert!(check_status(
            br#"{"loggedIn":false,"authMethod":"none"}"#,
            Some(1),
            &profile
        )
        .is_err());
    }

    #[test]
    fn cancellation_discards_the_unlinked_profile() {
        let home = tempdir().unwrap();
        let (cancel, mut stop) = oneshot::channel();
        cancel.send(()).unwrap();
        let result = tauri::async_runtime::block_on(sign_in_with(
            Path::new("unused"),
            home.path(),
            "{}",
            &mut stop,
        ));
        assert!(result.unwrap().is_none());
        assert_eq!(
            fs::read_dir(home.path().join(".openquota/claude-profiles"))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    #[ignore = "requires Claude Code 2.1.268 or later, only checks an empty profile"]
    fn installed_claude_confirms_the_isolated_profile() {
        let home = tempdir().unwrap();
        let exe = cli_login::executable("claude").unwrap();
        let scratch = cli_login::private_home().unwrap();
        let (_folder, path) = statusline::private_profile(home.path(), "{}").unwrap();
        let cmd = command(&exe, scratch.path(), &path);
        #[cfg(windows)]
        cli_login::assert_browser_paths(&cmd, scratch.path());
        assert_eq!(
            tauri::async_runtime::block_on(signed_in(cmd, &path)),
            Ok(false)
        );
        assert!(!statusline::enabled(&path));
    }
}
