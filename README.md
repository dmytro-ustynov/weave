<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/weave-logo.svg">
    <img src="assets/brand/weave-logo-on-light.svg" alt="Weave" width="320">
  </picture>
</h1>

<p align="center"><b>Open-source browser automation.</b> Build it visually, keep it as plain JSON,<br>
run it in parallel in real Chrome, and let AI agents write and drive it.</p>

<p align="center">
  <a href="docs/media/weave-demo.mp4"><img src="docs/media/weave-loop.gif" alt="Weave: record steps, edit the graph, run 50 jobs in parallel" width="900"></a><br>
  <a href="docs/media/weave-demo.mp4"><b>▶ Watch the 70-second demo</b></a> (with sound)
</p>

Open-format browser automation in Rust. Scenarios are plain JSON files with a
published JSON Schema, so they can be shared, reviewed in git, and written by
people or AI agents. Browsers are real Chrome/Chromium driven over the
DevTools Protocol.

New to Weave? Start with the [how-to guide](docs/guide/README.md).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/editor-dark.png">
  <img src="docs/media/editor-light.png" alt="The Weave editor with a scenario graph: a loop over products, a price check and two result tables">
</picture>

## Status

Foundations phase. Working today:

- `weave-schema`: scenario and profile types, JSON Schema export, graph validation
- `weave-exec`: graph runner with `{{templates}}`, `flow.if` conditions, retries,
  per-step and scenario-wide error handling
- `weave-browser`: `BrowserDriver` trait and a Chrome implementation (navigate,
  click, type, keys, extract text, evaluate JS, wait, screenshot, save as MHTML,
  HTML or PDF)
- `weave-profiles`: browser profiles on disk (manifest + persistent Chromium
  data), per-run locking, fingerprint basics: user agent, language, screen size,
  time zone, proxy with login
- `weave-sched`: runs one scenario as many parallel jobs, sharing a profile pool
  so a profile is never used by two jobs at once
- `weave-server`: REST API and MCP server over one service layer: scenarios,
  background runs, profiles, and live browser sessions an agent can drive step
  by step
- `weave` CLI: `validate`, `schema`, `run`, `batch`, `profile create|list|show|set-site-isolation`,
  `serve`, `mcp`
- Visual editor (`ui/`, React + React Flow): scenario graph with drag-to-connect,
  step palette, property panel, JSON view, live validation, run dialog with
  CSV jobs and profiles, runs and profiles screens
- Desktop app (`crates/weave-desktop`, Tauri 2): the engine and editor in one window
- Stealth patches and fingerprint presets (Mac, Windows and Linux Chrome)
- Recorder: click and type in a browser window, get steps in the editor
- Step debugger: breakpoints, step, continue, restart, live variables

- Step types for tabs, hover, scroll, uploads, downloads, HTTP requests,
  regex, files and JS scripts
- Secrets (`{{secret:name}}`) kept out of scenario and profile files
- Time zone, language and geolocation taken from the proxy's location
- Scheduled runs (every N minutes or cron), from the app or `weave serve`
- `captcha.solve` through 2captcha, Anti-Captcha, CapSolver or any service
  with the same API
- Scenarios in folders (`shop/login`), shown as a tree in the editor
- One-time codes: TOTP, codes and links from e-mail (IMAP), SMS codes from
  rented numbers (5sim or any SMS-Activate-style API)
- Cookie import and export (JSON or Netscape `cookies.txt`), clearing cookies
  and site storage
- Scripts that run in Weave (JS with file, folder and CSV helpers), programs
  and shell commands (opt-in), scenarios calling scenarios, run webhooks
- Pinned browser versions: download Chrome for Testing builds and fix a
  profile to one
- Targets by CSS, XPath, text, ARIA role and name, or label, with fallback
  lists, inside iframes (cross-origin too) and shadow DOM; a picker and a
  target tester in the editor
- Human-like mouse paths and typing rhythm, on by default; `input.drag`
- Task manager: pause, resume, stop, change threads while running, run
  until N jobs succeed, limits by free memory and CPU, a browser limit
  across runs with priorities, live previews, events over SSE, run history
- Loops (`flow.loop`, `flow.forEach`) and `flow.switch`; lists and tables
  shared by parallel jobs, global counters; JSON/HTML parsing, text tools,
  made-up people; Excel, SQL (SQLite, PostgreSQL, MySQL) and Google Sheets

Next: see the plan doc for the roadmap.

## Quick start (macOS or Linux)

Needs Rust 1.88+ (`rustup`), Google Chrome or Chromium, and Node 20+ for the UI.

```sh
cargo build --release
./target/release/weave validate examples/local-form.scenario.json
./target/release/weave run examples/local-form.scenario.json \
  -i url="file://$PWD/examples/site/form.html" \
  -i email=me@example.com \
  --out out --headed
```

The run prints a JSON report and writes `out/form.png`, `out/form.mhtml` and
`out/form.pdf`. Drop `--headed` to run without a window. Use
`--user-data-dir profiles/me` to keep cookies and storage between runs, and
`--proxy socks5://host:port` for a proxy.

Watch a run: add `--slow-mo 500` (pause after each step) and `--keep-open`
(leave the window open until you press Enter).

## Desktop app (macOS, Linux, Windows)

```sh
cargo run -p weave-desktop
```

The first build (and any build after the UI changes) runs `npm ci` and
`npm run build` in `ui/` for you, so Node 20+ must be installed.

The app keeps its data in `~/Weave` (`scenarios/`, `profiles/`, `out/`); set
`WEAVE_HOME` to use another folder, e.g. this repo. Browsers open visibly by
default so you can watch runs. To build a `.app`/`.dmg`:

```sh
cargo install tauri-cli --version "^2" --locked
cd crates/weave-desktop && cargo tauri icon icons/icon.png && cargo tauri build
```

On Windows the data folder is `%USERPROFILE%\Weave`. Building there needs
Rust, Node 20+ and the Visual Studio C++ Build Tools; Windows 10/11 already
have WebView2. `cargo tauri build --bundles msi,nsis` makes the `.msi` and
setup `.exe` in `target\release\bundle\`. Installed Chrome is found through
the registry or in `Program Files` / `%LOCALAPPDATA%`; set `CHROME` to use
another one.

Windows installers (`.msi` and setup `.exe`) for each version are attached
to the project's Releases.

The same editor is served by `weave serve` at http://127.0.0.1:7878/, which is
handy on a headless server. For UI development run `weave serve` and
`npm --prefix ui run dev` (Vite proxies `/api` to the server).

## Step types

| Step | What it does | Main params |
| --- | --- | --- |
| `browser.navigate` / `back` / `reload` | Go to a page | `url` |
| `browser.newTab` / `switchTab` / `closeTab` | Tabs; `switchTab` also picks up popups the page opened | `url`, `index` (0 = first) |
| `browser.setViewport` | Window content size | `width`, `height` |
| `browser.waitFor` | Wait for an element | `target`, `timeoutMs` |
| `browser.importCookies` / `exportCookies` | Cookies from or to a file or variable, JSON or Netscape `cookies.txt` | `path` or `cookies`, `domain`, `format`, `into` |
| `browser.clearCookies` / `clearStorage` | Delete cookies (all or one `domain`); clear localStorage, sessionStorage, IndexedDB and caches of an `origin` (default: the open page) | `domain`, `origin`, `types` |
| `input.click` / `type` / `press` / `hover` | Mouse and keyboard, as real input events (human-like unless `--no-human` or `"human": false`) | `target`, `text`, `key` |
| `input.drag` | Drag an element to another one, or by pixels (mouse drags and HTML5 drag and drop) | `target`, `to` or `x`/`y` |
| `input.scroll` | Scroll to an element, or by `x`/`y` pixels | `target` or `y` |
| `input.selectOption` | Pick a dropdown option by value or visible text | `target`, `value` |
| `input.uploadFile` | Fill a file input | `target`, `path` (one or a list) |
| `page.extract` / `evaluate` | Read text, run JS in the page | `target`, `script`, `into` |
| `page.screenshot` / `save` | PNG, MHTML, HTML or PDF | `path`, `format` |
| `net.download` | Save a file from a `url`, or click a `target` and catch the download | `path`, `into` |
| `net.httpRequest` | HTTP with the browser's cookies, user agent and proxy | `url`, `method`, `headers`, `body`, `into` |
| `data.set` / `regex` | Variables; regex with `group` and `all` | `name`, `value`, `pattern` |
| `data.appendFile` / `readFile` | Text files, e.g. one result per line | `path`, `text`, `lines` |
| `ext.runScript` | JS in the page: `async (vars, inputs) => {...}`; a returned object becomes variables | `script` or `file` |
| `ext.script` | JS in Weave, not the page: files, folders, CSV, JSON | `script` or `file` |
| `ext.exec` | Run a program or shell command (needs `--allow-exec`) | `command` + `args`, or `shell`; `json`, `into` |
| `ext.mcpCall` | Call a tool on another MCP server, over HTTP or as a local program | `url` + `token`, or `command` + `args`; `tool`, `arguments`, `op`, `into` |
| `flow.call` | Run another scenario on the same browser; its variables come back | `scenario`, `inputs`, `into` |
| `captcha.solve` | reCAPTCHA v2/v3, hCaptcha, Turnstile or an image, through a solving service; the token is put into the page | `kind`, `apiKey`, `service`, `target` |
| `otp.totp` | Code from an authenticator seed or `otpauth://` link | `secret`, `into` (default `otp`) |
| `otp.email` | Wait for a mail over IMAP and take the code or link from it | `host`, `user`, `password`, `from`, `subject`, `pattern` |
| `otp.smsNumber` / `otp.sms` | Rent a phone number, then wait for the SMS code | `service`, `apiKey`, `product`, `country` / `id` |
| `data.list` / `table` | Text lists (a line per item) and CSV tables shared by parallel jobs: take, add, find, update | `op`, `path`, `value` / `row`, `where`, `into` |
| `data.global` | Values and counters shared by every run in the process | `op` (`set`, `get`, `incr`, ...), `name`, `value` |
| `data.parse` | JSONPath on JSON; CSS or XPath on HTML or XML | `input`, `json` / `css` / `xpath`, `attr`, `all`, `into` |
| `data.text` | Spintax, random text, UUIDs, transliteration, case, replace, split, join, hashes, base64, arithmetic, dates | `op`, `input`, `into` |
| `data.fake` | A made-up person: name, login, e-mail, password, birthday, phone | `locale` (`en`, `uk`), `gender`, `domain`, `into` |
| `data.excelRead` / `excelWrite` | .xlsx, .xls and .ods in; .xlsx out | `path`, `sheet`, `rows`, `append`, `into` |
| `data.sql` | SQLite, PostgreSQL, MySQL/MariaDB queries | `url`, `query`, `params`, `into` |
| `data.sheets` | Google Sheets with a service account: read, append, update, clear | `op`, `spreadsheet`, `range`, `values`, `credentials` |
| `flow.loop` / `forEach` | Repeat a body `times` times, while a condition holds, or once per item | `times`, `while`, `items`, `as`; `body` edge |
| `flow.switch` | Jump by value | `value`, `cases` |
| `flow.if` / `retry` / `wait` / `end` | Branches, retries, pauses, results | `condition`, `max`, `ms` |

`examples/steps-tour.scenario.json` uses most of them against the offline test
site (`python3 -m http.server 8765 -d examples/site`, then
`weave run examples/steps-tour.scenario.json -i siteDir=$PWD/examples/site`).

`examples/data-tour.scenario.json` shows loops, switch and the data steps.

## Variables

Step fields take templates: `{{name}}` for a variable, `{{inputs.name}}` for
an input, `{{user.email}}` or `{{rows.0.name}}` for a part of one.

- **Inputs** are given when a run starts (run dialog, CSV row, CLI, API, MCP).
- **Variables** start with the values the scenario declares and are changed
  by steps (`into`, `data.set`, loop counters ...). Each job has its own.
- **Built-ins** are always there: `run.job` (job number, from 0),
  `run.attempt` (jobs started so far, from 1), `run.id`, `run.profile`,
  `run.scenario`, `run.step`, `run.startedAt`, `run.outDir`, `now`, `today`,
  `lastError` and `pageUrl`. A variable or input of the same name wins.

The editor's **Variables** tab lists all of them, with the steps that set and
read each name, and flags names that are read but never set. Typing `{{` in
any step field opens a list of the names.

## Loops and data

A loop step has a `body` edge to the first step of its body; the body's last
step points back to the loop step, and `next` runs when the loop is done.

```json
{ "id": "each", "type": "flow.forEach", "params": { "items": "{{rows}}", "as": "row" },
  "body": "open", "next": "report" },
{ "id": "open", "type": "browser.navigate", "params": { "url": "{{row.url}}" }, "next": "each" }
```

- `flow.forEach` `items`: a list, `"{{name}}"` naming a list variable (an
  object gives `{key, value}` items), or text with one item per line. The item
  goes to `as` (default `item`) and its number, from 0, to `index`.
- `flow.loop`: `times`, `while` (a condition, checked before each round) or
  both; the round number, from 1, goes to `counter` (default `loop`). It stops
  with an error after `max` rounds (default 100000).
- Jumping out of the body ends the loop; reaching the loop step again from
  outside starts it over. Loops nest.
- `flow.switch` renders `value` and jumps to `cases[value]`, or to `next`
  when no case matches.

Lists and tables are files, so they survive restarts and can be edited by
hand. Every job of a batch, and every run of `weave serve`, takes from them
under one lock per file, so two jobs never get the same line:

```json
{ "id": "acc", "type": "data.list", "params": { "op": "take", "path": "accounts.txt", "into": "login" },
  "onError": "noMore" }
```

`take` on an empty list fails the step, so `onError` can end the run. List
ops: `take`, `get` (`index` or `random`), `add` (`unique`, `first`), `count`,
`contains`, `remove`, `read`, `shuffle`, `clear`. Table ops (`where` is
`{"column": "value"}`): `take`, `get`, `add` (`row`: an object or a list of
them), `find` (`all`), `read`, `count`, `update` (`set`), `remove`, `clear`.

`data.sql` keeps a pool of connections per URL. `sqlite:data.db` is relative
to the output folder; `postgres://user:{{secret:db}}@host/db` and
`mysql://...` work the same way. Parameters fill `$1` (PostgreSQL) or `?`
(MySQL, SQLite). Queries give a list of rows; other statements give
`{rowsAffected, lastInsertId}`. Cast unusual column types (such as
PostgreSQL `numeric`) to text in the query.

`data.sheets` signs in with a Google service-account key: share the
spreadsheet with the account's e-mail, then give the key file as
`credentials` (or a secret holding the JSON, or set
`WEAVE_GOOGLE_CREDENTIALS`). `read` with `"header": true` gives objects
keyed by the first row; `append` with objects follows the sheet's header row.

## Targets

Steps that act on an element take a `target`. A string is a CSS selector;
an object says how else to find the element:

```json
"target": "#login"
"target": "xpath=//button[.='Sign in']"
"target": { "text": "Sign in" }
"target": { "role": "button", "name": "Sign in" }
"target": { "label": "Email address" }
"target": { "any": ["#login", { "role": "button", "name": "Sign in" }] }
"target": { "css": "input[name=q]", "frame": "iframe#search" }
"target": { "css": ".result", "nth": -1 }
```

- `text` matches visible text, `role` the ARIA role (given or implied by the
  tag: `button`, `link`, `textbox`, `checkbox`, `combobox`, `heading`, …) and
  the accessible name, `label` a form field by its `<label>`, `aria-label` or
  placeholder. They are case-insensitive substring matches unless
  `"exact": true`, and only see visible elements (`"visible": false` to
  include hidden ones; CSS and XPath see everything unless `"visible": true`).
- `any` is a fallback list: the first entry that finds something wins, so
  a scenario keeps working after one selector breaks.
- `nth` picks among several matches: 0 is the first, -1 the last.
- `frame` is a target for the `<iframe>` to look in; frames nest
  (`"frame": {"css": "iframe.inner", "frame": "#outer"}`). Chrome can
  isolate a cross-site frame in another process. Weave reports the
  [siteIsolation setting](#profiles) when it cannot reach that frame.
- CSS selectors also look inside open shadow roots when the page has no
  match, and `host >>> inner` finds `inner` in the shadow root of `host`.
- `{{templates}}` work inside targets.
- Steps that act on an element wait for it to appear, up to 10 s or the
  step's `timeoutMs`; `"wait": false` in params fails at once instead.

`examples/targets-tour.scenario.json` uses all of these against
`examples/site/targets.html` (serve `examples/site` on ports 8765 and 8766).

### Human-like input

Clicks, hovers, drags and typing go through Chrome's input events like a
real mouse and keyboard. By default the mouse moves along a curve that
speeds up and slows down, clicks near (not exactly at) the middle of the
element, and typing has an uneven rhythm with an occasional typo that is
corrected. Each profile gets its own stable "hand" (speed, typing pace,
typo rate) from its fingerprint seed. This makes runs slower: about 0.5 to
1 s per click and 70 to 150 ms per key.

Turn it off with `--no-human` on `weave run` / `weave batch`, or for one
step with `"human": false` in its params (or `true` to turn it on for one
step).

## Secrets

```sh
weave secret set proxy-pass          # asks for the value, so it stays out of shell history
weave secret list
weave profile create de-1 --preset win-chrome \
  --proxy "http://user:{{secret:proxy-pass}}@1.2.3.4:8080"
```

Scenarios and profiles say `{{secret:name}}`; the values live in
`secrets.json` (owner-only permissions; change with `--secrets` or
`WEAVE_SECRETS`) or in `WEAVE_SECRET_<NAME>` environment variables. Secret
values are replaced with `•••` in run reports and errors. The desktop app keeps
them in `~/Weave/secrets.json` and has a Secrets page; the REST API can set
and delete them but never returns values.

## Captchas

```json
{ "id": "solve", "type": "captcha.solve",
  "params": { "kind": "recaptchaV2", "apiKey": "{{secret:2captcha}}", "service": "2captcha" } }
```

`kind` is `recaptchaV2`, `recaptchaV3`, `hcaptcha`, `turnstile` or `image`.
`service` is `2captcha` (default), `anti-captcha`, `capsolver` or a URL of any
service with the same `createTask` / `getTaskResult` API. The site key and
callback are found on the page unless you pass `siteKey`; with `apply` (on by
default) the token goes into the response fields and the page's callback is
called. For `image`, `target` is the picture and `inputTarget` the box to type
the answer into. The answer is also kept in `{{captcha}}` (change with `into`).
Only tested against a stand-in service so far.

## Scripts, programs and reusable scenarios

`ext.script` runs JavaScript inside Weave (QuickJS), so it works without a
page: read a folder of exports, merge CSVs, keep running totals, prepare
data for the next steps. Changes to `vars` and a returned object become
variables. Relative paths start in the job's output folder. Both script
steps also accept `file` in place of `script` and look next to the saved
scenario first, then in the output folder.

By default, scenario file operations can use the job's output folder,
the saved scenario's own folder and **Data** (`--data-dir`, default
`data` for the CLI). Live sessions and inline scenarios have only their
own output folder and Data. Absolute paths and `~/` work inside these
folders. Named `flow.call` targets are looked up in the scenarios tree.
An explicit JSON path must be inside an allowed folder.

**Settings → Folders scenarios may use** grants read and write access to
additional folders for all workspaces running as the same OS user. The
list lives in `~/.weave/settings.json`. Admin access is required to view
or change it through the API. Changes apply to new runs and subsequent
live steps. For the example below, allow `/data/exports` and `/archive`.

Use `--allow-host-files` or `WEAVE_ALLOW_HOST_FILES=1` only for trusted
scenarios. It lifts file restrictions for the whole instance. The file
checks apply to paths handled by Weave. Programs launched with
`--allow-exec` have the OS user's permissions.

```js
const files = fs.list('/data/exports', '*.csv');          // name, path, size, modified, dir
const rows = files.flatMap((f) => csv.read(f.path));       // objects keyed by the header
csv.append('totals.csv', [{ day: new Date().toISOString().slice(0, 10), rows: rows.length }]);
fs.move('downloads/report.pdf', `/archive/${vars.account}.pdf`);
log('merged', rows.length);                                // goes to the run log and {{scriptLog}}
return { rows: rows.length };
```

Helpers: `fs.readText`, `readLines`, `readJson`, `writeText`, `appendText`,
`writeJson`, `list(dir, pattern)`, `glob`, `exists`, `stat`, `mkdir`, `copy`,
`move`, `remove` (files only); `csv.read`, `parse`, `stringify`, `write`,
`append` (writes the header once; options `delimiter`, `header`, `columns`);
`path.join`, `base`, `dir`, `ext`, `resolve`; `outDir`. Scripts are
synchronous and stop after `timeoutMs` (default 60 s).

`ext.exec` runs a program (`command` + `args`, no shell) or a `shell` line
(`sh -c` on macOS and Linux, `cmd /C` on Windows; for PowerShell use
`"command": "powershell", "args": ["-Command", "..."]`), in the run folder (or `cwd`), with optional `env` and `stdin`. The result is
`{{exec.code}}`, `{{exec.stdout}}`, `{{exec.stderr}}`, plus `{{exec.json}}`
with `"json": true`. A non-zero exit fails the step unless `allowFail`.
Because a shared scenario could run anything, `ext.exec` is off until you
start Weave with `--allow-exec` (or `WEAVE_ALLOW_EXEC=1`; for the desktop
app, an empty `~/Weave/allow-exec` file).

`flow.call` runs another scenario as one step, on the same browser and
profile: `"scenario": "lib/login"` finds `lib/login.scenario.json` in the
scenarios folder (or next to the file for `weave run`). It gets `inputs` and
its own variables; when it ends, `{{call.status}}`, `{{call.message}}` and
`{{call.variables.*}}` are set (change `call` with `into`). If it fails, the
step fails and its `onError` applies, unless `allowFail`. Calls nest up to 8
deep. `examples/scripts-tour.scenario.json` shows a call and a script.

## Webhooks

Add `webhook` to a run request or to a schedule's `run`, and Weave POSTs the
result when the run ends:

```json
"webhook": { "url": "https://hooks.example.com/weave", "onlyFailed": true,
             "headers": { "Authorization": "Bearer {{secret:hook-token}}" },
             "signingSecret": "{{secret:hook-key}}" }
```

A plain URL string works too. The body has `event` (`run.finished` or
`run.failed`) and `run` with the id, scenario, schedule, summary and each
job's status, message and variables (secrets masked). With `signingSecret`
the request carries `X-Weave-Signature: sha256=<HMAC of the body>`. Failed
deliveries are retried twice. Calling a webhook in the middle of a scenario
is `net.httpRequest` with `"asBrowser": false`.

## One-time codes

```json
{ "id": "2fa", "type": "otp.totp", "params": { "secret": "{{secret:shop-totp}}" } }
```

`otp.totp` takes the base32 seed or the whole `otpauth://` link from the QR
code (that also sets digits, period and SHA1/256/512). If the code has less
than `minValidSec` (3) seconds left, it waits for the next one.

```json
{ "id": "mail", "type": "otp.email", "timeoutMs": 120000,
  "params": { "host": "imap.gmail.com", "user": "me@gmail.com",
              "password": "{{secret:gmail-app-password}}",
              "from": "no-reply@shop.com", "pattern": "\\b(\\d{6})\\b" } }
```

`otp.email` polls the mailbox (`folder`, default `INBOX`; `pollMs` 5000) for
a mail that arrived after the step started, or up to `lookBackSec` (60)
before, and matches `from` / `subject`. It looks for `pattern` (default: 4 to
8 digits) in the subject, the text and then the HTML, so a pattern like
`https://shop\\.com/verify[^"]+` finds confirmation links too. The match goes
into `{{otp}}` (change with `into`), the sender and subject into `{{otpMail}}`.
Mail stays unread. Gmail and Outlook need an app password. Port 993 with TLS
by default; `"tls": false` uses plain port 143.

```json
{ "id": "rent", "type": "otp.smsNumber",
  "params": { "service": "5sim", "apiKey": "{{secret:5sim}}", "product": "telegram", "country": "england" } },
{ "id": "code", "type": "otp.sms",
  "params": { "service": "5sim", "apiKey": "{{secret:5sim}}", "id": "{{sms.id}}" } }
```

`otp.smsNumber` puts `{{sms.phone}}` and `{{sms.id}}` into variables. `otp.sms`
waits (`timeoutMs`, default 5 minutes) for the code, marks the order finished,
and on timeout cancels it so the service refunds it (`cancelOnTimeout`).
`service` is `5sim`, or the `handler_api.php` URL of any service that speaks
the old SMS-Activate protocol (Grizzly SMS, SMSHub and many others), with
that service's own `product` and `country` codes. `pattern` picks the code
out of the SMS text when the service doesn't.

## Cookies and storage

A profile keeps cookies, localStorage and IndexedDB in its own Chrome data
folder, so they last between runs. These steps move them in and out:

```json
{ "id": "load", "type": "browser.importCookies", "params": { "path": "/data/acc1-cookies.txt" } },
{ "id": "save", "type": "browser.exportCookies", "params": { "path": "acc1.json", "domain": "shop.com" } }
```

Import reads JSON from Cookie-Editor, EditThisCookie, DevTools or Playwright
(`storageState`), and Netscape `cookies.txt`; `cookies` takes a list or text
from a variable instead of a file. Export writes JSON, or Netscape when the
file ends in `.txt` (or `"format": "netscape"`), and without `path` puts the
list into `{{cookies}}`. `browser.clearStorage` takes `types` as DevTools
storage types (default: everything but cookies).

## Schedules

`schedules/nightly.schedule.json`:

```json
{
  "everyMinutes": 60,
  "run": { "scenario": "shop/login", "tag": "shop", "concurrency": 2 },
  "jobsCsv": "accounts.csv"
}
```

Use `"cron": "0 9 * * 1-5"` instead of `everyMinutes` for fixed times (local
time). `jobsCsv` is read at every start, relative to the schedules folder.
A schedule is skipped while its previous run is still going (`skipIfRunning`).
`weave serve` and the desktop app check schedules every 15 seconds; the app has
a Schedules page.

## Folders

Scenario names may have up to five folder parts, such as `shop/eu/login`,
saved as `scenarios/shop/eu/login.scenario.json`. Type the folder into the
file name box in the editor; the sidebar groups scenarios by folder.

### Tabs, opening and importing

Each scenario opens in its own tab, and tabs stay open while you visit Runs,
Profiles and the other pages. Open tabs and unsaved edits are remembered
between launches (`~/Weave/ui-state.json` in the desktop app,
`out/.ui-state.json` for `weave serve`); with nothing to restore the editor
opens the last scenario, or an empty one. Closing a tab with unsaved changes,
or quitting the app, asks whether to save. `Ctrl+S`/`Cmd+S` saves the open tab.

- **Open file…**, or dropping `.json` files on the window, opens each file in a
  new unsaved tab; save it to copy it into the scenarios folder.
- **Import folder…**, or dropping a folder, copies a scenario folder with its
  scripts and data (`.json`, `.js`, `.csv`, `.txt`, `.md`) into the scenarios
  folder, asking before it replaces anything.
- **Show** next to each folder in the sidebar (desktop app) opens it in Finder
  or the file manager.

### The scenario tree

The sidebar's **Scenarios** view shows each scenario as the root of what
belongs to it; sections appear when they have something in them:

- **Flow**: the graph, the script files its steps use (with the steps that use
  them; ↗ marks shared ones such as `lib/`, red marks missing ones) and the
  scenarios it calls.
- **Inputs**: names and defaults.
- **Files**: other files in the scenario's folder.
- **Results**: the files listed in the scenario's `outputs` (with row counts
  for CSV) and its last 10 runs with their output files.
- **Schedules** that run it.

Declare results in the scenario file, e.g. `"outputs": ["{{inputs.csvPath}}"]`
(templates use input defaults; also editable in the Scenario panel). Clicking a
script opens it in a panel next to the graph: **Show in graph** selects the
steps that use it, **Open as tab** gives it a full tab, and a script step's
**Edit script** button opens the same panel. Saving the scenario also saves the
script in the panel. **Files** switches to the plain folder view.

### Files, data and results

On macOS and Linux, Weave creates output and profile directories with
owner-only access (`0700`) and files with owner read and write access
(`0600`). This includes new scenario outputs in Data, scenario folders
and folders granted through Settings. Upgrading leaves existing permissions
unchanged. Chromium manages the files inside its private user-data folder.
Programs launched with `--allow-exec` manage their own permissions.

On Windows, files inherit access controls from their parent folder. Keep
the workspace under your Windows user profile and check the permissions of
any shared folders you grant to scenarios.

The sidebar shows three folders as trees: **Scenarios** (scenarios with their
scripts and data), **Data** (`~/Weave/data` in the desktop app, `--data-dir`
for `weave serve`; a good place for result CSVs) and **Run output** (what each
run wrote, newest first, read-only). Click any file to open it in a tab:

- `.js`, `.json`, `.md` and text files open in a code editor with syntax
  highlighting; save with the Save button or `Cmd+S`.
- `.csv` files open as a table with a filter and a row detail panel (Text
  switches to the raw file). Data and output tables refresh while a run adds
  rows.
- Images open as pictures.

In a finished run, each job lists the files it wrote and the files its
variables point at; click one to open it.

**Run** on an unsaved scenario reads **Save & Run…**: runs read the scenario and
its scripts from the scenarios folder, so it is saved first. Opening a lone
`.json` that uses script files says which files are missing; use Import
folder… to bring the whole folder.

## Recorder and debugger

In the editor, **Record…** opens a browser window at the page you give. Click
and type as usual; each action becomes a step (clicks, typing with the final
value, Enter and Escape, dropdowns, pages you open yourself). **Stop and add
steps** inserts them after the selected step, or before the end step.
Each target gets fallbacks: a CSS selector that prefers ids, `name`,
`data-testid` and similar attributes over fragile paths, plus the field's
label or the element's role and name or text when they are unique. Clicks
inside iframes name the frame too. Password fields become a `{{inputs.password}}` input and are
never stored.

**Pick** and **Test** under every target field in the step panel work on a
browser window: the paused debugger's, or a page browser the editor opens
the first time (it asks for the page and a profile). **Pick** outlines the
element under the mouse; click one and its target fills the field. **Test**
counts what each fallback finds and outlines the matches in the window.
Picking reaches same-origin frames; for cross-origin frames type the target
and use **Test**.

**Debug** opens a panel under the graph. Start it and a visible browser waits
before the start step. **Step** runs one step, **Continue** runs to the next
breakpoint (click the dot on the left of a step), **Restart** jumps back to the
start with the same browser. The current step glows, finished steps turn green
or red, and variables update after every step. Edits you make while paused are
used from the next step on, saved or not.

## Profiles

```sh
weave profile create kyiv --tags demo --locale uk-UA --timezone Europe/Kyiv --screen 1440x900
weave profile create berlin --tags demo --locale de-DE --timezone Europe/Berlin \
  --proxy "socks5://user:pass@1.2.3.4:1080"
weave profile list
weave run examples/whoami.scenario.json -p kyiv     # shows what pages see
```

Profiles live in `./profiles` (change with `--profiles-dir` or `WEAVE_PROFILES`).
Cookies and storage persist between runs in `profiles/<id>/user-data/`.

Choose login storage when creating a profile in the Profiles page, with
`weave profile create shop --storage private`, or with `"storage":{"mode":"private"}`
in REST or MCP. Private is the default on macOS and Windows and requests
the system credential store. Windows only offers Private. On Linux, Weave
uses `dbus-send` to detect a running Secret Service or KWallet 5/6 and
records the selected keyring. If detection fails, new profiles default to
Shareable with a warning. Request Private explicitly to fail instead.
A private profile needs its original keyring to reopen.

**Treat a Shareable folder like a password.** Anyone with a copy may be
able to use its signed-in accounts. Storage mode is fixed at creation.
Older profiles keep their original launch flags and appear as Legacy.

New profiles enable `siteIsolation` by default. If an automation needs to
reach into a cross-site iframe, turn isolation off only for trusted sites.
Use `--site-isolation false` at creation or run
`weave profile set-site-isolation shop false` while the profile is idle.
Use `true` to restore protection. Temporary sessions retain their previous
behavior.

While a profile is in use, Weave holds an OS lock on `profiles/<id>/.lock`.
The JSON record identifies the process, PID, run or session ID, scenario,
client source and start time. If another client tries to use the profile,
the error identifies the current holder. Close that session or stop the
run to release the profile. After a crash, retrying automatically reclaims
a lock with a confirmed dead PID, including old PID-only locks.

### Pinned browser versions

By default a profile runs your installed Chrome, which updates itself. To
keep a profile on a fixed version, download a Chrome for Testing build and
pin it:

```sh
weave browser available                 # current stable, beta, dev, canary
weave browser install stable            # or beta, a milestone (131), or 131.0.6778.204
weave browser list
weave profile create shop-1 --preset mac-chrome --browser-version 159.0.8154.107
weave run flow.scenario.json --browser-version 159   # without a profile
weave browser rm 131.0.6778.204
```

Builds go to `browsers/` next to the profiles folder (`~/Weave/browsers` in
the desktop app; change with `--browsers-dir` or `WEAVE_BROWSERS`). In a
profile manifest it is `"browser": { "version": "159.0.8154.107" }`; a
milestone like `"159"` uses the newest installed build of it. Pinned builds
show up to sites as Google Chrome. The desktop app's Profiles page lists,
downloads and removes builds, and the REST API has `GET/POST /browsers` and
`DELETE /browsers/{version}` (MCP: `list_browsers`, `install_browser`).

A pinned version keeps scenarios stable, but Chrome ships every four weeks:
a build a few months old is rare among real users and misses security
fixes. Move profiles to a newer build every month or two, after re-testing.

### Fingerprints and stealth

```sh
weave fingerprints                                   # mac-chrome, win-chrome, linux-chrome
weave profile create acc-1 --preset win-chrome --locale en-US --timezone America/New_York
weave run examples/fingerprint-check.scenario.json -p acc-1 -i url=https://example.com
```

A preset picks one believable machine (screen and pixel ratio, CPU cores,
memory, GPU, OS version) from a seed and writes it into `profile.json`, so the
profile stays the same machine on every run and you can see and edit what
sites will see. The user agent keeps `{chromeMajor}`, filled in with the real
browser's version at launch, so it never claims a Chrome the engine isn't.
`--preset` also works on `weave run` and `weave batch` without a profile.

Every browser gets these patches unless you pass `--no-stealth`:

- no `--enable-automation` switch and `navigator.webdriver` is `false`
- user agent, `navigator.platform`, client hints (`navigator.userAgentData`,
  `Sec-CH-UA-*`) and `Accept-Language` that agree with each other
- `hardwareConcurrency`, `deviceMemory`, screen and available screen size
- WebGL vendor and renderer
- small seeded noise on canvas and audio readouts, stable per profile
- `window.chrome` and the notifications permission as in a normal Chrome
- patched functions still print as `[native code]`

Set `timezone` and/or `locale` to `auto-from-proxy` and Weave looks up where
the proxy exits (through the proxy, at launch, cached per proxy) and sets the
time zone, language and geolocation to match. It uses ip-api.com by default;
point `WEAVE_GEOIP_URL` at your own service with the same JSON fields if you
prefer. A failed lookup stops the launch rather than show a mismatched time
zone.

Limits to know about: fonts and GPU rendering still come from the real
machine, so a Mac preset on a Linux server is easier to spot than a Linux
preset there (use `linux-chrome` in Docker). Web workers see the real values
for the JS-level patches. The recorder turns on the CDP Runtime domain, which
some sites can detect; it is only on while recording.

## Parallel runs

```sh
weave batch examples/local-form.scenario.json \
  --csv examples/emails.csv \
  -i url="file://$PWD/examples/site/form.html" \
  --tag demo -j 3 --out out/batch
```

One job per CSV row (or `--repeat N`), up to `-j` browsers at once. With
`--tag` or `--profiles a,b`, each job borrows a free profile from the pool.
Results go to `out/batch/job-<n>/` and `out/batch/batch-report.json`.

`--until-ok 50` keeps starting jobs, cycling through the rows, until 50
succeed (at most `--max-attempts`, by default 10 per wanted success).
`--min-free-mem 2048` and `--max-cpu 85` hold new jobs back while the
machine is short of memory or busy.

### Task manager

Runs started from the editor, REST or MCP are tasks you can steer while
they run:

- **Pause** starts no new jobs (running ones finish); **Resume** goes on.
  **Stop** ends the run once running jobs finish; **Cancel now** closes
  every browser at once.
- **Threads** can be raised or lowered at any time; fewer threads take
  effect as jobs end.
- `untilOk`, `maxAttempts`, `minFreeMemMb` and `maxCpuPercent` work as in
  `weave batch`.
- `weave serve --max-browsers 10` (or `WEAVE_MAX_BROWSERS`, or the field on
  the Runs screen) caps browsers across all runs; runs with a higher
  `priority` get free browsers first.
- The Runs screen shows live counters and a small screenshot of every
  running browser, updated after each step.
- Finished runs are kept in `out/.weave/history.db`, so the run list
  survives restarts.

## REST API

```sh
weave serve --scenarios-dir scenarios --out out          # http://127.0.0.1:7878
```

`weave --version` and the MCP handshake show the workspace version followed
by `+` and the Git description. The tag in that description is the nearest
release tag and can be older than the workspace version. REST exposes
`version` and `build` separately in `/api/v1/health` and `/api/v1/app/info`.
Builds without Git metadata report `unknown` for the revision.

| Method and path | What it does |
| --- | --- |
| `GET /api/v1/health` | Liveness, version and build identifier |
| `GET /api/v1/openapi.json` | OpenAPI 3.1 description of every call, for client generators and Swagger UI |
| `GET / POST /api/v1/keys`, `DELETE /api/v1/keys/{id}` | API keys (admin scope); POST `{"name": "...", "scopes": ["read", "run"]}` shows the key once |
| `GET /api/v1/steps` | Step catalogue |
| `GET /api/v1/steps/{type}` | Help and an example for one step, such as `page.evaluate` |
| `GET /api/v1/schema/scenario` | JSON Schema (also `/schema/profile`) |
| `GET /api/v1/scenarios` | List `scenarios/*.scenario.json` |
| `GET / PUT / DELETE /api/v1/scenarios/{name}` | Read, validate and save, delete; `name` may contain folders (`shop/login`) |
| `POST /api/v1/validate` | Check a scenario body without saving |
| `POST /api/v1/runs?wait=60` | Start a run (see below); `wait` blocks up to N seconds |
| `GET /api/v1/runs?scenario=x&limit=50`, `GET /api/v1/runs/{id}?wait=30` | Run list (with history) and status with per-job results |
| `POST /api/v1/runs/{id}/cancel` | Stop a run now, closing its browsers |
| `POST /api/v1/runs/{id}/pause` / `resume` / `stop` | Pause, resume, or end once running jobs finish |
| `PATCH /api/v1/runs/{id}` | Change `threads` or `priority` while running |
| `GET /api/v1/runs/{id}/previews`, `GET /api/v1/runs/{id}/jobs/{job}/preview` | Running jobs, and a small JPEG of each |
| `GET / PUT /api/v1/system` | Free memory, CPU, browsers in use; set `maxBrowsers` |
| `GET /api/v1/events?run=<id>&steps=false` | Server-sent events: `run` (started, changed, finished) and `step` |
| `GET / POST /api/v1/profiles`, `GET /api/v1/profiles/{id}` | Profiles |
| `GET /api/v1/profile-storage` | Available storage modes and fallback warning. Profile creation returns any fallback warning in `X-Weave-Warning`. |
| `PUT /api/v1/profiles/{id}/site-isolation` | Admin only. Send `{"siteIsolation":true}` or `{"siteIsolation":false}`. |
| `POST /api/v1/sessions` | Open a live browser: `{"url": "...", "profile": "kyiv", "headed": true}` |
| `POST /api/v1/sessions/{id}/steps` | Run one step, get variables plus a page snapshot |
| `GET / DELETE /api/v1/sessions/{id}` | Snapshot, close |
| `POST / GET / DELETE /api/v1/sessions/{id}/record` | Start recording, peek, stop and get steps |
| `POST / GET / DELETE /api/v1/sessions/{id}/pick` | Start the element picker, poll for the picked target, stop |
| `POST /api/v1/sessions/{id}/test-target` | `{"target": ...}`: matches per fallback, outlined in the window |
| `POST /api/v1/debug` | Start the step debugger: `{"scenario": "form", "inputs": {...}, "headed": true}` |
| `POST /api/v1/debug/{id}/step`, `/continue`, `/goto` | Body `{"breakpoints": [...], "step": "...", "scenarioJson": {...}}` (all optional) |
| `GET / DELETE /api/v1/debug/{id}` | Debugger state, close |
| `GET /api/v1/fingerprints` | Fingerprint presets |
| `GET / POST /api/v1/browsers`, `DELETE /api/v1/browsers/{version}` | Pinned browser builds; install with `{"version": "stable", "wait": true}` |
| `GET /api/v1/secrets`, `PUT / DELETE /api/v1/secrets/{name}` | Secret names; set with `{"value": "..."}` |
| `GET /api/v1/schedules`, `GET / PUT / DELETE /api/v1/schedules/{name}` | Schedules with next and last run; PUT returns the next 3 times |
| `POST /api/v1/schedules/{name}/run` | Start a schedule now |

Run request:

```json
{
  "scenario": "form",
  "inputs": { "url": "file:///path/to/form.html" },
  "jobs": [{ "email": "a@x.test" }, { "email": "b@x.test" }],
  "tag": "demo",
  "concurrency": 4,
  "untilOk": 10,
  "priority": 1
}
```

`scenarioJson` instead of `scenario` runs an inline scenario.

## Access from other computers: API keys and HTTPS

Without keys or a token, `weave serve` answers only this computer (it also
refuses requests whose `Host` isn't localhost, so web pages can't reach it
through DNS tricks). To let other machines, scripts and AI agents in:

```sh
weave key create claude --scopes read,run,write   # prints the key once
weave key list
weave key rm <id>
weave serve --addr 0.0.0.0:7878 --tls-cert cert.pem --tls-key key.pem
```

Keys are also managed on the **API keys** page of the editor. Send a key as
`Authorization: Bearer wv_...`, or as `?key=wv_...` for clients that only
take a URL. Only a SHA-256 fingerprint is stored (`api-keys.json`, or
`--api-keys` / `WEAVE_API_KEYS`). Scopes:

| Scope | Allows |
| --- | --- |
| `read` | Reading scenarios, runs, logs, profiles, schedules, files |
| `run` | Starting and steering runs, live sessions, the debugger |
| `write` | Saving and deleting scenarios, schedules, profiles, files; browser builds |
| `admin` | Everything, including keys, secrets and the browser limit |

`--token` still works as one full-access key. Once a key or token exists,
the web editor asks for one and keeps it in that browser.

HTTPS: `--tls-cert` and `--tls-key` take PEM files, such as those from
Let's Encrypt, `tailscale cert`, Caddy or `mkcert`. Send keys only over
HTTPS (or a private network such as Tailscale), since anyone who sees a key
can use it.

## MCP server (AI agents)

Call `get_capabilities` first with a key that has `read` access. Trust
the running instance over web documentation. It reports `version`,
`buildCommit`, `schemaVersion`, `documentationVersion` and `serverMode`
(`desktop`, `serve` or `stdio-standalone`). The workspace folders are in
`directories`. Only admins see additional Settings grants in
`directories.allowedFolders`.

Check both `features` and your effective `scopes`. For example, `exec`
reports whether the server allows programs in scenarios. Starting a run
still requires `run` access. `hostFiles` means unrestricted host file
access. `outputs` and `flowLoop` indicate scenario support. `liveProgress`
is currently false. `profileManagement` covers profile editing, inspection,
manual sign-in, sign-in checks and manual cleanup. Use `tools/list` to see
which tools your key can call. Automatic after-run cleanup is inactive.

Use `list_step_types` to find a step, then call `get_step_help` with
`{"type":"page.evaluate"}` or another exact step type. The response
covers parameter types, where the step runs, where results go, whether
`timeoutMs` applies and a JSON example. Replace the example’s step IDs
and outgoing edges to fit your scenario. Read `weave://steps` for the
full catalogue with the same details.

- Scenarios: `get_scenario_schema`, `list_step_types`, `get_step_help`, `list_scenarios`,
  `get_scenario`, `scenario_overview`, `write_scenario`, `delete_scenario`,
  `validate_scenario`.
- Runs: `run_scenario`, `get_run`, `list_runs`, `cancel_run`, `control_run`,
  `run_previews`, `job_preview` (a picture), `system`.
- Live browser: `open_session`, `session_step`, `session_snapshot`,
  `list_sessions`, `test_target`, `start_recording`, `stop_recording`,
  `close_session`, `debug_start`, `debug_step`, `debug_continue`,
  `debug_goto`, `debug_state`.
- Profiles, schedules, browsers and secrets: `list_profiles`, `get_profile`,
  `get_profile_schema`, `create_profile`, `update_profile`, `inspect_profile`,
  `open_profile_for_login`, `check_profile_signin`, `clean_profile`, `list_fingerprint_presets`,
  `list_schedules`, `get_schedule`, `write_schedule`, `delete_schedule`,
  `run_schedule_now`, `list_browsers`, `install_browser`, `remove_browser`,
  `list_secret_names`, `set_secret`, `delete_secret`.
- Files: `list_files`, `read_file`, `write_file`.

Results are structured JSON (`structuredContent`), and every tool declares
its output schema. With a key, an agent sees only the tools its scopes
allow. Resources: `weave://schema/scenario`, `weave://schema/profile`,
`weave://steps`, `weave://scenarios/{name}`, `weave://runs/{id}`,
`weave://runs/{id}/log` and `weave://files/{root}/{path}`.

The guide ships with the binary. Read `weave://docs/guide/README.md` for
the index or open a page such as `weave://docs/guide/04-targets.md`.
Builds that include the optional agent skill also provide
`weave://docs/skill` and the `weave-workflow` prompt. These resources and
the prompt require the `read` scope.

An agent can open a live session, try steps while reading the page snapshot
(which lists clickable elements with CSS selectors), then save what worked with
`write_scenario`. After that the scenario runs without an LLM.

Over HTTP: `weave serve` exposes Streamable HTTP at `/mcp`
(`https://your-host:7878/mcp` with keys and TLS).

From Claude on another computer:

- **Claude Desktop or claude.ai, custom connector** (Customize > Connectors >
  Add custom connector): enter `https://your-host/mcp?key=wv_...` with
  "No sign-in", or the plain URL with an `authorization: Bearer wv_...`
  request header where your plan offers request headers. Anthropic's
  servers make these calls, so the address must be reachable from the
  internet (a domain with a real certificate, or a tunnel).
- **Claude Desktop on your network** (`claude_desktop_config.json`), through
  the `mcp-remote` bridge:

  ```json
  {
    "mcpServers": {
      "weave": {
        "command": "npx",
        "args": ["mcp-remote", "https://weave.lan:7878/mcp",
                 "--header", "Authorization: Bearer ${WEAVE_KEY}"],
        "env": { "WEAVE_KEY": "wv_..." }
      }
    }
  }
  ```

  With a self-made certificate (mkcert), also set `NODE_EXTRA_CA_CERTS` to
  its root certificate in `env`.
- **Claude Code**: `claude mcp add --transport http weave https://weave.lan:7878/mcp --header "Authorization: Bearer wv_..."`.

On the same computer, stdio needs no key, e.g. Claude Desktop
(`claude_desktop_config.json`):

```json
{
  "mcpServers": {
    "weave": {
      "command": "/Users/you/programm/zenno-weave/target/release/weave",
      "args": ["mcp",
               "--scenarios-dir", "/Users/you/programm/zenno-weave/scenarios",
               "--out", "/Users/you/programm/zenno-weave/out",
               "--profiles-dir", "/Users/you/programm/zenno-weave/profiles"]
    }
  }
}
```

### Calling other MCP servers from a scenario

`ext.mcpCall` lets a scenario use any MCP server's tools:

```json
{ "id": "ask", "type": "ext.mcpCall", "next": "use",
  "params": { "url": "https://tools.example/mcp", "token": "{{secret:tools-key}}",
              "tool": "lookup", "arguments": { "q": "{{query}}" }, "into": "found" } }
```

The result variable holds `isError`, `text`, `json` (the structured
result, or the text parsed as JSON) and `content`. `op: "list"` lists the
server's tools instead. `command` + `args` start a local MCP server program
instead of `url` (needs `--allow-exec`). A tool error fails the step unless
`allowFail` is true. Default timeout 120 s (`timeoutMs`).

## Docker (headless Ubuntu servers)

```sh
docker build -t weave .
docker run --rm -v "$PWD:/work" weave run examples/local-form.scenario.json \
  -i url=file:///work/examples/site/form.html --out out

# API server inside Docker: bind to all interfaces, so a token or key is required
docker run --rm -p 7878:7878 -v "$PWD:/work" weave serve --addr 0.0.0.0:7878 --token change-me
```

## Tests

```sh
cargo test --all                      # unit tests, fake browser
cargo test -p weave-exec -- --ignored # end-to-end in a real Chrome
```

On Linux as root or in containers, set `WEAVE_NO_SANDBOX=1`.

## Layout

```
crates/
  weave-schema/   file formats, JSON Schema, validation
  weave-exec/     scenario runner and expression language
  weave-browser/  BrowserDriver trait + Chrome (CDP) driver
  weave-profiles/ profile store and locking
  weave-sched/    parallel batch runner
  weave-server/   REST API + MCP server
  weave-cli/      the `weave` command
  weave-desktop/  Tauri desktop app (not in the default build)
ui/               React visual editor (served by the engine)
examples/         sample scenarios and an offline test page
schema/           generated JSON Schemas (weave schema > schema/scenario.schema.json)
```

## Scenario format in one minute

```json
{
  "formatVersion": 1,
  "name": "Example",
  "inputs": { "url": { "type": "string", "required": true } },
  "start": "open",
  "steps": [
    { "id": "open", "type": "browser.navigate", "params": { "url": "{{inputs.url}}" }, "next": "read" },
    { "id": "read", "type": "page.extract", "params": { "target": { "css": "h1" }, "into": "heading" }, "next": "done" },
    { "id": "done", "type": "flow.end", "params": { "message": "{{heading}}" } }
  ]
}
```

Licence: not decided yet. All rights reserved until then.

## License

Apache-2.0, see [LICENSE](LICENSE).
