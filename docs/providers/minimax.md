# MiniMax

OpenQuota tracks the quotas MiniMax reports for your global M Plan or Token Plan subscription.

## What it tracks

| Metric  | Meaning                                         |
| ------- | ----------------------------------------------- |
| Session | Usage in the five-hour window, where applicable |
| Weekly  | Usage in the seven-day window                   |

Each window starts with the first use and resets independently. Scale has only a weekly limit.
Other plans may count some models toward the weekly limit alone. See
[MiniMax's usage rules](https://platform.minimax.io/docs/m-plan/usage-rules) for details.

## Setup

Copy your subscription key from [Plan Details](https://platform.minimax.io/console/plan) and add
it in **Customize** in OpenQuota. The app stores saved keys in the operating system's credential
store. It also checks `MINIMAX_API_KEY` and `~/.config/openquota/minimax.json`. A key saved in the
app takes priority.

OpenQuota reads usage from `https://api.minimax.io/backend/account/token_plan/remains_percent`.
You can compare the values with [Plan Usage](https://platform.minimax.io/console/usage).

## Troubleshooting

- **Invalid key or access denied** — use a global subscription key. Pay-as-you-go keys and keys
  from the mainland China platform do not grant access to this quota.
- **No active subscription** — check your subscription in Plan Details.
- **Rate limit reached** — retry later. If this persists, check that your subscription is active.
- **Usage unavailable** — check the connection and refresh again.
