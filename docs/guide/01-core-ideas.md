# 1. Core ideas

Weave drives a real Chrome browser for you: it opens pages, clicks, types,
reads what is on the page and saves results. You describe the work once as
a **scenario**, then run it as many times as you like, in parallel, under
different identities.

## Scenario

A scenario is one task, such as "log in to a shop and download the invoice".
It is saved as a JSON file in the scenarios folder (`~/Weave/scenarios` in the
desktop app), for example `shop/invoice.scenario.json`. You build it in the
visual editor; the file is plain text, so it can be copied, sent, kept in
git or written by an AI agent.

## Step

A scenario is made of **steps**. Each step does one thing: open an address,
click a button, type text, read a value, wait, make a decision. Each step has:

- an **id**, its name in this scenario (`open`, `login`, `readPrice`)
- a **type**, what it does (`browser.navigate`, `input.click`, `flow.if`)
- **params**, its settings (the address to open, the button to click)
- **edges**, arrows to the step that runs next

Step types are grouped by their first word:

| Group | What it is for |
| --- | --- |
| `browser` | Pages and tabs: open an address, go back, tabs, cookies |
| `input` | Mouse and keyboard: click, type, press keys, hover, scroll, drag, upload files |
| `page` | Read the page: text, screenshots, saving, running JavaScript |
| `net` | HTTP requests and downloads |
| `data` | Variables, files, lists, tables, Excel, SQL, Google Sheets, text tools, made-up people |
| `flow` | Order of steps: if, switch, loops, retries, waits, calling other scenarios, the end |
| `ext` | Your own JavaScript and programs |
| `captcha`, `otp` | Captcha solving and one-time codes (authenticator, e-mail, SMS) |

## Edges: what runs next

Steps are joined by arrows. Most steps have a **next** arrow. Some have more:

- **on error**: where to go if the step fails (otherwise the job stops with an error)
- `flow.if`: **then** and **else**
- `flow.loop` and `flow.forEach`: **body**, the steps to repeat
- `flow.switch`: one arrow per case
- `flow.retry`: **onExhausted**, when retries run out

The **start step** (marked ▶ in the graph) runs first. A job ends at a
`flow.end` step, or at a step with no next arrow.

## Job and run

A **job** is one pass through the scenario in one browser. A **run** is one
or more jobs started together. A run of 100 jobs with 5 threads keeps up to 5
browsers working at once until all 100 jobs are done. Each job usually gets
different data: one row of a CSV file, or the next line of a shared list.

## Profile

A **profile** is a saved browser identity: its own cookies and logins, its
own proxy, and a fingerprint (screen, language, time zone, user agent and
more) that stays the same every time. Give a run a group of profiles and
each job borrows a free one, so two jobs never use the same identity at
once. See [Profiles](09-profiles.md).

## Variables and inputs

Steps pass data to each other through **variables**: a step reads the
price into `price`, a later step writes `{{price}}` into a file. **Inputs**
are values given when a run starts, such as a login or a search phrase.
See [Variables and inputs](05-variables.md).

Next: [Your first scenario](02-first-scenario.md)
