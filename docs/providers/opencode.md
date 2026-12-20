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

Open **Options → Accounts → Add account → OpenCode Go**. Each workspace can use either a
Console sign-in or a Go API key. OpenQuota checks the quota before saving the connection in the
system keyring. Choose a name to distinguish it from your other workspaces.

### Sign in with OpenCode

Choose **Sign in with OpenCode**. Confirm the device code in your browser and select the
workspace. You can copy the code or reopen the link while sign-in is in progress. OpenQuota
connects directly to Console and checks that the selected workspace belongs to the signed-in
member. No CLI installation is required. Your existing CLI session and active workspace stay
in place.

OpenQuota uses the selected workspace for both the Go quota and plan. The quota can still appear
if the plan is unavailable. OpenQuota checks the plan once an hour per workspace while
refreshing quotas at the usual interval. Use **Sign in again** on the card to reconnect
the same member and workspace. To track another workspace, use **Add account**. Removing
a card deletes its local session from the keyring.

Expand a saved workspace and choose **Go dashboard** to open its Go page in your browser.
OpenQuota uses the selected workspace ID or looks it up with the saved key when you click.
You may need to sign in to the matching account in your browser. Your CLI selection stays
unchanged.

### Use a Go API key

Use one key per workspace. You can name the workspace when you enter its key.
The same key cannot be added twice. The quota response does not
identify the workspace, so two different keys for one workspace can show the same limits.
If the CLI starts using a saved key, only the saved workspace shows that quota.

To rotate a key, open its workspace in **Options → Accounts** and choose **Replace Go key…**.
OpenQuota checks the new key before replacing the old one. The workspace keeps its name, order
and pins. You can also restore a missing keyring entry here. Your CLI files and environment
variables stay in place. Use a key from the same workspace because the Go endpoint cannot
verify that the new key belongs to it.

To keep a key-based card and use Console instead, choose **Replace Go key… → Switch to
OpenCode sign-in**. Select the same workspace in the browser. OpenQuota checks the saved key's
workspace with the [Console management API](https://opencode.ai/docs/console/api/management/).
The key stays in place until the workspace matches and the new connection returns a valid quota.
If the old key has expired, restore it or use **Add account** to sign in separately.

Each workspace has separate quota readings. When the automatic connection is enabled, **Usage
Trend** and the daily and 30-day readings appear once below the workspaces. **Total Spend**
counts the local OpenCode database once.

## Troubleshooting

- **OpenCode was not detected** — sign in to OpenCode Go or complete a local OpenCode session.
- **Login data could not be read** — sign in to OpenCode Go again.
- **Data directory could not be read** — check the configured data directory and its permissions.
- **Local usage unavailable** — check that the OpenCode data directory and database are readable,
  then refresh.
