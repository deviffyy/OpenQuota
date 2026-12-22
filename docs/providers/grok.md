# Grok

OpenQuota tracks Grok allowance information and usage recorded by the Grok CLI.

## What it tracks

| Metric                           | Meaning                                               |
| -------------------------------- | ----------------------------------------------------- |
| Weekly                           | Weekly allowance remaining                            |
| Extra Usage                      | Pay-as-you-go availability reported by Grok           |
| Today / Yesterday / Last 30 Days | Tokens and estimated spend calculated from local logs |
| Usage Trend                      | Recent local usage over time                          |

Accounts that still use Grok's older billing model may not report a weekly pool, in which case the
Weekly row shows **No data**.

## Sign-in and local data

Sign in by running `grok login`. OpenQuota reads the authentication data and usage history stored by
the Grok CLI. If you set `GROK_HOME`, both the login and the usage log come from that folder.
When launched from the desktop on macOS or Linux, OpenQuota reads login shell settings for
the next launch. Quit and reopen the app to use the new folder.

Spend history is estimated locally from Grok's usage log and is not uploaded by OpenQuota.

## Track another account

Open **Options → Accounts → Add account → Grok** and choose a sign-in method.

- **Sign in with Grok** runs `grok login --oauth` in a private temporary
  [`GROK_HOME`](https://docs.grok.com/build/settings/reference). This requires the Grok CLI.
- **Use device code** works without installing the CLI. OpenQuota uses the public Grok CLI
  client ID for [device authorization](https://docs.grok.com/build/cli/reference), so the
  xAI approval page may identify the client as Grok CLI. OpenQuota receives the session.
  Confirm only a code you requested and check that it matches the code in the app.
  You can copy the code or reopen the page while sign-in is pending.

Both methods leave your terminal login in place. OpenQuota checks the account and quota
before saving the session in the system keyring. **Sign in again** and **Use device code**
on a saved card require the same account. **Remove account…** deletes the saved session
from this device.

OpenQuota checks the plan name at most once per hour for each linked account. Quota updates
continue on the usual schedule, even when the plan is unavailable.

### Include local usage history

Browser and device sign-ins do not connect a log folder. To include the other account's usage history,
link its existing CLI folder instead.

1. In a separate terminal, set [`GROK_HOME`](https://docs.grok.com/build/settings/reference)
   to an empty folder for the other account. Run [`grok login`](https://docs.grok.com/build/cli/reference)
   in that terminal. You can also use an existing folder dedicated to that account.
2. Open **Options → Accounts → Add account → Grok** and choose the folder containing `auth.json`.

Each linked folder needs a single identifiable login. OpenQuota checks the account with Grok,
reads that folder's usage log and leaves its files unchanged. If the CLI login expires, sign in
again in that folder and refresh. **Relink folder…** lets you move the same account to a new
folder. For a different account, add a new connection.

If your regular CLI switches to an account you already linked, only one card appears.
**Remove account…** stops tracking the folder and leaves the CLI signed in.

## Troubleshooting

- **Not logged in** — run `grok login`, then refresh OpenQuota.
- **Login invalid or expired** — sign in again with the Grok CLI.
- **No local history** — use Grok normally and check the active `GROK_HOME` directory.
- **Billing request failed** — check the connection and try another refresh.
