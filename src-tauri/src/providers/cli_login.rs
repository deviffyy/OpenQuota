//! Browser sessions are independent from the user's CLI and editor logins.
use super::{antigravity, api_key::ApiKeyStore, devin, ProviderRefresh, UsageProvider};
use crate::{
    child_process::{background_command, output_with_timeout},
    storage::Storage,
};
use std::{
    env,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tempfile::TempDir;
use tokio::sync::oneshot;
use zeroize::Zeroizing;

pub(super) fn pkce() -> Result<(Zeroizing<String>, String), &'static str> {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use ring::rand::{SecureRandom, SystemRandom};
    use sha2::{Digest, Sha256};

    let mut bytes = Zeroizing::new([0u8; 32]);
    SystemRandom::new()
        .fill(bytes.as_mut())
        .map_err(|_| "Cannot start browser sign-in.")?;
    let verifier = Zeroizing::new(URL_SAFE_NO_PAD.encode(bytes.as_slice()));
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    Ok((verifier, challenge))
}

pub(super) fn sign_in_client() -> Result<reqwest::Client, &'static str> {
    let builder = reqwest::Client::builder();
    #[cfg(test)]
    let builder = builder.no_proxy();
    builder
        .user_agent(concat!("OpenQuota/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "Cannot start browser sign-in.")
}

pub(super) fn private_home() -> std::io::Result<TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("openquota-signin-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder.tempdir()
}

pub(super) fn isolated(exe: &Path, home: &Path) -> Command {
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

    cmd
}

// On Windows, a browser started by the CLI inherits its environment. Pointing
// AppData at the disposable login folder makes Brave create an empty profile.
// Keep HOME and USERPROFILE private, and only restore browser paths for login.
pub(super) fn use_browser_paths(cmd: &mut Command) {
    if !cfg!(windows) {
        return;
    }
    for key in ["LOCALAPPDATA", "APPDATA", "TEMP", "TMP", "TMPDIR"] {
        cmd.env_remove(key);
        if let Some(path) = env::var_os(key).filter(|path| Path::new(path).is_absolute()) {
            cmd.env(key, path);
        }
    }
}

// Keep HOME and XDG paths private for the CLI. Only the desktop opener
// launched by this login should see the user's browser profile.
#[cfg(unix)]
fn prepare_desktop_opener(cmd: &mut Command, home: &Path) -> std::io::Result<()> {
    use std::{fs, io::Write, os::unix::fs::OpenOptionsExt};

    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let bin = home.join(".openquota-bin");
    let launcher = bin.join(opener);
    fs::create_dir(&bin)?;
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o700)
        .open(&launcher)?
        .write_all(include_bytes!("cli_browser.sh"))?;
    // A noexec mount would silently skip our opener during PATH lookup.
    if !background_command(&launcher)
        .env_clear()
        .status()?
        .success()
    {
        return Err(std::io::Error::other("Desktop opener unavailable"));
    }

    let desktop = env::home_dir()
        .filter(|p| p.is_absolute())
        .ok_or_else(|| std::io::Error::other("Missing desktop home"))?;
    let path = env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<_> = env::split_paths(&path)
        .filter(|p| p.is_absolute())
        .collect();
    dirs.extend(["/usr/bin", "/bin"].map(PathBuf::from));
    cmd.env("OPENQUOTA_HOME", desktop)
        .env(
            "OPENQUOTA_PATH",
            env::join_paths(&dirs).map_err(std::io::Error::other)?,
        )
        .env("BROWSER", opener);
    dirs.insert(0, bin);
    cmd.env(
        "PATH",
        env::join_paths(dirs).map_err(std::io::Error::other)?,
    );
    for key in [
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "XDG_STATE_HOME",
        "TMPDIR",
    ] {
        if let Some(value) = env::var_os(key).filter(|p| Path::new(p).is_absolute()) {
            cmd.env(format!("OPENQUOTA_{key}"), value);
        }
    }
    for key in [
        "XDG_CURRENT_DESKTOP",
        "XDG_SESSION_TYPE",
        "XAUTHORITY",
        "CHROME_CONFIG_HOME",
        "CHROME_USER_DATA_DIR",
    ] {
        if let Some(value) = env::var_os(key) {
            cmd.env(key, value);
        }
    }
    Ok(())
}

// WinINet can create a junction that denies directory listing. Unlink just
// that junction before TempDir tries to enumerate the private login tree.
#[cfg(windows)]
fn unlink_cache_junction(home: &Path) {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    let mut path = home.to_owned();
    for name in [
        "AppData",
        "Local",
        "Microsoft",
        "Windows",
        "INetCache",
        "Content.IE5",
    ] {
        if !path
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && m.file_attributes() & REPARSE_POINT == 0)
        {
            return;
        }
        path.push(name);
    }
    if path
        .symlink_metadata()
        .is_ok_and(|m| m.file_attributes() & REPARSE_POINT != 0)
    {
        let _ = std::fs::remove_dir(path);
    }
}

pub(super) async fn wait_for_login(
    name: &str,
    home: TempDir,
    mut cmd: Command,
    cancel: &mut oneshot::Receiver<()>,
) -> Result<Option<TempDir>, String> {
    let failed = || format!("{name} sign-in failed. Check the CLI and try again.");
    if cancel.try_recv().is_ok() {
        return Ok(None);
    }
    #[cfg(unix)]
    prepare_desktop_opener(&mut cmd, home.path()).map_err(|_| {
        format!("Cannot launch the browser from the temporary folder. Choose another {name} sign-in method.")
    })?;
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = tokio::process::Command::from(cmd)
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| failed())?;
    let result = tokio::select! {
        biased;
        _ = cancel => Ok(false),
        status = child.wait() => match status {
            Ok(status) if status.success() => Ok(true),
            _ => Err(failed()),
        },
        _ = tokio::time::sleep(Duration::from_secs(300)) => Err(format!("{name} sign-in timed out. Try again.")),
    };
    if !matches!(result, Ok(true)) {
        let _ = child.kill().await;
    }
    #[cfg(windows)]
    unlink_cache_junction(home.path());
    Ok(result?.then_some(home))
}

pub(super) fn executable(name: &str) -> Option<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(windows)]
    if let Some(home) = env::var_os("USERPROFILE").filter(|_| name == "claude") {
        dirs.push(PathBuf::from(home).join(".local/bin"));
    }
    #[cfg(windows)]
    if let Some(data) = env::var_os("LOCALAPPDATA").filter(|_| name == "devin") {
        dirs.push(PathBuf::from(data).join("devin/cli/bin"));
    }
    #[cfg(unix)]
    {
        if let Some(home) = env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join(".local/bin"));
        }
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    }
    if name == "grok" {
        if let Some(home) = crate::provider_environment::value("GROK_HOME") {
            dirs.push(PathBuf::from(home).join("bin"));
        }
        if let Some(home) = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE")) {
            dirs.push(PathBuf::from(home).join(".grok/bin"));
        }
    }
    if let Some(paths) = env::var_os("PATH") {
        dirs.extend(env::split_paths(&paths));
    }
    dirs.into_iter()
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(format!("{name}{}", env::consts::EXE_SUFFIX)))
        .find(|exe| exe.is_file())
}

pub(crate) fn has_devin_cli() -> bool {
    executable("devin").is_some()
}

pub(super) fn devin_file(home: &Path) -> PathBuf {
    if cfg!(windows) {
        home.join("AppData/Roaming")
    } else {
        home.to_owned()
    }
    .join("devin/credentials.toml")
}

fn devin_command(exe: &Path, home: &Path) -> Result<Command, String> {
    let mut cmd = isolated(exe, home);
    cmd.env("XDG_DATA_HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("XDG_CACHE_HOME", home)
        .env("XDG_STATE_HOME", home)
        .env("NO_COLOR", "1");
    #[cfg(windows)]
    for folder in ["AppData/Roaming", "AppData/Local"] {
        std::fs::create_dir_all(home.join(folder))
            .map_err(|_| "Cannot prepare a private Devin folder.")?;
    }
    // The status check and login must see exactly the same known folders.
    use_browser_paths(&mut cmd);
    Ok(cmd)
}

// Windows known folders may ignore APPDATA. Verify the actual target before
// launching a login that could replace the active CLI account.
fn confirms_file(bytes: &[u8], expected: &Path) -> bool {
    String::from_utf8_lossy(bytes).lines().any(|line| {
        line.trim()
            .strip_prefix("Credentials path:")
            .is_some_and(|path| Path::new(path.trim()) == expected)
    })
}

fn verified_devin_command(exe: &Path, home: &Path) -> Result<Command, String> {
    const UNSAFE_PATH: &str =
        "Devin CLI did not confirm a separate login folder. Choose a credentials file instead.";
    let output = output_with_timeout(
        devin_command(exe, home)?.args(["auth", "status"]),
        Duration::from_secs(12),
    )
    .map_err(|_| UNSAFE_PATH)?;
    let expected = devin_file(home);
    if expected.exists()
        || ![&output.stdout, &output.stderr]
            .iter()
            .any(|bytes| confirms_file(bytes, &expected))
    {
        return Err(UNSAFE_PATH.into());
    }
    let mut cmd = devin_command(exe, home)?;
    cmd.args(["auth", "login"]);
    Ok(cmd)
}

fn grok_command(exe: &Path, home: &Path) -> Command {
    let mut cmd = isolated(exe, home);
    use_browser_paths(&mut cmd);
    cmd.env("GROK_HOME", home).args(["login", "--oauth"]);
    cmd
}

pub(crate) async fn login(
    family: &str,
    cancel: &mut oneshot::Receiver<()>,
) -> Result<Option<TempDir>, String> {
    match family {
        "antigravity" => antigravity::session::login(cancel).await,
        "grok" => {
            let exe = executable("grok")
                .ok_or("Install Grok CLI to sign in, or choose an existing folder.")?;
            let home = private_home().map_err(|_| "Cannot prepare a private Grok folder.")?;
            let cmd = grok_command(&exe, home.path());
            wait_for_login("Grok", home, cmd, cancel).await
        }
        "devin" => {
            let (home, cmd) = tauri::async_runtime::spawn_blocking(|| {
                let exe = executable("devin").ok_or(
                    "Install Devin CLI to sign in, or choose an existing credentials file.",
                )?;
                let home = private_home().map_err(|_| "Cannot prepare a private Devin folder.")?;
                let cmd = verified_devin_command(&exe, home.path())?;
                Ok::<_, String>((home, cmd))
            })
            .await
            .map_err(|_| "Could not start Devin CLI.")??;
            wait_for_login("Devin", home, cmd, cancel).await
        }
        _ => Err("Unknown sign-in provider.".into()),
    }
}

pub(crate) type Login = (Arc<dyn UsageProvider>, ProviderRefresh, Zeroizing<String>);

pub(crate) fn prepare(
    family: &str,
    db: &Arc<Storage>,
    pricing: &Arc<crate::pricing::PricingStore>,
    home: &Path,
    expected: Option<&str>,
) -> Result<Login, String> {
    match family {
        "antigravity" => {
            let (profile, reading, session) =
                antigravity::accounts::Profile::prepare(db, home, expected)?;
            Ok((Arc::new(profile), reading, session))
        }
        "grok" => super::grok::profiles::login(db.clone(), pricing.clone(), home, expected),
        "devin" => devin::accounts::Profile::prepare(db, &devin_file(home), expected),
        _ => Err("Unknown sign-in provider.".into()),
    }
}

pub(crate) fn change(
    id: &str,
    value: Option<&str>,
    commit: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    match super::provider_family(id) {
        "antigravity" => antigravity::accounts::Profile::change(id, value, commit),
        "grok" => super::grok::profiles::change(id, value, commit),
        "copilot" => super::copilot::session::change(id, value, commit),
        "cursor" => super::cursor::session::change(id, value, commit),
        "devin" => ApiKeyStore::new_with_sources(id, &[], &[]).change_with(value, commit),
        _ => Err("Unknown sign-in provider.".into()),
    }
}

#[cfg(all(test, windows))]
pub(super) fn assert_browser_paths(cmd: &Command, home: &Path) {
    let vars: std::collections::HashMap<_, _> = cmd.get_envs().collect();
    let value = |key: &str| vars.get(std::ffi::OsStr::new(key)).copied().flatten();
    for name in ["HOME", "USERPROFILE"] {
        assert_eq!(value(name), Some(home.as_os_str()));
    }
    for name in ["LOCALAPPDATA", "APPDATA", "TEMP", "TMP", "TMPDIR"] {
        let expected = env::var_os(name).filter(|path| Path::new(path).is_absolute());
        assert_eq!(value(name), expected.as_deref(), "{name}");
        assert_ne!(value(name), Some(home.as_os_str()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn desktop_opener_restores_the_profile_without_sharing_it_with_the_cli() {
        use std::{fs, os::unix::fs::PermissionsExt};

        let private = private_home().unwrap();
        let desktop = tempfile::tempdir().unwrap();
        let user = desktop.path().join("User's home");
        fs::create_dir(&user).unwrap();
        let opener = desktop.path().join(if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        });
        fs::write(
            &opener,
            r#"#!/bin/sh
            set -eu
            test "$HOME" = "$TEST_DESKTOP"
            test "$XDG_CONFIG_HOME" = "$HOME/custom config"
            test "$XDG_DATA_HOME" = "$HOME/.local/share"
            test -z "${BROWSER-}${GROK_HOME-}${CLAUDE_CONFIG_DIR-}${USERPROFILE-}"
            test "$#" = 1
            printf %s "$1" > "$HOME/received"
        "#,
        )
        .unwrap();
        fs::set_permissions(opener, fs::Permissions::from_mode(0o700)).unwrap();

        let url = "https://example.invalid/login?a=one&b=$HOME";
        let mut cmd = isolated(Path::new("/bin/sh"), private.path());
        prepare_desktop_opener(&mut cmd, private.path()).unwrap();
        cmd.env("OPENQUOTA_HOME", &user)
            .env("OPENQUOTA_PATH", desktop.path())
            .env("OPENQUOTA_XDG_CONFIG_HOME", user.join("custom config"))
            .env_remove("OPENQUOTA_XDG_DATA_HOME")
            .env("TEST_DESKTOP", &user)
            .env("GROK_HOME", private.path())
            .env("CLAUDE_CONFIG_DIR", private.path())
            .env("XDG_DATA_HOME", private.path())
            .args([
                "-c",
                r#"set -eu
                test "$HOME" = "$GROK_HOME"
                test "$XDG_DATA_HOME" = "$GROK_HOME"
                "$BROWSER" "$1"
                test "$HOME" = "$GROK_HOME"
                test "$HOME" = "$CLAUDE_CONFIG_DIR"
            "#,
                "login",
                url,
            ]);
        assert!(cmd.status().unwrap().success());
        assert_eq!(fs::read_to_string(user.join("received")).unwrap(), url);
    }

    #[cfg(windows)]
    #[test]
    fn windows_browser_cache_junction_does_not_block_login_cleanup() {
        let home = private_home().unwrap();
        let path = home.path().to_owned();
        let target = tempfile::tempdir().unwrap();
        let marker = target.path().join("keep");
        std::fs::write(&marker, b"untouched").unwrap();
        let mut cmd = background_command("powershell.exe");
        cmd.current_dir(&path)
            .env("TEST_TARGET", target.path())
            .args(["-NoProfile", "-NonInteractive", "-Command", r#"
                $ErrorActionPreference = 'Stop'
                $cache = New-Item -ItemType Directory -Path 'AppData/Local/Microsoft/Windows/INetCache' -Force
                $link = New-Item -ItemType Junction -Path (Join-Path $cache.FullName 'Content.IE5') -Target $env:TEST_TARGET
                icacls.exe $link.FullName /deny '*S-1-1-0:(RD)' /L
                exit $LASTEXITCODE
            "#]);
        let (_tx, mut rx) = oneshot::channel();
        let result = tauri::async_runtime::block_on(wait_for_login("Test", home, cmd, &mut rx));
        drop(result.unwrap().unwrap());
        assert_eq!(std::fs::read(marker).unwrap(), b"untouched");
        assert!(!path.exists());
    }

    #[cfg(windows)]
    #[test]
    fn browser_logins_do_not_redirect_browser_data_into_the_cli_home() {
        let home = private_home().unwrap();
        let home = home.path();
        let grok = grok_command(Path::new("grok"), home);
        assert_browser_paths(&grok, home);
        assert!(grok
            .get_envs()
            .any(|(key, value)| key == "GROK_HOME" && value == Some(home.as_os_str())));
        let devin = devin_command(Path::new("devin"), home).unwrap();
        assert_browser_paths(&devin, home);
    }

    #[test]
    fn devin_checks_the_exact_private_target_before_starting_login() {
        let home = private_home().unwrap();
        let cmd = devin_command(Path::new("devin"), home.path()).unwrap();
        let env: std::collections::HashMap<_, _> = cmd.get_envs().collect();
        let file = devin_file(home.path());
        assert_eq!(
            env[std::ffi::OsStr::new("XDG_DATA_HOME")],
            Some(home.path().as_os_str())
        );
        #[cfg(windows)]
        {
            assert!(home.path().join("AppData/Roaming").is_dir());
            assert!(home.path().join("AppData/Local").is_dir());
            assert_eq!(
                file,
                home.path().join("AppData/Roaming/devin/credentials.toml")
            );
        }
        let line = format!("  Credentials path: {}", file.display());
        assert!(confirms_file(line.as_bytes(), &file));
        assert!(!confirms_file(format!("{line}.old").as_bytes(), &file));
        assert!(!confirms_file(
            b"Credentials path: devin/credentials.toml",
            &file
        ));
        assert!(!confirms_file(b"Login failed", &file));
    }
    #[test]
    #[ignore = "requires a local Devin CLI binary, checks the path without signing in"]
    fn installed_devin_uses_the_private_credentials_path() {
        let exe = PathBuf::from(
            env::var_os("OPENQUOTA_TEST_DEVIN_CLI").expect("set OPENQUOTA_TEST_DEVIN_CLI"),
        );
        let home = private_home().unwrap();
        let cmd = verified_devin_command(&exe, home.path()).unwrap();
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["auth", "login"]);
    }
}
