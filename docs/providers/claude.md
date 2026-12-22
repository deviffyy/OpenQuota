# Claude Code

OpenQuota tracks Claude subscription limits and local Claude usage history.

## What it tracks

| Metric                           | Meaning                                                      |
| -------------------------------- | ------------------------------------------------------------ |
| Session                          | Usage remaining in the current session window                |
| Weekly                           | Usage remaining in the weekly window                         |
| Sonnet / Fable                   | Model-specific limits when they are reported for the account |
| Extra Usage                      | Extra-usage allowance or spending reported by Claude         |
| Today / Yesterday / Last 30 Days | Tokens and estimated spend calculated from local usage logs  |
| Usage Trend                      | Recent local usage over time                                 |

## Sign-in and local data

Sign in with Claude Code by running `claude`. OpenQuota reuses the credentials maintained by the
CLI, including `CLAUDE_CONFIG_DIR` when it is set. If the login expires, open Claude Code to renew it,
then refresh OpenQuota.

## Multiple accounts

OpenQuota discovers separate Claude Code logins that use custom `CLAUDE_CONFIG_DIR` homes and shows
each account under Claude with independent limits, plan, and local usage history. Logins belonging
to the same Claude account are combined automatically.

Account cards can be renamed from Customize or from the dashboard. If a login is removed, its card
is hidden and returns with its previous customization when the login is detected again.

Turn on **Combine Claude accounts** in **Options → Accounts** for a single overview.
Hover over a limit to preview each contributing account’s usage and reset time. Select the
limit name to keep the comparison open. Each percentage averages accounts reporting the
same limit and period. The reset time is the next known reset. Extra usage adds each account's
remaining budget separately and keeps uncapped spending on its own row.
OpenQuota uses the billing currency and decimal places reported for each account.
It keeps different currencies separate, without converting or adding their amounts.
Expand the account count to see individual limits and local history.

The tray and menu bar combine matching pinned limits too. Pinning a limit on one account
includes the other accounts that show it. Local history stays separate. Turning the option off
restores the individual readings with their original pins.

Live subscription limits currently require a Claude Code login. On macOS, OpenQuota can recognize
that Claude Desktop is installed, but it does not reuse Desktop's encrypted session. Run `claude`
and sign in once if Desktop is your only Claude login.

Spend history is calculated locally from Claude usage logs. It can also include compatible Claude
usage recorded by pi and, on macOS, Claude's local agent-mode sessions. These local records are not
uploaded by OpenQuota.

## Use the Claude Code status line for a separate profile

For a separate profile, Claude Code can report limits locally through its status line.
You can link it even if your default configuration has no Claude.ai login.
Limit reporting requires [Claude Code 2.1.80 or later](https://github.com/anthropics/claude-code/blob/main/CHANGELOG.md#2180)
and a supported plan. Earlier versions can link a profile without reporting limits.
After the first response in a session, [Claude Code can report](https://code.claude.com/docs/en/statusline)
the five-hour and seven-day percentages and reset times. Either window can be absent.
The status line does not report model-specific limits or plan details.

For a new login, open **Accounts → Add account → Claude Code → Sign in with Claude Code**.
OpenQuota creates a private profile under `~/.openquota/claude-profiles` and checks that
[Claude Code 2.1.268 or later](https://code.claude.com/docs/en/cli-reference) is using it.
Finish signing in through Claude Code in your browser. OpenQuota links the account and
organization even if the panel is hidden. Your usual Claude Code login stays separate.

In the new account, choose **Copy launch command** and run it in your terminal to use
that profile. **Waiting for limits** stays visible until Claude Code reports usage.
Cancelling browser sign-in or selecting an already connected account discards the
new, unlinked profile.

For manual setup, choose **Create separate profile** or **Choose empty folder…**
if you prefer a specific location. OpenQuota creates
`settings.json` with the status line in that folder. On Windows, choose **Open Claude Code**
if the native CLI is installed in its default location. Otherwise copy the launch command
and run it in PowerShell on Windows or a POSIX shell on macOS or Linux. Sign in through
Claude Code using the separate [configuration directory](https://code.claude.com/docs/en/authentication#log-in-with-multiple-accounts).

During manual setup, OpenQuota waits up to ten minutes for the first status line report
and links the profile even with the panel hidden. A profile can appear before Claude Code reports
its limits. To resume after cancelling or timing out, use **Choose Claude Code folder…**
once the status line runs. Cancelling stops the wait and leaves your local files in place.

To connect an existing profile, keep your settings and add the status line manually.

1. In your terminal, set `CLAUDE_CONFIG_DIR` to the absolute path of a separate directory
   such as `~/.config/claude-work` (expand `~` first). Sign in and renew the session in Claude Code.
2. In **Accounts → Add account → Claude Code**, choose **Copy status line settings**.
   Merge the copied `statusLine` entry into that profile's `settings.json`. It includes
   the full path to OpenQuota on this computer. Keep that path private. If you already
   use a [status line](https://code.claude.com/docs/en/statusline), keep your script
   and forward the same input to the copied command.
3. Start Claude Code with that directory. Once the status line has run, open
   **Accounts → Add account → Claude Code → Choose Claude Code folder** and pick that
   directory. Limits appear after Claude Code reports them on a supported plan.

If the profile already appears under **Accounts**, open that card. **Copy launch command**
lets you reopen that configuration to renew the login through Claude Code. Use **Relink folder**
to move it to a new directory for the same user and organization. **Remove account**
stops tracking the profile without changing your Claude Code login or files. Automatic
discovery still checks hidden home folders and folders under `~/.config` for other logins.

The command reads JSON from standard input. It saves only a hash of the account and
organization, the observation time and the two quota windows in
`.openquota-statusline.json` inside the chosen profile. It prints a short summary for the
terminal. Claude Code handles sign-in. OpenQuota marks the limits as outdated ten minutes
after the last change reported by Claude Code and drops each window at reset. While the
file is present, OpenQuota reads the limits locally without requesting them over the network.

Keep a directory dedicated to one account and organization. To stop reporting, remove
the command from that profile's status line. Removing the file and restarting OpenQuota
restores automatic discovery for that directory.

## Troubleshooting

- **Not logged in** — run `claude`, complete sign-in, then refresh OpenQuota.
- **Claude Desktop login found** — sign in once through the Claude Code CLI.
- **Session or token expired** — sign in again with `claude`.
- **Live usage paused** — Claude asked OpenQuota to wait. OpenQuota shows the last saved quota
  for the same account when available. Repeated rate limits extend the wait, even across restarts.
- **No local history** — use Claude Code normally and check whether `CLAUDE_CONFIG_DIR` points to
  the directory containing your Claude data.
