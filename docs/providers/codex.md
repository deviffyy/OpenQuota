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

OpenQuota follows the CLI login automatically. To keep a personal account and a work account
visible together, use a separate Codex home for each login.

1. Sign in with ChatGPT using the Codex CLI in the second home. Keep your usual CLI home unchanged.
2. Open **Options → Accounts → Add Codex account** and select the second home folder. It must
   contain a regular `auth.json` file that identifies the user and workspace.
3. Give the new card a name and choose its metrics and pins. Use the toggle to hide a card.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../assets/codex-accounts-dark.png">
  <img src="../../assets/codex-accounts.png" width="320" alt="Accounts showing an auto-detected Personal account and a connected Work profile">
</picture>

OpenQuota checks the quota before adding a profile. It saves the folder location locally and reads
credentials from that folder on refresh. It never copies the login into its own database. If your
CLI switches to the same account, the connected card keeps its name and pins and appears only once.
Reset credits on connected cards are read-only.

While a profile is connected, **Total Spend** groups local estimates under **Codex · Shared history**.
Logs can span several logins, so the individual cards show subscription limits and credits. Removing
the last profile restores the usual history metrics.

To disconnect a profile, open it in **Accounts** and choose **Remove account**. This clears its
connection and cached usage in OpenQuota. The CLI stays signed in and the files stay in place.

## Troubleshooting

- **Not logged in** — run `codex`, sign in with ChatGPT, then refresh OpenQuota.
- **Subscription usage unavailable** — replace an API-key-only login with a ChatGPT login.
- **Session expired or revoked** — sign in again with `codex`.
- **Profile changed** — sign back in to the original account in that folder, or remove the
  connection and add the folder again for the new account.
- **No local history** — check the active Codex data directory and the value of `CODEX_HOME`.
