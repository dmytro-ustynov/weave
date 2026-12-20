# 4. Finding elements on a page

Steps that act on a page element (click, type, hover, read text, wait for)
have a **target** param that says which element. Most of the time you don't
write it by hand: **Pick** it, or **Record** your clicks.

## Pick and Test

Under every target field in the side panel:

- **Pick** opens a browser window (the first time it asks which page to open
  and which profile to use). Move the mouse over the page: the element under
  it is outlined. Click it and the field is filled.
- **Test** checks the current target on that window: it says how many
  elements each part of the target finds and outlines them.

> 📷 **Screenshot:** a page in the pick window with an element outlined, and the filled target field next to it.

If the debugger is paused, Pick and Test use its browser, so you can pick
elements on a page you reached by running steps.

## Record

**Record…** opens a browser at an address you give. Click and type as
usual. Each action becomes a step: clicks, typing (with the final value),
Enter and Escape, dropdown choices, pages you open yourself. **Stop and add
steps** inserts them after the selected step.

Recorded targets come with fallbacks, so they survive small page changes.
Password fields become a `{{inputs.password}}` input; the password itself is
never saved.

> 📷 **Screenshot:** the recording bar over the graph while recording.

## Writing targets yourself

A plain text target is a **CSS selector**:

| Target | Finds |
| --- | --- |
| `h1` | the first `<h1>` heading |
| `#login` | the element with `id="login"` |
| `.price` | the first element with class `price` |
| `input[name=email]` | the input whose name is `email` |
| `xpath=//button[.='Sign in']` | an XPath |

Or describe the element the way a person would, as an object:

| Target | Finds |
| --- | --- |
| `{"text": "Sign in"}` | an element showing the text "Sign in" |
| `{"role": "button", "name": "Sign in"}` | a button named "Sign in" |
| `{"label": "Email address"}` | the form field with that label or placeholder |

Matching on text, role and label ignores case and accepts part of the text,
unless you add `"exact": true`. These find visible elements only.

More options:

- **Fallbacks**: `{"any": ["#login", {"text": "Sign in"}]}` tries each in
  order and uses the first that finds something. Good for sites that change.
- **Which one**: `{"css": ".result", "nth": 2}` picks the third match;
  `-1` is the last.
- **Inside a frame**: `{"css": "input", "frame": "iframe#payment"}`.
- **Variables**: `{"text": "{{productName}}"}` works too.

## Waiting for elements

Steps that act on an element (click, type, hover, select, upload, drag,
scroll to, extract) wait for it to appear: they check every 0.1 s for up to
10 seconds, so pages that load parts late just work. Change the wait with
the step's **timeout (ms)**, or add the param `wait` = `false` to fail at
once (handy for "is this there?" checks with an **on error** arrow).

`browser.waitFor` is still useful to wait for something you don't act on,
such as a "saved" message.

When a step fails, its **on error** arrow says where to go; without one, the
job stops. The debugger shows what the page looked like at that moment. See
[Decisions, loops and errors](06-flow.md) and [Debugging](10-debugging.md).

## Human-like input

Clicks, typing and mouse moves go through real input events. By default the
mouse moves along a curve, clicks near the middle of the element, and typing
has an uneven rhythm with an occasional corrected typo. That makes runs
slower but looks like a person. Turn it off for one step with the param
`human` = `false`.

Next: [Variables and inputs](05-variables.md)
