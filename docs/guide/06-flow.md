# 6. Decisions, loops and errors

The arrows between steps decide what runs next. The `flow` steps add
decisions, repeats and pauses.

## If

`flow.if` checks a **condition** and follows **then** when it holds, **else**
when it doesn't.

A condition compares two things:

| Condition | True when |
| --- | --- |
| `price > 100` | the variable `price` is more than 100 |
| `status == "ok"` | `status` is the text `ok` |
| `status != "ok"` | it isn't |
| `title contains "Sale"` | `title` has `Sale` in it |
| `count >= 3`, `count <= 3`, `count < 3` | number comparisons |
| `loggedIn` | `loggedIn` is `true`, a number other than 0, or non-empty text, list or object |

Names are written without braces here; text goes in quotes. One comparison
per `flow.if`; for "A and B", chain two `flow.if` steps.

> 📷 **Screenshot:** a flow.if diamond with its then and else arrows.

## Switch

`flow.switch` picks one of many paths by a value. Set **value** (for
example `{{status}}`) and **cases**, a list of value → step:
`{"ok": "save", "banned": "giveUp", "captcha": "solve"}`. In the graph each
case gets its own arrow. A value with no case follows **else**, or **next** when there is no else.

## Loops

A loop step has a **body** arrow to the first step to repeat. The last step
of the body points back to the loop step. When the loop is done, it follows
**next**.

```
         ┌──────── body ────────┐
 [loop] ─┤                      ▼
   ▲     │                  [step A] → [step B]
   │     └─ next → (after the loop)       │
   └──────────────────────────────────────┘
```

> 📷 **Screenshot:** a flow.forEach hexagon with its body steps and the arrow back.

- **flow.loop** repeats a number of **times**, or **while** a condition
  holds (checked before each round), or both. The round number, from 1, is in
  `{{loop}}` (rename it with **counter**). It stops with an error after
  **max** rounds (100000 unless set), so a wrong condition can't run forever.
- **flow.forEach** runs the body once per item of a list. **items** is a
  list variable (`{{rows}}`), or text with one item per line. The current
  item is `{{item}}` and its position, from 0, `{{index}}` (rename with **as**
  and **index**). With table rows, use `{{item.email}}` and so on.

Leaving the body by another arrow ends the loop. Loops can be nested.

## Retry

`flow.retry` jumps back to an earlier step (**goto**) up to **max** times
(3 unless set), counting in the variable **counter**. When the tries run out
it follows **onExhausted**. Typical use: a login that sometimes fails.

```
[login] ──on error──▶ [retry: goto login, max 3] ──onExhausted──▶ [end: error]
```

## Errors

Any step can fail: an element is missing, a site doesn't answer, a value is
wrong. Then:

1. If the step has an **on error** arrow, the job goes there. `{{lastError}}`
   holds the message.
2. Otherwise, if the scenario has **on any error, go to** set (side panel
   with nothing selected), the job goes there.
3. Otherwise the job stops with status *error*.

A shared error path usually logs the problem, saves a screenshot, puts the
account back into a list, and ends with `flow.end` status `error`.

## Ending a job

`flow.end` finishes the job. **status** is `ok` (default) or `error`;
**message** is shown in the run results, e.g. `Bought {{item}} for {{price}}`.
In the graph it is a circle: green for ok, red for error.

## Waiting

`flow.wait` pauses for **ms** milliseconds (1000 = 1 second). To wait for
something on the page, `browser.waitFor` is better: it goes on as soon as the
element is there. Click, type and the other element steps already wait for
their own element.

## Calling another scenario

`flow.call` runs another scenario as one step, in the same browser. Good for
pieces many scenarios share, like logging in: keep it as `lib/login` and call
it with **scenario** `lib/login` and **inputs** `{"email": "{{email}}"}`.
Afterwards `{{call.status}}`, `{{call.message}}` and `{{call.variables.x}}`
hold its results.

Next: [Working with data](07-data.md)
