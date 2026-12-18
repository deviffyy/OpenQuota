# Abliterator

OpenQuota tracks Abliterator prepaid credit, monthly plan credit and recent request spend.

## Setup

Create an API key at [abliterator.ai/account](https://abliterator.ai/account) and add it in
Customize. OpenQuota can also read `ABLITERATOR_API_KEY` or `ABLITERATOR_KEY`, or
`~/.config/openquota/abliterator.json`. Saved keys live in the operating system credential store.

## What it tracks

| Metric        | Meaning                                                              |
| ------------- | -------------------------------------------------------------------- |
| Balance       | Prepaid credit in USD (never expires)                                |
| Credit Left   | What the key can still spend right now                               |
| Plan Credit   | Monthly plan credit remaining this billing period                    |
| Key Spend     | Spend recorded for the active API key                                |
| Today / 30 Days / Last Year | Token and cost totals from recent activity and the local ledger  |
| Key Limit     | Spend limit assigned to the key, when present                        |

Monthly plan credit expires at the end of each billing period. Add the renewal/end date in
Customize to see a subscription countdown, and use **Start Using By** on any quota window to see
when to start consuming remaining credit before it resets unused.
