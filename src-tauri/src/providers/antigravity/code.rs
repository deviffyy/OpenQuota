//! The CLI owns the Google authorization exchange. Only the login that printed
//! the URL receives the code, on stdin, without replacing the terminal login.
use std::{
    process::{Command, Stdio},
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    sync::oneshot,
};
use zeroize::Zeroizing;

const FAILED: &str = "Antigravity sign-in failed. Try signing in again.";
type Code = oneshot::Receiver<Zeroizing<String>>;

pub(crate) fn valid_code(code: &str) -> bool {
    !code.is_empty() && code.len() <= 8192 && code.bytes().all(|b| b.is_ascii_graphic())
}

fn valid_link(line: &str) -> bool {
    let Some((endpoint, _)) = line.split_once('?') else {
        return false;
    };
    if !matches!(
        endpoint,
        "https://accounts.google.com/o/oauth2/v2/auth"
            | "https://accounts.google.com/o/oauth2/auth"
    ) || !line.bytes().all(|b| b.is_ascii_graphic())
    {
        return false;
    }
    let Ok(url) = reqwest::Url::parse(line) else {
        return false;
    };
    let mut redirects = url.query_pairs().filter(|(key, _)| key == "redirect_uri");
    url.fragment().is_none()
        && redirects
            .next()
            .is_some_and(|(_, uri)| uri == "https://antigravity.google/oauth-callback")
        && redirects.next().is_none()
}

async fn read_link(out: impl AsyncRead + Unpin) -> Result<Zeroizing<String>, &'static str> {
    let mut lines = BufReader::new(out.take(32768));
    let mut line = Zeroizing::new(String::new());
    loop {
        line.clear();
        lines.read_line(&mut line).await.map_err(|_| FAILED)?;
        if !line.ends_with('\n') {
            return Err(FAILED);
        }
        if line.contains("/o/oauth2/") {
            return valid_link(line.trim()).then_some(line).ok_or(FAILED);
        }
    }
}

pub(crate) async fn login(
    cancel: &mut oneshot::Receiver<()>,
    prompt: impl FnOnce(&str) -> Option<Code>,
) -> Result<Option<TempDir>, String> {
    let (home, mut cmd) = super::session::login_command().await?;
    cmd.arg("--no-browser");
    run(home, cmd, cancel, prompt).await
}

async fn run(
    home: TempDir,
    mut cmd: Command,
    cancel: &mut oneshot::Receiver<()>,
    prompt: impl FnOnce(&str) -> Option<Code>,
) -> Result<Option<TempDir>, String> {
    if cancel.try_recv().is_ok() {
        return Ok(None);
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = tokio::process::Command::from(cmd)
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| FAILED)?;
    let mut input = child.stdin.take().ok_or(FAILED)?;
    let mut output = child.stdout.take().ok_or(FAILED)?;
    let sign_in = async {
        let url = read_link(&mut output).await?;
        let receive = prompt(url.trim()).ok_or(FAILED)?;
        let code = tokio::select! {
            biased;
            _ = child.wait() => return Err(FAILED),
            result = receive => result.map_err(|_| FAILED)?,
        };
        input.write_all(code.as_bytes()).await.map_err(|_| FAILED)?;
        input.write_all(b"\n").await.map_err(|_| FAILED)?;
        drop(input);
        if child.wait().await.is_ok_and(|exit| exit.success()) {
            Ok(())
        } else {
            Err(FAILED)
        }
    };
    let result = tokio::select! {
        biased;
        _ = cancel => Ok(None),
        result = sign_in => result.map(|_| Some(())),
        _ = tokio::time::sleep(Duration::from_secs(300)) => Err("Antigravity sign-in timed out. Try again."),
    };
    if result != Ok(Some(())) {
        let _ = child.kill().await;
    }
    Ok(result?.map(|_| home))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK: &str = "https://accounts.google.com/o/oauth2/v2/auth?redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback";

    #[test]
    fn accepts_only_complete_google_links_with_one_antigravity_callback() {
        assert!(valid_link(LINK));
        assert!(valid_link(&LINK.replace("/v2/", "/")));
        for link in [
            LINK.replace("https:", "http:"),
            LINK.replace("google.com", "google.com.example.org"),
            LINK.replace("accounts.", "user@accounts."),
            LINK.replace("v2/auth", "v2/forward"),
            LINK.replace("antigravity.google", "example.org"),
            format!("{LINK}&redirect_uri=https://example.org"),
            format!("{LINK}#fragment"),
        ] {
            assert!(!valid_link(&link));
        }
        tauri::async_runtime::block_on(async {
            for text in [LINK.to_string(), format!("{}\n{LINK}\n", "a".repeat(32768))] {
                assert!(read_link(text.as_bytes()).await.is_err());
            }
        });
    }

    #[test]
    fn requires_one_bounded_code() {
        assert!(valid_code("4/test_-code"));
        for code in [
            "",
            " ",
            "code two",
            "code\r\nnext",
            "code\0",
            &"a".repeat(8193),
        ] {
            assert!(!valid_code(code));
        }
    }

    fn fake_cli() -> Command {
        #[cfg(windows)]
        let (exe, args) = ("powershell.exe", vec!["-NoProfile", "-NonInteractive", "-Command",
            "[Console]::WriteLine($env:TEST_LINK); if ([Console]::ReadLine() -ne 'test-code') { exit 1 }"]);
        #[cfg(unix)]
        let (exe, args) = (
            "sh",
            vec![
                "-c",
                "echo \"$TEST_LINK\"; read -r code && test \"$code\" = test-code",
            ],
        );
        let mut cmd = crate::child_process::background_command(exe);
        cmd.args(args).env("TEST_LINK", LINK);
        cmd
    }

    #[test]
    fn cli_receives_the_code_on_stdin_and_its_exit_decides_success() {
        tauri::async_runtime::block_on(async {
            for value in ["test-code", "wrong"] {
                let (_cancel, mut rx) = oneshot::channel();
                let result = run(tempfile::tempdir().unwrap(), fake_cli(), &mut rx, |url| {
                    assert_eq!(url, LINK);
                    let (tx, code) = oneshot::channel();
                    tx.send(Zeroizing::new(value.to_string())).unwrap();
                    Some(code)
                })
                .await;
                assert_eq!(matches!(result, Ok(Some(_))), value == "test-code");
            }
        });
    }

    #[test]
    #[ignore = "requires Antigravity CLI 1.6.1 or later, cancels before opening the browser"]
    fn installed_cli_provides_a_google_link_without_opening_a_browser() {
        tauri::async_runtime::block_on(async {
            let (stop, mut rx) = oneshot::channel();
            let (_tx, code) = oneshot::channel();
            let attempt = login(&mut rx, |url| {
                assert!(valid_link(url));
                stop.send(()).unwrap();
                Some(code)
            });
            let result = tokio::time::timeout(Duration::from_secs(20), attempt)
                .await
                .unwrap();
            assert!(matches!(result, Ok(None)));
        });
    }

    #[test]
    fn cancel_while_waiting_for_code_closes_stdin_and_removes_the_private_home() {
        tauri::async_runtime::block_on(async {
            let home = tempfile::tempdir().unwrap();
            let path = home.path().to_owned();
            let (stop, mut rx) = oneshot::channel();
            let (tx, code) = oneshot::channel();
            let result = run(home, fake_cli(), &mut rx, |_| {
                stop.send(()).unwrap();
                Some(code)
            })
            .await;
            assert!(matches!(result, Ok(None)));
            assert!(tx.is_closed());
            assert!(!path.exists());
        });
    }
}
