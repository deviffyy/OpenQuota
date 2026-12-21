# OpenRouter

OpenQuota tracks account credits, balance, and spending through an OpenRouter API key.

## What it tracks

| Metric           | Meaning                                                   |
| ---------------- | --------------------------------------------------------- |
| Credits          | Lifetime spend against the total credits purchased        |
| Balance          | Remaining OpenRouter balance                              |
| Today            | Spend reported for the current day                        |
| This Week        | Spend reported for the current week                       |
| This Month       | Spend reported for the current month                      |
| Key Limit        | Spending against this key's limit for the current period  |
| Effective Budget | The budget OpenRouter applies to this key's requests      |
| Free Requests    | Free-model requests against the account's daily allowance |
| Yesterday        | Workspace spending on the previous UTC day                |
| Prior 30 Days    | Workspace spending over the last 30 completed UTC days    |

## Setup

Add an OpenRouter API key from **Customize** in OpenQuota. Saved keys are kept in the operating
system's credential store. OpenQuota can also use `OPENROUTER_API_KEY` or
`OPENROUTER_KEY`, or read `~/.config/openrouter/key.json`; a key saved in the app takes priority.

For a separate OpenRouter card, [connect an additional API key](../../README.md#additional-api-keys)
in **Accounts**. The credit balance belongs to the account. Multiple keys may show the same balance.

Standard keys show their own daily, weekly and monthly spending. A **Workspace** card uses a
management key with permission to [list keys](https://openrouter.ai/docs/api/api-reference/api-keys/list-api-keys).
It totals spending across the keys returned for that workspace, including disabled and expired
keys. An organization-wide management key uses the default workspace. These totals can overlap
with individual key cards. OpenQuota keeps the totals and discards the list after each refresh.

Key limits reset at midnight UTC on the schedule reported by OpenRouter. Weekly periods start
on Monday. Several keys can share a budget or free allowance.

Yesterday and Prior 30 Days also require activity read access. These rows appear only when
the workspace can be identified and the activity report belongs to it. They exclude today
and are kept in memory for up to an hour, never past midnight UTC.

If the workspace cannot read account credits, expand the card to see spending. Incomplete
or repeated pages leave spending unavailable. A refresh reads up to 50 pages of 100 keys.

## Troubleshooting

- **Add an API key** — add a key in Customize or provide one through a supported external source.
- **API key invalid** — create or verify the key at [OpenRouter Keys](https://openrouter.ai/keys).
- **Key limit missing** — OpenRouter does not report a limit for every key.
- **Usage unavailable** — check the connection and refresh again.
