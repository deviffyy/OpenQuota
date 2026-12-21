# Cursor

OpenQuota tracks plan usage from the Cursor account already signed in on your computer.

## What it tracks

| Metric                           | Meaning                                               |
| -------------------------------- | ----------------------------------------------------- |
| Total Usage                      | Overall plan usage for the current billing period     |
| Auto Usage                       | Usage assigned to Cursor's Auto model selection       |
| API Usage                        | API usage reported by Cursor                          |
| Extra Usage                      | On-demand usage when it is available for the account  |
| Requests                         | Included request usage for supported plans            |
| Credits                          | Remaining or available credits reported by Cursor     |
| Today / Yesterday / Last 30 Days | Tokens and estimated spend from Cursor's usage export |
| Usage Trend                      | Recent exported usage over time                       |

## Sign-in and local data

Merged plans show one included pool. Prepaid credits and additional monthly spend use
their own balances and reset times. A shared spending allowance is labeled **Team Spend**.
When the account has a personal allowance, it excludes charges against the team's pool.

Sign in through the Cursor app or run `agent login`. OpenQuota looks for Cursor's local application
state and platform credential storage. Cursor renews the session. If the desktop token expires and
the agent has a current sign-in for the same account, OpenQuota uses the agent session.

Recent history comes from Cursor's usage export. Exported data can arrive later than live account
usage, so spend and token totals may briefly lag behind the quota meters.

## Track another account

Open **Options → Accounts → Add account → Cursor** and select **Sign in with Cursor**.
Approve the account in your browser. OpenQuota checks its quota before saving the session in
your system keyring. The editor and agent keep their current login. When the sign-in does
not include an email, OpenQuota asks Cursor for the profile name or email for that card.

OpenQuota tries to renew browser sessions during the last week before expiry. If Cursor
rejects a session early, OpenQuota tries one renewal and checks the account before reading
usage again. If Cursor ends the session, use **Sign in again** on the same card.
Removing the card deletes its saved session.

To use an existing desktop profile instead, choose the folder you passed to `cursor --user-data-dir`. It should contain
`User/globalStorage/state.vscdb` and have its own signed-in Cursor account.

OpenQuota reads that folder's desktop login and checks the account before saving the connection.
Both the quota and usage export use that login. If it expires, open Cursor with the same folder
and sign in again. The linked card never falls back to the default agent login.

Use **Relink folder…** if you move the profile. **Remove account…** leaves Cursor signed in and
keeps the folder intact.

## Troubleshooting

- **Not logged in** — open Cursor and sign in, or run `agent login`.
- **Session expired** — sign in again through Cursor or the agent CLI.
- **Some metrics show No data** — Cursor returns different fields for different plans.
- **History is delayed** — wait for Cursor's usage export to update, then refresh OpenQuota.
