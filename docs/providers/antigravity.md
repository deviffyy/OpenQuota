# Antigravity

The default card uses the active login in Antigravity CLI 1.5.22 or later. Enable Antigravity
in Customize and click Refresh. If the CLI is on your PATH, run `agy usage --json` in a
terminal to check that your account reports quota.

The panel shows Gemini and Claude/GPT session and weekly windows, plus Argon Weekly when the
account reports it. An unused window can have no reset time. Enabled accounts refresh on
the same schedule as other providers. Disable a card to pause its automatic checks.

OpenQuota checks the standard installation directories and your PATH first. On macOS and
Linux it also checks mise shims. If those locations have no CLI, OpenQuota looks for the
VS Code extension's copy in `~/.gemini/bin` (`%USERPROFILE%\.gemini\bin` on Windows).
You can use that copy without changing PATH or installing a second CLI.

## Track another account

Use Antigravity CLI 1.6.1 or later. Open **Options → Accounts → + → Antigravity** and choose
**Sign in with Google**. Finish sign-in in your browser. OpenQuota checks the account's quota
before saving it. Use **Sign in again** on the card to reconnect the same Google account.

If the browser doesn't return to the app, cancel and choose **Use a sign-in code**. You can
reopen the same sign-in page or copy its link to another browser. Paste the code from that
page into OpenQuota and choose **Continue**. Keep both the link and the code private. OpenQuota
passes the code to the CLI process that started the sign-in. Cancelling closes that process.

Each linked account uses a separate system keyring entry. The CLI works in a temporary folder
for each sign-in and refresh. OpenQuota removes that folder when the operation ends. Removing
a card clears its saved session and leaves the terminal's login in place.

When you have linked accounts, OpenQuota
checks the terminal's login with `agy login --status` when you refresh the default card.
If it matches a linked account, only the linked card shows its quota. If you switch accounts
during a refresh, refresh again to read the new account.
