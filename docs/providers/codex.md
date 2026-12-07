# Codex

OpenQuota tracks Codex subscription limits and usage recorded by the Codex CLI.

## What it tracks

| Metric                           | Meaning                                                      |
| -------------------------------- | ------------------------------------------------------------ |
| Session                          | Usage remaining in the current session window                |
| Weekly                           | Usage remaining in the weekly window                         |
| Spark / Spark Weekly             | Model-specific limits when they are reported for the account |
| Extra Usage                      | Additional usage credits reported by Codex                   |
| Credit Limit                     | Percentage of the credit allocation used when set by a workspace |
| Rate Limit Resets                | Available reset credits                                      |
| Today / Yesterday / Last 30 Days | Tokens, model usage, and estimated spend from local logs     |
| Usage Trend                      | Recent local usage over time                                 |

## Sign-in and local data

Sign in with the Codex CLI by running `codex` and choosing your ChatGPT account. OpenQuota reads the
same authentication data and respects `CODEX_HOME` when it is set. Codex owns and renews this login. If it expires, open the CLI to renew it, then refresh OpenQuota. API-key-only sessions can produce
local usage history, but they cannot provide ChatGPT subscription limits.

Spend history is calculated locally from the Codex `sessions` and `archived_sessions` logs. Compatible
Codex usage recorded by pi can also be included. OpenQuota does not upload these local records.

## Troubleshooting

- **Not logged in** â€” run `codex`, sign in with ChatGPT, then refresh OpenQuota.
- **Subscription usage unavailable** â€” replace an API-key-only login with a ChatGPT login.
- **Session expired or revoked** â€” sign in again with `codex`.
- **No local history** â€” check the active Codex data directory and the value of `CODEX_HOME`.
