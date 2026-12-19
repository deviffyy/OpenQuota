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

**Settings → Updates → Update Channel** defaults to **Stable**. Choose **Beta** to include
published beta builds in update checks. The Beta channel checks the project's GitHub release
list and uses the same signature verification as Stable. You can still check manually with
automatic checks turned off. Returning to Stable clears the current offer and waits for a
newer stable version. It won't downgrade an installed beta.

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
- **Language.** Choose English, Turkish or Simplified Chinese in **Settings → General → Language**
  for navigation and settings. English is the default. Account names and provider data stay unchanged.
- **Fast refresh.** Cached values appear immediately and providers refresh automatically in the
  background. Antigravity refreshes on demand.

OpenQuota runs locally and has no account, cloud backend, analytics, or usage telemetry of its own.

## Network proxy

OpenQuota can use an HTTP, HTTPS or SOCKS5 proxy for its own provider requests, model pricing
and update checks and downloads. Set `OPENQUOTA_PROXY` to a proxy URL, or create `proxy.json`
in the application data folder and restart OpenQuota.

```json
{ "enabled": true, "url": "socks5h://127.0.0.1:1080" }
```

| System  | Application data folder                                                                        |
| ------- | ---------------------------------------------------------------------------------------------- |
| Windows | `%APPDATA%\io.github.deviffyy.openquota`                                                       |
| macOS   | `~/Library/Application Support/io.github.deviffyy.openquota`                                   |
| Linux   | `$XDG_DATA_HOME/io.github.deviffyy.openquota` or `~/.local/share/io.github.deviffyy.openquota` |

The environment variable takes precedence. Use `off` to ignore the file, or set
`"enabled": false` in the file to restore normal networking. An invalid configuration pauses
these requests until you correct it and restart. Settings shows a warning without the address.
For authentication, prefer setting the URL through a secret manager. Keep credentials out of
shared files and logs. Use `socks5h://` to resolve domain names through the proxy.

Loopback connections stay local. External CLIs, browser sign-in and operating system services
use their own network settings.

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
