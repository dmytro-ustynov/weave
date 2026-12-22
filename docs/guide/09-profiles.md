# 9. Profiles, proxies and fingerprints

Sites tell visitors apart by their cookies, their IP address and dozens of
small browser details: screen size, language, time zone, graphics card and
so on. A **profile** keeps all of that together and the same on every run,
so each account looks like one steady, real person.

## What a profile holds

- **Cookies and storage**: logins survive between runs, in the profile's own
  Chrome data folder.
- **Proxy**: `http://user:pass@1.2.3.4:8080` or `socks5://…`. Put the
  password in a secret: `http://user:{{secret:proxy-pass}}@1.2.3.4:8080`.
- **Fingerprint**: a preset (`mac-chrome`, `win-chrome`, `linux-chrome`)
  picks one believable machine (screen, CPU cores, memory, graphics card, OS
  version) and saves it into the profile.
- **locale** and **time zone**: e.g. `uk-UA` and `Europe/Kyiv`. Set either to
  `auto-from-proxy` to match wherever the proxy exits; the lookup goes
  through the proxy when the browser starts.
- **tags**: groups such as `shop` or `ua`, so a run can use "any profile
  tagged shop".
- **browser**: a pinned Chrome version, or your installed Chrome.

## Making profiles

On **Profiles**, click **New profile**. Enter an ID and optional tags, then
choose the machine, browser and proxy. Leave site isolation on unless a
trusted site needs cross-site frame access.

Choose where Chrome keeps logins on the computer running Weave. **Private**
uses the local account’s credential storage. Treat a **Shareable folder**
like a password. Anyone with a copy may be able to use signed-in accounts.
The badge in the profile list shows the configured mode.

Click **Create profile**, then **Sign in now** or **Skip**. Sign in manually
in the Chrome window on the computer running Weave. Return to Weave and
click **Close and save** to release the profile for runs. This opens a visible
window even when the profile defaults to headless runs.

From the command line:

```sh
weave profile create shop-1 --preset win-chrome --tags shop \
  --proxy "http://user:{{secret:proxy-pass}}@1.2.3.4:8080" \
  --locale auto-from-proxy --timezone auto-from-proxy
```

Check what sites will see: run the example `whoami` or `fingerprint-check`
scenario with the profile.

## Editing an idle profile

Open **Settings** next to a profile. Use **Form** or **JSON** to edit the
same settings. The JSON tab checks the manifest against the profile schema.
The ID stays fixed. Close any browser session using this profile before saving.

Sites may notice fingerprint changes. Switching presets generates a fresh
machine and keeps the locale and time zone. Change individual machine
settings after saving the new preset. Changing login storage may make
existing logins unreadable, so be ready to sign in again on every site.

For the CLI, put the changed fields in a file such as `changes.json`.

```json
{"tags":["shop","warm"],"browser":{"headless":false}}
```

Run `weave profile edit shop-1 changes.json`. Use `--confirm-fingerprint`
or `--confirm-storage` to acknowledge the corresponding warning.

Send the same JSON as the body of `PATCH /api/v1/profiles/shop-1` or as
the `patch` argument to MCP `update_profile` with `id` set to `shop-1`.
The browser, fingerprint, data and data.afterRun groups merge one field at a time. Other fields,
including the variables map, are replaced as a whole. Set an optional
field to `null` to clear it. Profiles with a storage mode must retain one.

General edits require write access. Retention rules have separate permissions described below. Only admins can change site isolation, login
storage or the browser executable through the UI or REST. MCP cannot change
those fields. REST accepts `confirmFingerprint=true` and `confirmStorage=true`
as query parameters. MCP accepts `confirmFingerprint` as a boolean argument.

## Signing in and checking a site

On **Profiles**, choose **Sign in** next to an idle profile, then **Open
browser to sign in**. Sign in yourself in the visible Chrome window on
the machine running Weave. This is a live session. Clients with run
access can take snapshots and interact with it, so only share run access
with trusted clients.

Return to Weave and choose **Close and save**. Weave closes Chrome, runs
all configured checks headlessly, then releases the profile. For a manual
recheck, click **Check sign-in** beside the site name.

In **Settings**, choose **Add sign-in check**. Give it a unique name, an
HTTP or HTTPS page URL and an element that only appears when signed in.
Use a CSS selector or a [Weave target](04-targets.md). Keep credentials
and tokens out of URLs and targets. Anyone who can read profiles can
see these settings. The corresponding manifest field looks like this.

```json
{
  "signInChecks": {
    "Shop": {"url":"https://example.org/account","target":"#account-menu"},
    "Orders": {"url":"https://example.org/orders","target":{"role":"button","name":"Sign out"}}
  }
}
```

**Signed in** means the element matched at the time shown. **Sign-in not
confirmed** means it did not appear within five seconds after navigation.
A slow page or a changed selector can also cause this. **Check failed**
indicates a browser or navigation error. Weave stores the last result
and timestamp in `sign-in-results.json` beside the manifest. Editing a
check clears its previous result.

- CLI users can run `weave profile signin shop-1`, then close the Chrome
  window or press Ctrl+C to finish. Run `weave profile check-signin shop-1 Shop`
  to check just Shop. Omit the check name to run them all.
- REST clients open a window with `POST /api/v1/profiles/shop-1/signin`.
  After the person finishes, use `DELETE /api/v1/sessions/{id}` with the
  returned session ID. To run checks separately, send `{"name":"Shop"}`
  or `{}` to `POST /api/v1/profiles/shop-1/check-signin`. GET on that same
  path reads the last results without launching Chrome.
- MCP clients call `open_profile_for_login` with the profile ID, wait for the
  person to finish, then use `close_session` with the returned ID as
  `sessionId`. Use `check_profile_signin` with `id` and an optional `name`
  to rerun checks. Opening, closing and checking require run access.
  Each result has a `checkedAt` timestamp and a `signedIn` value of
  true (matched), false (unconfirmed) or null (error).

## Inspecting profile data

Close the profile’s browser, then choose **Data** beside its ID on the
Profiles page. Weave locks the idle profile, measures the six categories
under Chrome’s Default folder and reads private temporary copies of the
SQLite databases. It does not launch Chrome. A warning means some files
could not be inspected and the totals may be incomplete.

**Sites** groups subdomains by registrable domain, so visits to
`shop.example.co.uk` and `accounts.example.co.uk` appear together.
Expand a cookie count to see names, Secure and HttpOnly flags and expiry.
The table also shows web visits, last visit and saved sign-in check results.
Site storage includes only folders with identifiable origins. Shared
databases and opaque folders contribute to the category total only.

Run `weave profile inspect shop-1`, call `GET /api/v1/profiles/shop-1/inspect`
or use MCP `inspect_profile` with `id` set to `shop-1`. Clients with read
access can see domains and cookie names. Reports omit cookie values,
full addresses, page titles and credentials. Saved logins and autofill
entries are counted only.

## Saving retention rules

**Automatic clearing is inactive.** Saving rules does not remove browser
data or change what happens when a run finishes. All four categories
default to **Keep**, including on older profiles.

In **Profiles → Data**, choose **Keep** or **Clear after run** for cookies,
site storage, cache and history. Choose **Keep domain** in the Sites table
to protect an entire domain, or add a hostname such as `accounts.example.org`.
That rule covers the host and its subdomains, including
`login.accounts.example.org`. It leaves `shop.example.org` outside the rule.
Enter just the hostname, without a scheme, wildcard, path or port. Click
**Save rules**.

In **Settings → JSON**, use the following manifest field. This example
also works as a patch file for `weave profile edit shop-1 changes.json`,
as a REST PATCH body or as the MCP `update_profile` patch.

```json
{
  "data": {
    "keepSites": ["accounts.example.org"],
    "afterRun": {
      "cookies": "keep",
      "storage": "keep",
      "cache": "clear",
      "history": "clear"
    }
  }
}
```

Send only the categories you want to change. Supplying `keepSites`
replaces the whole list. Send an empty list to remove all protected hosts.

- **write** permits edits to cache and history.
- **profileAdmin** permits edits to protected sites, cookies and site
  storage. By itself it grants no general profile editing or reading.
- **admin** includes both scopes. Creating a profile still requires write
  access. Include profileAdmin to set protected rules at creation.

## Cleaning profile data manually

Open **Profiles → Data → Clean profile data** on an idle profile. Choose
categories, optionally restrict the selection to hostnames, and add any
extra hosts to protect this time. To start with one domain, choose
**Clean site** on its row. Each host includes its subdomains.

Choose **Preview cleanup** and review the categories and exclusions.
**Confirm and clear** permanently removes the selected data. Clearing
cookies or storage may sign you out. This action does not change saved rules.
Automatic after-run cleanup remains inactive.

- **Cache and history** require write access.
- **Cookies, site storage, saved logins, autofill and site permissions**
  require profileAdmin. Mixed selections require both scopes.
- **Override saved protections** also requires profileAdmin and a second
  confirmation. One-time exclusions still apply.

With a site filter or protected hosts, Weave skips the shared HTTP cache,
saved logins, autofill and permissions. It removes matching history URLs
and visits. It uses headless Chrome for individual cookies and known
HTTP(S) storage origins, preserving shared parent cookies needed by
protected sites. Partitioned cookies, unidentified storage and shared
history caches may remain. Review warnings and skipped categories.

Without site filters, **Saved logins** clears the local Login Data database.
**Autofill** removes form suggestions and local addresses, leaving account
addresses, payment methods and unrelated tables intact. **Site permissions**
removes recognized web permission exceptions and keeps global defaults.

Preview from the CLI with the following command. Review the result,
then repeat the command with `--confirm --preview-token <previewToken>`,
using the value returned by the preview.

```sh
weave profile clean shop-1 --categories cookies,storage,history --sites example.org --except-sites accounts.example.org
```

For REST, POST the following body to `/api/v1/profiles/shop-1/clean`.
For MCP, call `clean_profile` with `id` and this object as `spec`.

```json
{
  "categories": ["cookies", "storage", "history"],
  "sites": ["example.org"],
  "exceptSites": ["accounts.example.org"],
  "confirm": false
}
```

Available categories are `cookies`, `storage`, `cache`, `history`, `logins`,
`autofill` and `permissions`. Omitting `sites` or passing an empty list
targets all sites except protected hosts. After reviewing the preview,
repeat the original request with `confirm: true` and the returned
`previewToken`. If the request or saved protections change, preview again
and obtain fresh confirmation. The token covers the cleanup scope, not a
snapshot of the browser files. Ignoring saved protections requires
both `overrideKeepSites` and `confirmOverride` set to true, or the CLI flags
`--override-keep-sites --confirm-override`, in addition to confirmation.
Check `applied`, `skipped` and `warnings` for partial results.

## Using profiles in runs

- In the run dialog, tick the profiles jobs may use.
- In a schedule, give a tag.
- In a scenario, set **profile** in its JSON (`"profile": {"use": "shop-1"}`).

Each job borrows a free profile and gives it back when it ends, so one
profile is never used by two jobs at once. With 5 profiles, at most 5 jobs
run at the same time.

## When a profile is busy

A live browser or a paused debugger holds its profile until you close the
session. If another run needs it, the error shows the holder, start time,
source and process ID. For example, you might see
`profile 'shop-1' is used by run run-123 (Orders), started 18:32 by MCP (PID 512)`.

After a crash, retry the operation. Weave checks the operating system lock
and the PID in `profiles/<id>/.lock`. It logs and replaces an abandoned
record if the PID is dead or the record is malformed. It keeps the lock if
the process is alive or its status cannot be verified. Older locks that
contain just a PID are also checked. Avoid deleting the lock while a
browser may still be using the profile.

## Stealth

Every browser Weave starts hides the usual signs of automation: no
automation switch, `navigator.webdriver` is false, the user agent, platform,
client hints and language agree with each other, and canvas and audio
readouts get small noise that stays the same per profile. Fonts and real GPU
drawing still come from the computer, so a Mac preset on a Linux server is
easier to spot than a Linux one.

## Pinned browser versions

Chrome updates itself. To keep a profile on one version, download a build
under **Pinned browsers** on the Profiles page and choose it in the
profile's **browser** field. Move to a newer build every month or two:
very old versions are rare among real users.

Next: [Debugging](10-debugging.md)
