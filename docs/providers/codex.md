# Codex

OpenQuota tracks Codex subscription limits and usage recorded by the Codex CLI.

## What it tracks

| Metric                           | Meaning                                                      |
| -------------------------------- | ------------------------------------------------------------ |
| Session                          | Usage remaining in the current session window                |
| Weekly                           | Usage remaining in the weekly window                         |
| Spark / Spark Weekly             | Model-specific limits when they are reported for the account |
| Extra Usage                      | Additional usage credits reported by Codex                   |
| Credit Limit                     | Usage against the credit allocation set by the workspace     |
| Rate Limit Resets                | Available reset credits                                      |
| Today / Yesterday / Last 30 Days | Tokens, model usage, and estimated spend from local logs     |
| Usage Trend                      | Recent local usage over time                                 |

## Sign-in and local data

Sign in with the Codex CLI by running `codex` and choosing your ChatGPT account. OpenQuota reads the
same authentication data and respects `CODEX_HOME` when it is set. If the login expires, open the
CLI to renew it, then refresh OpenQuota. API-key-only sessions can produce local usage history,
but they cannot provide ChatGPT subscription limits.

Spend history is calculated locally from the Codex `sessions` and `archived_sessions` logs. Compatible
Codex usage recorded by pi can also be included. OpenQuota does not upload these local records.

## Track a second account

OpenQuota follows your usual CLI login automatically. To track a personal and a work account
together, install the latest Codex CLI and keep your system keyring unlocked.

1. Open **Options → Accounts**, select **+** and choose **Codex**.
2. Select **Sign in with ChatGPT** and choose the other account or workspace in your browser.
3. Return to OpenQuota to choose the new card's metrics and pins. You can set a name in **Accounts**.

With multiple accounts, the automatic card checks both the user and the workspace.
If your CLI login matches a linked account, its quota appears once. If OpenQuota cannot
verify which member signed in, sign in again with the Codex CLI and refresh the card.

Cards use the sign-in email when available. If two accounts share an
email, their plan or a number distinguishes them. A name you choose takes priority.
Clear it to restore the automatic label. OpenQuota keeps the detected email out of
saved settings, cached quota readings and shared images.

Before sharing your screen, turn on **Settings → Hide Account Names**. The panel, tray,
notifications and copied cards will use generic labels. Turn it off to see your names again.
Usage amounts and plan names remain visible.

Codex handles sign-in and renewal in a separate home with keyring storage. Your usual CLI
login stays in place. You can hide the panel while you sign in. Choose **Cancel sign-in** or
go back to stop a pending request. If a session expires,
open its card in **Accounts** and choose **Sign in again** with the same account and workspace.

During sign-in, use **Open browser** to reopen the page or **Copy link** to open it in another
browser. If the CLI reports that its local callback port is busy, OpenQuota requests a device
code instead. You can also choose **Use device code** when adding or reconnecting an account.
Enter the code on the OpenAI page. Keep the code and link private. Both sign-in methods require
the Codex CLI and system keyring.

If you already use another Codex home, choose **Use existing folder**.
Select the folder containing its `auth.json`. This connection reads the file on refresh.
Renew that login with the CLI in the same folder.

OpenQuota checks the user, workspace and quota before adding a profile. It saves the folder
reference locally and keeps login tokens out of its database. If your
CLI switches to the same account, the connected card keeps its name and pins and appears only once.
If that card has no pins, the tray uses the automatic card's pinned limits for the matching
account. Switching back restores the automatic readings. Neither card's settings change.

On an individual Codex card, open **Rate Limit Resets**, choose a credit and check the
account before selecting **Use reset**. This spends one reset credit and cannot be undone.
OpenQuota requires a live reading and a verified member and workspace. Refresh if the reading
is stale. A change of account or a new reading cancels an open confirmation.

Browser sign-ins use their own Codex CLI session. Folder profiles use the login in the selected
folder. If the profile changes or the installed CLI cannot redeem the credit, OpenQuota stops.
It never retries a connected account's reset with the default login.

With multiple accounts, one Codex card lists each account's limits and credits separately. Drag the
heading to move the whole card or an account name to change the order inside it.

For a single overview, turn on **Combine Codex accounts** in **Options → Accounts**. Each
percentage averages the accounts reporting that limit. A count such as **1/2** means only one
account contributed. The reset time is the next known reset, and a reset credit total is
read-only. Hover over a limit to preview each account’s usage and reset time. Select the
limit name to keep the comparison open. **Rate Limit Resets** lists available credits and
known expiry times under each account. Select the available count next to an account to
choose a credit. Check the account name in the confirmation before choosing **Use reset**.
The combined total and hover preview cannot spend a credit. Expand **2 accounts** to see
individual limits, actions and pins.

The tray and menu bar combine matching pinned limits too. A limit contributes when visible on
the dashboard or pinned on that account. Turning the option off restores the individual
readings with their original pins.

### Activity by account

Expand an individual Codex account to see **Today**, **Yesterday** and **Last 30 Days**.
Hover over a token count to preview the report. Select the count to keep it open.
Days start at midnight UTC and the 30-day period includes today. A dash means Codex
didn't report a count for that day. If no daily token counts are available, use
**View details** to check for other readings.

Hover over the info icon beside the report title to check which usage it covers.
All cards show text tokens in the selected workspace, including usage without a per-model
breakdown. A profile can span several workspaces. Its totals are available separately in
**Profile** and never fill a missing workspace reading.

OpenQuota keeps the summary in memory for up to one hour or until midnight UTC. Refresh
the account to request an update sooner. Provider rate limits still apply.

If you use only the automatic login, the period rows still show local estimates. Hover over
an estimate for its local breakdown or select it to load the account report for that period.
All reports require a verified live account. For browser sign-ins, the CLI must support
authorizing the report. OpenQuota uses the current session in memory to request the report
from ChatGPT. The CLI handles renewal and storage. If the member or workspace changes,
OpenQuota discards the result.

Select a report in the details panel.
In **Last 30 Days**, use the date menu in **Models** or **Credits** to inspect a reported day.

- **Models** shows turns by model and text tokens when available. A partial breakdown means
  the reported total includes activity without a matching row.
- **Credits** shows credit usage by product for personal plans or by model for supported
  workspaces. Credit usage is separate from your remaining balance and reset credits.
- **Profile** shows token totals across workspaces. **Last 30 Days** lists each reported day.

Each report loads independently and may require plan permissions. Opening the same report
again while it loads does not send a second request. A rate limit applies to that account
and report, so you can still open another report or check another account.

Browser sign-ins keep authentication inside the Codex CLI. These reports contain no
conversation content and never contribute to **Total Spend**.

### Local history

By default, **Usage Trend** appears once below the accounts. Expand the arrow below the trend
to see token counts and estimated costs for today, yesterday and the last 30 days. Hover over a
reading for the model breakdown when available, or select it to keep the breakdown open.
In **Customize**, changes to these metrics apply
to all Codex accounts.

The readings use local logs from enabled CLI and folder connections. Browser sign-ins do not
add local logs. Local logs can span accounts, so **Total Spend** counts them once
under **Codex**. Removing the last profile restores the usual history metrics.

To disconnect a profile, open it in **Accounts** and choose **Remove account**. OpenQuota clears
its cached usage. For browser sign-ins, it asks Codex to sign out and removes the private home.
Your usual CLI login and folders you selected yourself stay in place.

## Troubleshooting

- **Not logged in** — run `codex`, sign in with ChatGPT, then refresh OpenQuota.
- **Subscription usage unavailable** — replace an API-key-only login with a ChatGPT login.
- **Browser sign-in unavailable** — check that OpenQuota can find a recent Codex CLI and that
  your system keyring is available. You can also connect an existing profile folder.
- **Session expired or revoked** — use **Sign in again** for browser connections or renew the
  affected CLI login with `codex`.
- **Profile changed** — sign back in to the original account in that folder, or remove the
  connection and add the folder again for the new account.
- **No local history** — check the active Codex data directory and the value of `CODEX_HOME`.
