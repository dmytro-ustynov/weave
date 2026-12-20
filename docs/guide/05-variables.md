# 5. Variables and inputs

Steps share data through named values. You put a value into a param by
writing its name in double braces: `{{price}}`. Weave replaces it with the
value when the step runs.

## Three kinds of names

| Kind | Where it comes from | How to write it |
| --- | --- | --- |
| **Input** | Given when a run starts: the run dialog, a CSV row, a schedule, the API | `{{inputs.email}}` |
| **Variable** | Set by steps while the job runs; may have a starting value | `{{price}}` |
| **Built-in** | Always there, filled by Weave | `{{run.job}}`, `{{today}}` |

Each job has its own variables. Two jobs running at once never see each
other's values. (To share a value between jobs, use `data.global` or a shared
list, see [Working with data](07-data.md).)

## The Variables tab

Click **Variables** in the toolbar to see every name the scenario uses.

> 📷 **Screenshot:** the Variables tab with inputs, variables, set-by-steps and built-in tables.

- **Inputs**: add, rename or remove inputs; pick a type (`string`, `number`,
  `boolean`, `secret`, `list`, `object`), mark it required, give a default
  and a description. Required inputs must be filled before a run starts.
  The run dialog shows these fields.
- **Variables**: declared variables with their starting value and a
  description. Every job starts with these values.
- **Set by steps**: names that steps create without a declaration, for
  example the `into` of an extract step. Click **declare** to give one a
  starting value and a description. A name shown as *nothing sets it* is
  read somewhere but never set: often a typo.
- **Built-in**: the values below.
- **set by** / **read by** list the steps; click one to jump to it in the graph.

Renaming a name here doesn't change the steps that use it; fix those too.

## Typing `{{` in a field

In any param, log or target field, type `{{` and a list opens with every
name you can use there: inputs, variables, names steps set, and built-ins.
Keep typing to filter. Use the arrow keys and Enter (or click) to insert.
Inputs are inserted as `inputs.name`.

> 📷 **Screenshot:** the `{{` list open in a param field.

## How steps set variables

- Most steps that produce something have an **into** param: the name to
  store the result under. `page.extract` with **into** `title` sets `title`.
- `data.set` sets a variable to a value: **name** `count`, **value** `0`.
  Numbers, `true`/`false`, `[lists]` and `{objects}` keep their type.
- Some steps have a default name when **into** is empty: `data.fake` →
  `person`, `net.httpRequest` → `response`, `otp.totp` → `otp`. The step's
  help (click it in the step list) says which.
- Loops set their own: `flow.loop` sets `loop` (the round, from 1);
  `flow.forEach` sets `item` and `index` (both can be renamed).
- Scripts (`ext.script`, `ext.runScript`) can set any variable.

## Reading parts of a value

Values can be lists and objects. Use dots to reach inside:

- `{{person.email}}`: the `email` field of `person`
- `{{rows.0.name}}`: the `name` of the first row (counting from 0)
- `{{response.status}}`, `{{response.body}}`: an HTTP response

## Built-in values

| Name | Value |
| --- | --- |
| `run.job` | Job number in this run, from 0 (also the name of its `job-N` folder) |
| `run.attempt` | How many jobs the run has started so far, this one included, from 1 |
| `run.id` | The run's id |
| `run.profile` | The profile this job runs under (empty without one) |
| `run.scenario` | The scenario's name |
| `run.step` | The step running now |
| `run.startedAt` | When the job started, e.g. `2026-12-19 11:28:42` |
| `run.outDir` | The job's output folder |
| `now` | The current date and time |
| `today` | The current date, e.g. `2026-12-19` |
| `lastError` | The message of the last error (useful on an error path) |
| `pageUrl` | The address after the last `browser.navigate` |

A variable or input with the same name wins over a built-in.

## Secrets

Never type passwords and API keys into a scenario. Save them on the
**Secrets** page and write `{{secret:name}}`. Secret values are hidden as
`•••` in reports and logs. See [Schedules, secrets and outside services](11-automation.md).

## Empty and missing names

If a param uses a name that doesn't exist, the step fails with an error
saying which name is missing. In a **log** line, a missing name skips the
line; write `{{name?}}` to allow it to be empty.

Next: [Decisions, loops and errors](06-flow.md)
