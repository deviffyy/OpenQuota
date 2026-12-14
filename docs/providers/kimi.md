# Kimi

OpenQuota tracks the five-hour Kimi Code limit and the weekly limit on legacy memberships.

## What it tracks

| Metric  | Meaning                                            |
| ------- | -------------------------------------------------- |
| Session | Usage in the rolling five-hour window              |
| Weekly  | Usage in the seven-day window on legacy plans      |

New plans with Kimi Code access have no weekly limit. The shared monthly credit pool can also
affect access. OpenQuota does not track that pool. See
[Kimi's membership rules](https://www.kimi.com/en/help/membership/membership-update-rules).

## Setup

Create a Kimi Code API key in the [Kimi Code Console](https://www.kimi.com/code/console), then add
it in **Customize** in OpenQuota. Saved keys are stored in the operating system's credential store.
OpenQuota also checks `KIMI_API_KEY` and `~/.config/openquota/kimi.json`. A key saved in the app
takes priority.

This provider uses the Kimi Code endpoint, `https://api.kimi.com/coding/v1`. Kimi Code keys are not
interchangeable with Kimi Open Platform keys.

## Troubleshooting

- **Add an API key** — add a Kimi Code key in Customize or provide it through a supported external source.
- **API key invalid** — create or verify the key in the [Kimi Code Console](https://www.kimi.com/code/console).
- **Usage unavailable** — check the connection and refresh again.
