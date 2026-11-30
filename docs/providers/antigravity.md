# Antigravity

OpenQuota shows the shared Gemini and Claude quota pools reported by the official Antigravity
client running on your computer.

## What it tracks

| Metric        | Meaning                                             |
| ------------- | --------------------------------------------------- |
| Session       | Shared Gemini pool in the rolling 5-hour window     |
| Weekly        | Shared Gemini pool in the weekly window             |
| Claude        | Shared non-Gemini pool in the rolling 5-hour window |
| Claude Weekly | Shared non-Gemini pool in the weekly window         |

Only the pools available to the signed-in account are shown.

## How quota is read (compliance)

Antigravity's subscription quota has no public API. Reusing the account's Antigravity OAuth
credential from a third-party application — or calling Google's internal Cloud Code quota endpoints
(`cloudcode-pa.googleapis.com`, `retrieveUserQuotaSummary` / `fetchAvailableModels`) directly — is
not permitted under Antigravity's terms and can get the Google account flagged by anti-abuse
systems.

To stay compliant, OpenQuota does **not** read the OAuth token, does **not** refresh it, and makes
**no request to Google's backend**. Instead it reads quota state from the Connect-RPC endpoint that
the official Antigravity client (the IDE's language server, or the `agy` CLI) exposes on
`127.0.0.1` while it is running. The official client performs its own authenticated refresh;
OpenQuota only reads the result locally, so no credential leaves the machine.

Recent Antigravity builds (2.36+) no longer pass the CSRF token and ports on the language-server
command line. The client instead writes a `hub_<port>.json` state file per running language server
under `~/.gemini/antigravity/daemon/`, containing its loopback ports, version and CSRF token.
OpenQuota reads that local file to find the endpoint, then calls the localhost Connect-RPC
(`GetUserStatus` / `RetrieveUserQuotaSummary`). Older builds and the `agy` CLI that still expose
`--csrf_token` remain supported as a fallback. Set `OPENQUOTA_ANTIGRAVITY_DAEMON_DIR` to override
the state-file directory.

This means Antigravity quota is available while the official Antigravity client is running and
signed in. When it is not running, OpenQuota shows no Antigravity quota rather than risking your
account. No API key needs to be added to OpenQuota.

## Troubleshooting

- **Start Antigravity or run `agy`** — open the official client, complete sign-in there, then
  refresh OpenQuota.
- **Usage temporarily unavailable** — the client is running but did not report quota yet; wait
  briefly and refresh again.
