# Gemini

OpenQuota tracks Gemini in two modes so subscription allowance and API-token access can be watched
side by side.

## Gemini subscription (`gemini`)

Sign in once with the Gemini CLI (`gemini`). OpenQuota reads the CLI's OAuth credentials from
`~/.gemini/oauth_creds.json` (or `GEMINI_CONFIG_DIR`), loads the Cloud Code project and tier, and
requests the per-model quota from Google. Pro, Flash and Flash Lite windows appear as separate
meters with reset times. Set `GEMINI_ACCESS_TOKEN` to supply a token directly instead.

If the CLI login expires, run `gemini` to sign in again and refresh OpenQuota.

## Gemini API token (`geminiToken`)

Add an API key from AI Studio in Customize, or set `GEMINI_API_KEY` / `GOOGLE_API_KEY`, or place
it in `~/.config/openquota/gemini.json`. The key is validated against the Gemini API and confirmed
as connected. Google does not expose live API-key quota, so spend history is tracked locally in
OpenQuota's rolling ledger.

## Zero-Waste and subscription end

Every Gemini window gets a **Start Using By** estimate: the latest time to begin burning the
remaining allowance at your current pace so nothing resets unused. Add your plan renewal date in
Customize to see a subscription countdown.
