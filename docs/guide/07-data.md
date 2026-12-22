# 7. Working with data

Every `data` step is described in the editor's step list (click it to see
its help). This page shows what to use when.

## Where files go

A relative path such as `results.csv` is inside the job's own output folder
(`out/run-…/job-3/`), so parallel jobs never write over each other. For a
file all jobs and runs share, use the **Data** folder, for example
`~/Weave/data/accounts.txt`. A saved scenario can also use its own folder.
Live sessions and inline scenarios have no scenario folder.

For another location, open **Settings → Folders scenarios may use**.
Enter one existing folder per line and save. Absolute paths and `~/…`
work inside allowed folders. Each grant lets scenarios in every workspace
for your OS user read, change and delete files in that folder and its
subfolders. Remove a line and save to revoke access for future runs.
The list is stored in `~/.weave/settings.json` on the computer running Weave.

These checks include uploads, downloads, local file URLs, scripts, cookie
files and databases. SQLite blocks secondary files opened by `ATTACH` or
`VACUUM INTO`. Only use `--allow-host-files` for a trusted instance because
it gives every scenario unrestricted file access.

## Accounts and other work lists: `data.list`

A list is a text file with one item per line. Many jobs can take from the
same list at once and never get the same line.

| Op | Does |
| --- | --- |
| `take` | Removes the first line and gives it to you (`random`: a random one) |
| `get` | Gives a line without removing it (`index`, or `random`) |
| `add` | Adds a line at the end (`unique`: skip if already there) |
| `count`, `contains`, `remove`, `read`, `shuffle`, `clear` | What they say |

Typical pattern: `take` an account at the start; on success `add` it to
`done.txt`; on error `add` it back, or to `bad.txt`. `take` on an empty list
fails, so its **on error** arrow can end the job cleanly.

## Tables: `data.table`

The same for CSV files, row by row: `take`, `get`, `add` (**row** as an
object), `find` and `update` with **where** such as `{"status": "new"}`,
`count`, `remove`, `clear`. Rows come back as objects: `{{row.email}}`.

## Values shared by all jobs: `data.global`

A named value every job and run sees while Weave runs: `incr` a counter of
accounts made today, `setIfMissing` a start time, `get` it back.

## Plain text files

- `data.appendFile` adds a line to a file, e.g. `{{email}};{{password}}`.
- `data.readFile` reads a file into a variable (`lines`: as a list).

## Excel, SQL and Google Sheets

- `data.excelRead` reads `.xlsx`, `.xls` or `.ods` into a list of rows;
  `data.excelWrite` writes rows to `.xlsx` (`append` to add).
- `data.sql` runs a query on SQLite (`sqlite:data.db`), PostgreSQL or MySQL.
  Selects give rows; other statements give how many rows changed. Put values
  in **params** rather than into the query text.
- `data.sheets` reads and writes Google Sheets with a service account. Share
  the sheet with the account's e-mail and give its key as **credentials**.

## Pulling values out of text: `data.parse` and `data.regex`

- `data.parse` takes JSON (with a JSONPath such as `$.items[0].price`) or
  HTML/XML (with **css** or **xpath**). Use it on `{{response.body}}` after
  `net.httpRequest`, or on page HTML.
- `data.regex` finds text with a regular expression (`group` for a part,
  `all` for every match).

## Text tools: `data.text`

One step, many **op**s: `spin` (spintax `{Hi|Hello} there`), `random`
(random text, choose **chars** and **length**), `number` (between **min**
and **max**), `uuid`, `translit` (Cyrillic to Latin), `upper`, `lower`,
`title`, `trim`, `length`, `replace`, `split`, `join`, `substring`,
`between`, `base64`, `urlencode`, `md5`, `sha256`, `math` (`{{price}} * 1.2`),
`now` (date in a format).

## Made-up people: `data.fake`

Makes a believable person in `{{person}}`: `firstName`, `lastName`,
`fullName`, `login`, `email`, `password`, `birthday`, `phone` and more.
**locale** `en` or `uk`, **gender**, and **domain** for the e-mail.

## HTTP without a page: `net.httpRequest`

Sends a request with the browser's cookies, user agent and proxy, so it
looks like the browser itself. The result is `{{response.status}}`,
`{{response.headers}}` and `{{response.body}}`. `net.download` saves a file.

## Your own code

- `ext.script`: JavaScript that runs inside Weave, with helpers for files,
  folders and CSV. Whatever it returns becomes variables.
- `ext.runScript`: JavaScript that runs in the page.
- `ext.exec`: runs a program or shell command. Off unless Weave is started
  with `--allow-exec` (for the app: an empty file `~/Weave/allow-exec`).

Next: [Running many jobs](08-running.md)
