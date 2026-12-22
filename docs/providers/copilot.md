# GitHub Copilot

OpenQuota tracks the usage and quota information available for your GitHub Copilot account.

## What it tracks

| Metric      | Meaning                                                             |
| ----------- | ------------------------------------------------------------------- |
| Credits     | Included premium-request or AI-credit usage                         |
| Extra Usage | Additional usage reported after the included allowance              |
| Org Credits | Organization-wide credit usage when billing access is available     |
| Org Spend   | Organization-wide additional spend when billing access is available |
| Chat        | Chat quota for accounts where GitHub reports one                    |
| Completions | Completion quota for accounts where GitHub reports one              |

The available metrics depend on the Copilot plan and whether the account is managed by an
organization.

## Sign-in and local data

OpenQuota first looks for credentials left by Copilot integrations, then checks GitHub CLI
authentication. Signing in to Copilot in a supported editor is usually enough. You can also run
`gh auth login`.

Organization billing metrics require a GitHub token with access to the relevant organization's
billing information. These values describe the whole organization.

## Additional accounts

### Browser sign-in

Open **Options → Accounts → Add account → Copilot → Sign in with GitHub**.
For Enterprise Cloud, choose **Use GitHub Enterprise** and enter your `company.ghe.com`
hostname. Confirm the code on GitHub. OpenQuota requests `read:user`, verifies the user
and checks Copilot usage before saving the session in the system keyring. If GitHub
restricts usage access for the app, you can still choose a GitHub CLI login.

OpenQuota renews expiring sessions when you check usage near or after the access token’s
expiry. If the refresh token expires or you revoke access, choose **Sign in again** with
the same user and host. Removing the card deletes the saved session from this device.

Custom builds can set `OPENQUOTA_GITHUB_CLIENT_ID` at compile time to use their own
[device-enabled OAuth app](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps#device-flow).
Set it to an empty string to turn off device sign-in. No client secret is needed.

### GitHub CLI

In **Options → Accounts → + → Copilot**, select a saved GitHub CLI login or enter a
username. OpenQuota lists names from GitHub CLI's local configuration when account names
are visible. It checks the selected account when you connect. Use a version that supports [selecting a user](https://cli.github.com/manual/gh_auth_token).
OpenQuota keeps your active CLI and editor logins in place.

For [GitHub Enterprise Cloud with data residency](https://docs.github.com/en/enterprise-cloud%40latest/rest/using-the-rest-api/getting-started-with-the-rest-api),
sign in with `gh auth login --hostname company.ghe.com` and enter `username@company.ghe.com`.
Use your enterprise's subdomain. OpenQuota uses the CLI login for that host and keeps
identical usernames on different hosts separate. Self-hosted GitHub Enterprise Server
is unsupported.

OpenQuota stores the username, host and GitHub user ID locally. It asks GitHub CLI for that
user's credentials at refresh time and verifies the account with GitHub. When the editor
or default CLI login matches a connected account, its quota appears once. If multiple
personal accounts report the same organization's totals, one enabled card shows them.

Removing a connection leaves GitHub CLI signed in. If your username changes, remove the
connection and add the new username after signing in to GitHub CLI.

## Organization billing

In **Options → Accounts → + → Copilot → Organization billing**, enter the organization
name from its GitHub.com URL and a fine-grained token for that organization. GitHub
requires [organization billing access and Administration read permission](https://docs.github.com/en/rest/billing/usage#get-billing-ai-credit-usage-report-for-an-organization).
Use the minimum permissions required. OpenQuota keeps the token in your system keyring.

The organization card shows Copilot credits used and net spend for the current UTC month.
The report has no total allowance, so this card has no percentage. Personal cards keep
their own quotas and stop showing that organization's billing while it is connected.

Use **Replace token…** to renew access for the same organization. OpenQuota verifies the
[organization ID](https://docs.github.com/en/rest/orgs/orgs#get-an-organization) and reads
the report before saving a replacement. Removing the card deletes the stored token from
this device. You can revoke the token separately on GitHub.

## Troubleshooting

- **Sign in to GitHub Copilot** — sign in through your editor or run `gh auth login`.
- **Token invalid or expired** — authenticate again with GitHub.
- **Some metrics show No data** — the account or plan may not expose those quota fields.
- **Organization metrics are missing** — confirm that the signed-in account can view organization
  billing.
