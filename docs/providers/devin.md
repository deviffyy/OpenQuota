# Devin

OpenQuota tracks quota and balance information for your Devin accounts.

## What it tracks

| Metric        | Meaning                                    |
| ------------- | ------------------------------------------ |
| Daily         | Usage remaining in the daily window        |
| Weekly        | Usage remaining in the weekly window       |
| Extra Balance | Additional usage balance reported by Devin |

Reset times are shown when Devin includes them in the account response.
If Devin hides the daily quota and does not report a separate weekly value, OpenQuota uses the
remaining daily value for the Weekly row.

## Sign-in and local data

Sign in through the Devin app or run `devin auth login`. OpenQuota checks the local credentials
created by the Devin CLI and the signed-in state maintained by the desktop app. The correct
platform-specific locations are selected automatically.

## Additional accounts

Choose **Options → Accounts → + → Devin → Sign in with Devin**. OpenQuota uses
[Devin CLI](https://docs.devin.ai/cli/reference/commands) to open the browser. Before sign-in it
checks that the CLI will save the login in a separate temporary folder. If the CLI cannot confirm
the path, use the file option below. Your usual CLI login stays in place.

OpenQuota checks the account and team, keeps the new login in your system keyring and removes
the temporary folder. **Sign in again** requires the same account and team. **Remove account…**
deletes the saved login from this device.

### Link a credentials file instead

If you already have a separate [Devin CLI credentials file](https://docs.devin.ai/cli/enterprise/devin-auth)
for another login, open **Options → Accounts → + → Devin** and choose that account's
`credentials.toml`. Keep the file on your device. OpenQuota saves its location and reads it
when refreshing the account. It does not copy the token or switch the active CLI login.

OpenQuota checks the server, email and team reported for each login. If the automatic card
matches a linked account, only the linked card appears. A new token for the same account
works without reconnecting. If you move the file, choose **Relink file…** on the original
card. For a different account or team, add a separate card.

**Remove account…** stops tracking the file. It leaves the file and CLI login intact.

## Troubleshooting

- **Not logged in** — run `devin auth login` or sign in to the Devin app.
- **Login expired** — authenticate again, then refresh OpenQuota.
- **Quota unavailable** — the signed-in account may not expose quota data.
- **Could not reach Devin** — check the connection and try another refresh.
