# OpenCode

OpenQuota combines OpenCode Go quota information with usage recorded by local OpenCode sessions.

## What it tracks

| Metric                           | Meaning                                           |
| -------------------------------- | ------------------------------------------------- |
| Session                          | OpenCode Go rolling-window usage                  |
| Weekly                           | OpenCode Go weekly usage                           |
| Monthly                          | OpenCode Go monthly usage                          |
| Today / Yesterday / Last 30 Days | Local hosted usage and spend recorded by OpenCode |
| Usage Trend                      | Recent local usage over time                      |

Go quota rows appear when a compatible OpenCode Go login is available. Local history can still be
shown when OpenCode has been used without that plan.

The Go meters come from OpenCode's account usage endpoint, so they include usage from all devices
and reflect the limits enforced by OpenCode. Local usage history remains separate and is read from
the OpenCode data directory.

## Sign-in and local data

For OpenCode v2, set `OPENCODE_GO_API_KEY` to a Go workspace API key in the environment used to
launch OpenQuota. Older installations can continue using the Go key in their OpenCode auth file.
The key is used for the account-wide Go meters.

Local history works independently of sign-in. OpenQuota reads both generations of the OpenCode
message database and counts migrated messages once. It respects `OPENCODE_DATA_DIR`,
`XDG_DATA_HOME` and the CLI's `OPENCODE_DB` override.

## Multiple workspaces

Open **Options → Accounts → Add account → OpenCode Go** and enter a Go API key for the
workspace. OpenQuota checks the key against the usage endpoint before saving it in the system
keyring. Choose a name to distinguish it from your other workspaces.

Use one key per workspace. The same key cannot be added twice. The quota response does not
identify the workspace, so two different keys for one workspace can show the same limits.
If the CLI starts using a saved key, only the saved workspace shows that quota.

To rotate a key, open its workspace in **Options → Accounts** and choose **Replace Go key…**.
OpenQuota checks the new key before replacing the old one. The workspace keeps its name, order
and pins. You can also restore a missing keyring entry here. Your CLI files and environment
variables stay in place. Use a key from the same workspace because the Go endpoint cannot
verify that the new key belongs to it.

Each workspace has separate quota readings. When the automatic connection is enabled, **Usage
Trend** and the daily and 30-day readings appear once below the workspaces. **Total Spend**
counts the local OpenCode database once.

## Troubleshooting

- **OpenCode was not detected** — sign in to OpenCode Go or complete a local OpenCode session.
- **Login data could not be read** — sign in to OpenCode Go again.
- **Data directory could not be read** — check the configured data directory and its permissions.
- **Local usage unavailable** — check that the OpenCode data directory and database are readable,
  then refresh.
