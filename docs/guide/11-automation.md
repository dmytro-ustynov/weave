# 11. Schedules, secrets and outside services

## Secrets

Passwords, API keys and proxy logins belong on the **Secrets** page, not in
scenarios. Add a **name** and **value**, then write `{{secret:name}}` in any
param or profile field. Values are stored in `~/Weave/secrets.json`, readable
only by you, and show as `•••` in reports, logs and errors. The API can set
secrets but never reads them back.

> 📷 **Screenshot:** the Secrets page with a few names listed.

## Schedules

The **Schedules** page runs a scenario on a timer:

- **repeat** every N **minutes**, or a **cron** time such as `0 9 * * 1-5`
  (9:00 on weekdays, local time)
- **profiles with tag** and **browsers at once**
- **inputs** and an optional **jobs CSV** (one job per row, read at every start)
- an optional **webhook** that gets the result when the run ends

A schedule is skipped while its previous run is still going. Schedules run
while the app (or `weave serve`) is running.

> 📷 **Screenshot:** the Schedules page with a schedule and its next run times.

## Captchas

`captcha.solve` sends a captcha to a solving service (2captcha by default,
also Anti-Captcha, CapSolver) and puts the answer into the page.
**kind**: `recaptchaV2`, `recaptchaV3`, `hcaptcha`, `turnstile` or `image`.
**apiKey**: `{{secret:2captcha}}`. The site key is found on the page.

## One-time codes

- `otp.totp`: the 6-digit code from an authenticator secret (or the
  `otpauth://` link from its QR code) into `{{otp}}`.
- `otp.email`: waits for an e-mail over IMAP and takes the code or a link
  from it. Gmail and Outlook need an app password.
- `otp.smsNumber` then `otp.sms`: rent a phone number from an SMS service
  (5sim or SMS-Activate-style services), type `{{sms.phone}}` into the
  site, then wait for the code.

## Webhooks

Give a run or schedule a **webhook** URL and Weave POSTs the result there
when the run ends: the run id, scenario, summary and each job's status,
message and variables (secrets hidden). Tick to call it only on failures.

## Cookies

`browser.importCookies` loads cookies from a file (Cookie-Editor,
EditThisCookie, `cookies.txt`) or a variable; `browser.exportCookies` saves
them. Profiles keep their cookies anyway; these steps are for moving
sessions in and out.

Next: [API and AI agents](12-api-mcp.md)
