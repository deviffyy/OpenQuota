//! Local, opt-in Claude Code status line. No application startup or network requests.
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use super::{accounts, mapper, ClaudeError};
use crate::models::QuotaWindow;

const FILE: &str = ".openquota-statusline.json";

#[derive(Deserialize)]
struct Input {
    rate_limits: Option<Limits>,
}

#[derive(Deserialize, Serialize, Default, PartialEq)]
struct Limits {
    five_hour: Option<Limit>,
    seven_day: Option<Limit>,
}

#[derive(Deserialize, Serialize, PartialEq)]
struct Limit {
    used_percentage: f64,
    resets_at: i64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Reading {
    identity: String,
    captured_at: DateTime<Utc>,
    limits: Limits,
}

pub(crate) fn setup_command(executable: &str, windows: bool) -> Option<String> {
    if executable.is_empty() || executable.contains(char::is_control) {
        return None;
    }
    if !windows {
        let path = executable.replace('\'', "'\\''");
        return Some(format!("'{path}' claude-statusline"));
    }
    // Claude Code can use either Git Bash or PowerShell. Both accept an
    // unquoted drive path with forward slashes when it contains no shell syntax.
    let path = executable
        .strip_prefix(r"\\?\")
        .unwrap_or(executable)
        .replace('\\', "/");
    if path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b":/_.-".contains(&b))
    {
        return Some(format!("{path} claude-statusline"));
    }
    // Avoid interpolating an install path in the outer shell.
    if path.contains(['$', '`', '"']) {
        return None;
    }
    let quoted = path.replace('\'', "''");
    Some(format!(
        r#"powershell.exe -NoProfile -NonInteractive -Command "& '{quoted}' claude-statusline""#
    ))
}

fn launch_command(path: &str, windows: bool) -> Option<String> {
    if path.is_empty() || path.chars().any(char::is_control) {
        return None;
    }
    if windows {
        // PowerShell treats typographic quotes as delimiters too.
        if path.contains(['‘', '’', '‚', '‛']) {
            return None;
        }
        let path = path
            .strip_prefix(r"\\?\UNC\")
            .map_or_else(
                || path.strip_prefix(r"\\?\").unwrap_or(path).to_owned(),
                |unc| format!(r"\\{unc}"),
            )
            .replace('\'', "''");
        Some(format!("& {{ $previous = $env:CLAUDE_CONFIG_DIR; try {{ $env:CLAUDE_CONFIG_DIR = '{path}'; claude }} finally {{ $env:CLAUDE_CONFIG_DIR = $previous }} }}"))
    } else {
        let path = path.replace('\'', "'\\''");
        Some(format!("CLAUDE_CONFIG_DIR='{path}' claude"))
    }
}

pub(crate) fn profile_command(root: &Path) -> Result<String, &'static str> {
    root.to_str()
        .filter(|_| root.is_absolute())
        .and_then(|path| launch_command(path, cfg!(windows)))
        .ok_or("Choose a folder with a path supported by your terminal.")
}

// A new profile should leave nothing behind if setup is cancelled before
// launch. Once a command has been requested it may be used outside OpenQuota.
pub(crate) enum ProfileSetup {
    Selected(PathBuf),
    Automatic {
        home: PathBuf,
        settings: String,
        folder: OnceLock<Result<PathBuf, &'static str>>,
    },
}

impl ProfileSetup {
    pub fn automatic(home: PathBuf, settings: String) -> Self {
        Self::Automatic {
            home,
            settings,
            folder: OnceLock::new(),
        }
    }

    pub fn launch_path(&self) -> Result<&Path, &'static str> {
        match self {
            Self::Selected(path) => Ok(path),
            Self::Automatic {
                home,
                settings,
                folder,
            } => folder
                .get_or_init(|| create_profile(home, settings))
                .as_deref()
                .map_err(|&error| error),
        }
    }

    pub fn prepared_path(&self) -> Option<&Path> {
        match self {
            Self::Selected(path) => Some(path),
            Self::Automatic { folder, .. } => folder.get()?.as_deref().ok(),
        }
    }
}

// Keep the CLI's files outside the application data directory. Removing a card
// or uninstalling OpenQuota must never remove a user's Claude Code sessions.
fn create_profile(home: &Path, settings: &str) -> Result<PathBuf, &'static str> {
    let (folder, path) = private_profile(home, settings)?;
    let _ = folder.keep();
    Ok(path)
}

pub(super) fn private_profile(
    home: &Path,
    settings: &str,
) -> Result<(tempfile::TempDir, PathBuf), &'static str> {
    const ERROR: &str =
        "Could not create a separate Claude Code profile. Choose an empty folder instead.";
    let root = home.join(".openquota").join("claude-profiles");
    fs::create_dir_all(&root).map_err(|_| ERROR)?;
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let folder = builder
        .prefix("profile-")
        .rand_bytes(12)
        .tempdir_in(root)
        .map_err(|_| ERROR)?;
    let path = folder.path().canonicalize().map_err(|_| ERROR)?;
    initialize(&path, settings)?;
    Ok((folder, path))
}

pub(crate) fn initialize(root: &Path, settings: &str) -> Result<String, &'static str> {
    let dir = root
        .canonicalize()
        .map_err(|_| "Cannot read that folder.")?;
    if accounts::is_default_directory(&dir) {
        return Err("Choose a separate folder for the new Claude Code login.");
    }
    let command = profile_command(root)?;
    if fs::read_dir(&dir)
        .map_err(|_| "Cannot read that folder.")?
        .next()
        .is_some()
    {
        return Err("Choose an empty folder. To connect an existing login, use the existing profile option.");
    }
    let error = "Could not create settings.json. Check the folder permissions.";
    let mut temp = tempfile::NamedTempFile::new_in(&dir).map_err(|_| error)?;
    temp.write_all(settings.as_bytes()).map_err(|_| error)?;
    temp.persist_noclobber(dir.join("settings.json"))
        .map_err(|_| error)?;
    Ok(command)
}

// Only the CLI status line can complete setup. A credentials file alone never
// authorizes network access or links a partially initialized profile.
pub(crate) async fn wait_for_report(
    setup: &ProfileSetup,
    cancel: &mut tokio::sync::oneshot::Receiver<()>,
) -> Result<bool, String> {
    let wait = async {
        loop {
            if let Some(root) = setup.prepared_path() {
                let dir = root.to_owned();
                let ready = tauri::async_runtime::spawn_blocking(move || {
                    if !dir.is_dir() {
                        return Err("The Claude Code folder is no longer available.");
                    }
                    Ok(enabled(&dir))
                })
                .await
                .map_err(|_| "Cannot check the Claude Code folder.")??;
                if ready {
                    return Ok(true);
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
    };
    tokio::select! {
        biased;
        _ = cancel => Ok(false),
        result = wait => result,
        _ = tokio::time::sleep(std::time::Duration::from_secs(600)) =>
            Err(if setup.prepared_path().is_some() {
                "Still waiting for Claude Code. Once the status line runs, choose the existing folder."
            } else {
                "Claude Code setup timed out. Start setup again."
            }.into()),
    }
}

#[cfg(windows)]
pub(crate) fn installed_cli() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .map(|home| home.join(".local/bin/claude.exe"))
        .filter(|exe| exe.is_absolute() && exe.is_file())
}

#[cfg(windows)]
pub(crate) fn open_new_profile(dir: &Path, settings: &str) -> Result<(), &'static str> {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x10;
    const ERROR: &str = "Could not open Claude Code. Copy the launch command instead.";
    let exe = installed_cli().ok_or(ERROR)?;
    // The user explicitly requested an interactive terminal. Never run a
    // shell command or an executable supplied by the webview.
    let file = dir.join("settings.json");
    if !file
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() == settings.len() as u64)
        || fs::read_to_string(file).as_deref().ok() != Some(settings)
        || accounts::is_default_directory(dir)
        || fs::read_dir(dir).map_err(|_| ERROR)?.count() != 1
    {
        return Err("Profile already in use. Copy the launch command to reopen it.");
    }
    std::process::Command::new(exe)
        .env("CLAUDE_CONFIG_DIR", dir)
        .current_dir(dir)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .map_err(|_| ERROR)?;
    Ok(())
}

pub(crate) fn run() -> bool {
    let Some(root) = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from) else {
        return false;
    };
    match capture(&root, io::stdin().lock(), Utc::now()) {
        Ok(text) => text.is_empty() || writeln!(io::stdout().lock(), "{text}").is_ok(),
        Err(_) => false,
    }
}

pub(super) fn enabled(root: &Path) -> bool {
    // An unreadable file must never cause a switch to credential-based refresh.
    !matches!(root.join(FILE).symlink_metadata(), Err(err) if err.kind() == io::ErrorKind::NotFound)
}

fn load(root: &Path, identity: &str, now: DateTime<Utc>) -> Result<Reading, ClaudeError> {
    let path = root.join(FILE);
    let metadata = path
        .symlink_metadata()
        .map_err(|_| ClaudeError::StatusLine)?;
    if !metadata.is_file() || metadata.len() > 4096 {
        return Err(ClaudeError::StatusLine);
    }
    let reading: Reading = serde_json::from_reader(
        fs::File::open(path)
            .map_err(|_| ClaudeError::StatusLine)?
            .take(4096),
    )
    .map_err(|_| ClaudeError::StatusLine)?;
    if reading.identity != identity || accounts::profile_identity(root).as_deref() != Some(identity)
    {
        return Err(ClaudeError::AccountChanged);
    }
    if reading.captured_at > now + Duration::seconds(5) {
        return Err(ClaudeError::StatusLine);
    }
    Ok(reading)
}

impl Limits {
    fn windows(
        &self,
        observed: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<Vec<QuotaWindow>, ClaudeError> {
        let mut windows = Vec::new();
        for (limit, id, label, seconds) in [
            (&self.five_hour, "session", "Session", 5 * 3600),
            (&self.seven_day, "weekly", "Weekly", 7 * 86400),
        ] {
            let Some(limit) = limit else {
                continue;
            };
            let reset =
                DateTime::from_timestamp(limit.resets_at, 0).ok_or(ClaudeError::StatusLine)?;
            if !(0.0..=100.0).contains(&limit.used_percentage)
                || reset > observed + Duration::seconds(seconds + 60)
            {
                return Err(ClaudeError::StatusLine);
            }
            if reset <= now {
                continue;
            }
            mapper::append_percent(
                &mut windows,
                id,
                label,
                Some(limit.used_percentage),
                Some(reset),
                seconds as u64,
            );
        }
        for window in &mut windows {
            window.source_note = Some("Last reported by Claude Code".into());
        }
        Ok(windows)
    }
}

pub(super) fn read(
    root: &Path,
    identity: &str,
    now: DateTime<Utc>,
) -> Result<(DateTime<Utc>, Vec<QuotaWindow>), ClaudeError> {
    let reading = load(root, identity, now)?;
    let windows = reading.limits.windows(reading.captured_at, now)?;
    Ok((reading.captured_at, windows))
}

pub(super) fn capture(
    root: &Path,
    input: impl Read,
    now: DateTime<Utc>,
) -> Result<String, ClaudeError> {
    const MAX: u64 = 1024 * 1024;
    if !root.is_absolute() {
        return Err(ClaudeError::StatusLine);
    }
    let identity = accounts::profile_identity(root).ok_or(ClaudeError::AccountChanged)?;
    let mut bytes = Vec::new();
    input
        .take(MAX + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ClaudeError::StatusLine)?;
    if bytes.len() > MAX as usize {
        return Err(ClaudeError::StatusLine);
    }
    let payload: Input = serde_json::from_slice(&bytes).map_err(|_| ClaudeError::StatusLine)?;
    let limits = payload.rate_limits.unwrap_or_default();
    let windows = limits.windows(now, now)?;
    let text = windows
        .iter()
        .map(|w| {
            let period = if w.id == "session" { "5h" } else { "7d" };
            format!("{period} {}%", w.used_percent)
        })
        .collect::<Vec<_>>()
        .join("  ");
    let exists = enabled(root);
    if exists {
        let saved = load(root, &identity, now)?;
        // The status line also runs on UI changes before new limits arrive.
        if windows.is_empty() || saved.limits == limits || saved.captured_at > now {
            return Ok(text);
        }
    }
    save(
        root,
        Reading {
            identity,
            captured_at: now,
            limits,
        },
        exists,
    )?;
    Ok(text)
}

// Bind an authenticated profile to its member and organization before the
// first status line. No quota window is available until Claude reports one.
pub(super) fn start_tracking(root: &Path, identity: String) -> Result<(), ClaudeError> {
    save(
        root,
        Reading {
            identity,
            captured_at: Utc::now(),
            limits: Limits::default(),
        },
        false,
    )
}

fn save(root: &Path, reading: Reading, exists: bool) -> Result<(), ClaudeError> {
    let mut tmp = tempfile::NamedTempFile::new_in(root).map_err(|_| ClaudeError::StatusLine)?;
    serde_json::to_writer(tmp.as_file_mut(), &reading).map_err(|_| ClaudeError::StatusLine)?;
    if accounts::profile_identity(root).as_deref() != Some(&reading.identity) {
        return Err(ClaudeError::AccountChanged);
    }
    let path = root.join(FILE);
    if exists {
        tmp.persist(path)
    } else {
        tmp.persist_noclobber(path)
    }
    .map_err(|_| ClaudeError::StatusLine)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    #[test]
    fn cancelling_before_launch_does_not_create_a_profile() {
        let home = tempdir().unwrap();
        let setup = ProfileSetup::automatic(home.path().to_owned(), "settings".into());
        let (cancel, mut stop) = tokio::sync::oneshot::channel();
        cancel.send(()).unwrap();
        assert!(!tauri::async_runtime::block_on(wait_for_report(&setup, &mut stop)).unwrap());
        assert!(setup.prepared_path().is_none());
        assert!(fs::read_dir(home.path()).unwrap().next().is_none());
    }

    #[test]
    fn launch_and_copy_share_one_resolved_folder_and_preserve_its_session() {
        let home = tempdir().unwrap();
        let setup = ProfileSetup::automatic(home.path().to_owned(), "settings".into());
        let first = setup.launch_path().unwrap().to_owned();
        let identity = login(&first, "work");
        assert_eq!(setup.launch_path().unwrap(), first);
        assert_eq!(
            setup.prepared_path().unwrap(),
            first.canonicalize().unwrap()
        );
        assert_eq!(fs::read_dir(first.parent().unwrap()).unwrap().count(), 1);
        let (cancel, mut stop) = tokio::sync::oneshot::channel();
        cancel.send(()).unwrap();
        assert!(!tauri::async_runtime::block_on(wait_for_report(&setup, &mut stop)).unwrap());
        drop(setup);
        assert_eq!(accounts::profile_identity(&first).unwrap(), identity);
        assert_eq!(
            fs::read_to_string(first.join("settings.json")).unwrap(),
            "settings"
        );
    }

    #[test]
    fn quick_setup_creates_independent_folders_and_preserves_existing_settings() {
        let home = tempdir().unwrap();
        let default = home.path().join(".claude");
        fs::create_dir(&default).unwrap();
        fs::write(default.join("settings.json"), "previous").unwrap();
        let work = create_profile(home.path(), "work").unwrap();
        let personal = create_profile(home.path(), "personal").unwrap();
        assert_ne!(work, personal);
        // The final account check compares the prepared path to the resolved folder.
        assert_eq!(work, work.canonicalize().unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(work.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        }
        assert_eq!(
            fs::read_to_string(work.join("settings.json")).unwrap(),
            "work"
        );
        assert_eq!(
            fs::read_to_string(personal.join("settings.json")).unwrap(),
            "personal"
        );
        assert_eq!(
            fs::read_to_string(default.join("settings.json")).unwrap(),
            "previous"
        );
        assert!(!enabled(&work));
    }

    fn login(path: &Path, org: &str) -> String {
        fs::write(path.join(".claude.json"), json!({
            "oauthAccount":{"accountUuid":"user","organizationUuid":org,"emailAddress":"private@example.invalid"}
        }).to_string()).unwrap();
        accounts::profile_identity(path).unwrap()
    }

    #[test]
    fn signed_in_profile_waits_for_real_limits_and_rejects_replaced_identity() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let identity = login(root, "work");
        start_tracking(root, identity.clone()).unwrap();
        let now = Utc::now();
        assert!(read(root, &identity, now).unwrap().1.is_empty());
        let input = json!({
            "rate_limits": {"five_hour": {"used_percentage": 35, "resets_at": now.timestamp() + 600}}
        });
        capture(root, input.to_string().as_bytes(), now).unwrap();
        assert!(start_tracking(root, identity.clone()).is_err());
        assert_eq!(read(root, &identity, now).unwrap().1[0].used_percent, 35.0);
        let other = login(root, "personal");
        assert!(read(root, &identity, now).is_err());
        assert!(read(root, &other, now).is_err());
    }

    #[test]
    fn new_profile_never_overwrites_existing_files_or_settings() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let settings = root.join("settings.json");
        let command = super::initialize(root, "original").unwrap();
        assert!(command.contains("CLAUDE_CONFIG_DIR"));
        assert!(super::initialize(root, "updated").is_err());
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), "original");
        std::fs::remove_file(settings).unwrap();
        std::fs::write(root.join(".claude.json"), "{}").unwrap();
        assert!(super::initialize(root, "updated").is_err());
        assert!(!root.join("settings.json").exists());
    }

    #[test]
    fn setup_waits_for_the_selected_status_line_and_respects_cancellation() {
        tauri::async_runtime::block_on(async {
            let dir = tempdir().unwrap();
            let other = tempdir().unwrap();
            let root = dir.path();
            initialize(root, "{}").unwrap();
            let identity = login(root, "work");
            login(other.path(), "personal");
            capture(other.path(), b"{}".as_slice(), Utc::now()).unwrap();
            fs::write(root.join(".credentials.json"), "unrelated").unwrap();
            let (cancel, mut stop) = tokio::sync::oneshot::channel();
            let setup = ProfileSetup::Selected(root.to_owned());
            let waiting = wait_for_report(&setup, &mut stop);
            tokio::pin!(waiting);
            assert!(
                tokio::time::timeout(std::time::Duration::from_millis(75), &mut waiting)
                    .await
                    .is_err()
            );
            cancel.send(()).unwrap();
            assert!(!waiting.await.unwrap());
            capture(root, b"{}".as_slice(), Utc::now()).unwrap();
            let (_cancel, mut stop) = tokio::sync::oneshot::channel();
            assert!(wait_for_report(&setup, &mut stop).await.unwrap());
            assert!(read(root, &identity, Utc::now()).unwrap().1.is_empty());
            assert_eq!(
                fs::read_to_string(root.join(".credentials.json")).unwrap(),
                "unrelated"
            );
        });
    }

    #[test]
    fn launch_command_quotes_the_selected_folder_and_scopes_the_environment() {
        let posix = super::launch_command("/home/a' b $USER", false).unwrap();
        assert_eq!(posix, r"CLAUDE_CONFIG_DIR='/home/a'\'' b $USER' claude");
        let ps = super::launch_command(r"C:\Work\O'Neil & $env", true).unwrap();
        assert!(ps.contains(r"'C:\Work\O''Neil & $env'"));
        assert!(ps.contains("finally { $env:CLAUDE_CONFIG_DIR = $previous }"));
        assert!(super::launch_command(r"\\?\UNC\server\share\profile", true)
            .unwrap()
            .contains(r"'\\server\share\profile'"));
        assert!(super::launch_command("/bad\npath", false).is_none());
        assert!(super::launch_command("C:/a’b", true).is_none());
    }

    #[test]
    fn setup_command_preserves_paths_without_evaluating_shell_syntax() {
        assert_eq!(
            setup_command(r"C:\Apps\OpenQuota.exe", true).unwrap(),
            "C:/Apps/OpenQuota.exe claude-statusline"
        );
        assert_eq!(
            setup_command(r"C:\Apps & Tools\O'Connor\openquota.exe", true).unwrap(),
            r#"powershell.exe -NoProfile -NonInteractive -Command "& 'C:/Apps & Tools/O''Connor/openquota.exe' claude-statusline""#
        );
        assert_eq!(
            setup_command("/Apps/O'Connor $home/app", false).unwrap(),
            r#"'/Apps/O'\''Connor $home/app' claude-statusline"#
        );
        assert!(setup_command("C:/Apps/$name", true).is_none());
        assert!(setup_command("C:/Apps/`name", true).is_none());
        assert!(setup_command("/Apps/\napp", false).is_none());
    }

    #[test]
    fn only_the_two_quota_windows_survive_the_read_and_expire_independently() {
        let home = tempdir().unwrap();
        let path = home.path();
        let key = login(path, "first");
        let now = Utc::now();
        let input = json!({
            "session_id":"private-id","transcript_path":"private-path","cwd":"private-work",
            "rate_limits":{
                "five_hour":{"used_percentage":0,"resets_at":now.timestamp()+30},
                "seven_day":{"used_percentage":41.5,"resets_at":now.timestamp()+86400},
                "spend_limit":{"used_usd":999}
            }
        });
        let output = capture(path, input.to_string().as_bytes(), now).unwrap();
        assert!(output.contains("5h") && output.contains("7d"));
        let saved = fs::read_to_string(path.join(FILE)).unwrap();
        for private in [
            "user",
            "private",
            "first",
            "session_id",
            "spend_limit",
            "transcript_path",
        ] {
            assert!(!saved.contains(private));
        }
        let (_, windows) = read(path, &key, now).unwrap();
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].id, "session");
        assert_eq!(windows[0].used_percent, 0.0);
        assert_eq!(windows[1].used_percent, 41.5);
        let (_, remaining) = read(path, &key, now + Duration::minutes(1)).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, "weekly");
        assert!(read(path, &key, now + Duration::days(2))
            .unwrap()
            .1
            .is_empty());
        assert!(read(path, &key, now - Duration::hours(1)).is_err());
    }

    #[test]
    fn missing_updates_preserve_a_reading_but_never_move_it_to_another_organization() {
        let home = tempdir().unwrap();
        let path = home.path();
        let key = login(path, "first");
        let now = Utc::now();
        let input = json!({"rate_limits":{"five_hour":{"used_percentage":35,"resets_at":now.timestamp()+60}}});
        capture(path, input.to_string().as_bytes(), now).unwrap();
        let saved = fs::read(path.join(FILE)).unwrap();
        capture(path, b"{}".as_slice(), now + Duration::seconds(1)).unwrap();
        capture(
            path,
            input.to_string().as_bytes(),
            now + Duration::seconds(2),
        )
        .unwrap();
        assert_eq!(fs::read(path.join(FILE)).unwrap(), saved);
        let other = login(path, "second");
        assert!(read(path, &key, now).is_err());
        assert!(read(path, &other, now).is_err());
        assert!(capture(path, input.to_string().as_bytes(), now).is_err());
        assert_eq!(fs::read(path.join(FILE)).unwrap(), saved);
    }

    #[test]
    fn rejects_invalid_data_and_leaves_unrelated_files_intact() {
        let home = tempdir().unwrap();
        let path = home.path();
        let now = Utc::now();
        assert!(capture(path, b"{}".as_slice(), now).is_err());
        login(path, "first");
        for percent in [-1, 101] {
            let input = json!({"rate_limits":{"five_hour":{"used_percentage":percent,"resets_at":now.timestamp()+60}}});
            assert!(capture(path, input.to_string().as_bytes(), now).is_err());
        }
        assert!(capture(path, b"{".as_slice(), now).is_err());
        assert!(capture(path, vec![b' '; 1024 * 1024 + 1].as_slice(), now).is_err());
        assert!(!path.join(FILE).exists());
        fs::write(path.join(FILE), "another file").unwrap();
        assert!(capture(path, b"{}".as_slice(), now).is_err());
        assert_eq!(fs::read_to_string(path.join(FILE)).unwrap(), "another file");
    }
}
