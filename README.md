<p align="center">
  <img src="assets/openquota-icon.png" alt="OpenQuota logo" width="88">
</p>

<h1 align="center">OpenQuota</h1>

<p align="center">
  Track usage and limits across your AI coding tools.
</p>

<p align="center">
  <a href="https://github.com/deviffyy/OpenQuota/actions/workflows/ci.yml"><img src="https://github.com/deviffyy/OpenQuota/actions/workflows/ci.yml/badge.svg" alt="CI status"></a>
  <a href="https://github.com/deviffyy/OpenQuota/releases/latest"><img src="https://img.shields.io/github/v/release/deviffyy/OpenQuota" alt="Latest release"></a>
  <a href="https://github.com/deviffyy/OpenQuota/releases"><img src="https://img.shields.io/github/downloads/deviffyy/OpenQuota/total" alt="Total downloads"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT license"></a>
</p>

OpenQuota brings usage data from Claude Code, Codex, Cursor, Copilot, and other AI coding providers
into one compact panel. See session and weekly limits, reset times, token usage, and estimated
spend at a glance.

<p align="center">
  <img src="assets/openquota-demo.gif" alt="OpenQuota dashboard showing animated AI usage in light and dark themes" width="840">
</p>

## Download

| Platform | Available builds                           | Download                                                                      |
| -------- | ------------------------------------------ | ----------------------------------------------------------------------------- |
| Windows  | x64 and ARM64 installers                   | [Download for Windows](https://github.com/deviffyy/OpenQuota/releases/latest) |
| macOS    | Universal DMG for Apple Silicon and Intel  | [Download for macOS](https://github.com/deviffyy/OpenQuota/releases/latest)   |
| Linux    | x64 and ARM64 AppImage and Debian packages | [Download for Linux](https://github.com/deviffyy/OpenQuota/releases/latest)   |

Open the latest release and choose the file for your platform:

- **Windows:** `_x64-setup.exe` or `_arm64-setup.exe`
- **macOS:** `_universal.dmg` — requires macOS 11 or later
- **Linux:** `.AppImage` or `.deb`

Starting with 0.6.0, each release includes a `SHA256SUMS.txt` file for verifying downloads.
OpenQuota checks for updates automatically. Update payloads are cryptographically signed with the
project's updater key, independently from operating-system package signing.

When native signing is disabled (the current default), Windows installers are not
Authenticode-signed, while the macOS app uses an ad-hoc signature and is not Apple-notarized.
Windows SmartScreen or macOS Gatekeeper may therefore ask for confirmation. Download OpenQuota only
from this repository's official release page; on macOS, manual approval may be required in Privacy
& Security.

## Supported providers

- **[Claude Code](docs/providers/claude.md)** — multiple accounts, session and weekly limits,
  model-specific usage, token history, and estimated spend
- **[Codex](docs/providers/codex.md)** — multiple profiles, session and weekly limits, credits,
  token history, model breakdown, and estimated spend
- **[Cursor](docs/providers/cursor.md)** — total, Auto and API usage, credits, token history, and
  estimated spend
- **[Antigravity](docs/providers/antigravity.md)** — Gemini, Argon and Claude/GPT quotas from the CLI (manual refresh)
- **[Copilot](docs/providers/copilot.md)** — premium requests, extra usage, chat and completion
  quotas, plus organization billing
- **[Devin](docs/providers/devin.md)** — daily and weekly limits, reset times, and extra usage balance
- **[Grok](docs/providers/grok.md)** — weekly allowance, extra usage status, token history, and
  estimated spend
- **[OpenCode](docs/providers/opencode.md)** — multiple Go workspaces, session, weekly and monthly spend caps,
  plus local hosted usage history
- **[OpenRouter](docs/providers/openrouter.md)** — credit balance and daily, weekly and monthly spend
  (API key)
- **[Z.ai](docs/providers/zai.md)** — GLM Coding Plan session, weekly, and web-search quotas (API key)
- **[Kimi](docs/providers/kimi.md)** — Kimi Code session and weekly quotas (API key)
- **[MiniMax](docs/providers/minimax.md)** — Token Plan session and weekly quotas (API key)

Most providers use credentials already available on your computer. OpenRouter, Z.ai, Kimi, and
MiniMax require API keys, which you can add in Customize; OpenQuota stores them securely in your
operating system's credential store. Codex subscription limits require a ChatGPT login and are not
available in API-key-only sessions.

## Features

- **Tray or floating dashboard.** View quotas in a compact popup, or keep the panel open and move it
  around your desktop.
- **Pinned metrics.** Keep important values visible in the tray or macOS menu bar.
- **Used or left.** Display how much quota you have consumed or how much remains.
- **Usage history.** Review today, yesterday, and the last 30 days of token usage and estimated
  spend.
- **Pacing alerts.** See whether your current usage is likely to last until the next reset.
- **Custom layouts.** Reorder providers and metrics, hide rows, and choose what stays visible.
- **Desktop integration.** Launch at login, use a global shortcut, and follow the system theme.
- **Fast refresh.** Cached values appear immediately and providers refresh automatically in the
  background. Antigravity refreshes on demand.

OpenQuota runs locally and has no account, cloud backend, analytics, or usage telemetry of its own.

## Multiple accounts

Open **Options → Accounts** to manage [Codex profiles](docs/providers/codex.md),
[Claude Code accounts](docs/providers/claude.md), [Cursor profiles](docs/providers/cursor.md#track-another-account),
[Antigravity accounts](docs/providers/antigravity.md#track-another-account),
[OpenCode workspaces](docs/providers/opencode.md),
[Copilot logins](docs/providers/copilot.md), [Devin accounts](docs/providers/devin.md)
and [Grok profiles](docs/providers/grok.md#track-another-account).
For Devin or Grok, sign in through the provider's CLI in your browser or link an existing
profile. Browser sign-in keeps your current terminal account active.
Existing logins are still detected automatically. Select the provider icon beside a group
of accounts to refresh that group, manage accounts or combine Codex or Claude limits.
Select a combined limit to compare readings, or expand the card to inspect each account.
Drag the handle beside a limit or focus it and press **Alt/Option + ↑/↓** to reorder the
group. Individual account cards keep their own order.
Right-click a combined limit to star or hide it across the active accounts in that group.
Each account keeps its two-star limit. Hiding a reading leaves its star in place.

Select **+** in **Accounts**, then choose OpenRouter, Z.ai, Kimi or MiniMax to track another
key. Enter the key, give the account an optional name and select **Connect**.
OpenQuota checks usage before
saving the key in a separate entry in your system keyring. The default card still uses your
existing settings in **Customize**, configuration file or environment.

Turn off **Enabled** on an account to pause refreshes and hide it from the dashboard and
tray. Its connection, name and pinned metrics are kept for when you turn it back on.

In macOS menu bar text mode, separate pins for the same provider show initials from
the names you set. When initials are hidden or ambiguous, **D** marks the default login
and numbers identify the other accounts.

Open a saved card in **Accounts** to name it, replace its key or remove it. Replacing a key
keeps the card's layout and pins. Removing the card deletes its local keyring entry.
If your default source starts using that same key, only the saved card shows its usage.
Different keys can share a subscription or balance. Review each card separately.
Rate limits apply independently to each key and endpoint.

## Development

Requirements:

- Node.js 22 or later
- pnpm 11.11.0
- Stable Rust toolchain
- [Tauri 2 platform prerequisites](https://v2.tauri.app/start/prerequisites/)

Install dependencies and start the development app:

```sh
corepack pnpm install --frozen-lockfile
corepack pnpm tauri dev
```

Run the complete quality checks:

```sh
corepack pnpm verify
```

Build an installer for the current platform:

```sh
corepack pnpm build:installer             # Windows
corepack pnpm build:linux                 # Linux
corepack pnpm tauri build --bundles dmg   # macOS
```

Maintainers can review updater and optional native-signing requirements in
[docs/releasing.md](docs/releasing.md).

## Contributing

Issues and pull requests are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) before contributing,
and report security problems privately as described in [SECURITY.md](SECURITY.md).

## Acknowledgements

OpenQuota was inspired by [OpenUsage](https://github.com/robinebers/openusage) and developed as a
cross-platform alternative for Windows, Linux, and macOS.

## License

[MIT](LICENSE)
