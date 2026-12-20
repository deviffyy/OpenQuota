# Antigravity

Install Antigravity CLI 1.5.22 or later and sign in through the CLI. Run `agy usage --json` once
in your terminal to check that your account reports quota. Enable Antigravity in Customize and
click Refresh in OpenQuota to read it.

The panel shows Gemini and Claude/GPT session and weekly windows, plus Argon Weekly when the
account reports it. An unused window can have no reset time. OpenQuota keeps the last reading
between manual refreshes. Launching the app or enabling the provider does not poll Google.

OpenQuota checks the official CLI install directory and your PATH on Windows, macOS and Linux.
If a refresh fails, run the command above to see the CLI's own sign-in or version message.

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

Refreshes are manual for every Antigravity card. When you have linked accounts, OpenQuota
checks the terminal's login with `agy login --status` when you refresh the default card.
If it matches a linked account, only the linked card shows its quota. If you switch accounts
during a refresh, refresh again to read the new account.
