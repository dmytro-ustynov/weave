# 10. Debugging

## Step by step

Save the scenario before debugging scripts that live beside it. The debugger
uses the saved folder for relative script files even when the graph has
unsaved edits. A new, unsaved scenario has no scenario folder.

Click **Debug** in the toolbar. A panel opens under the graph.

> 📷 **Screenshot:** the debug panel paused on a step, with the step glowing and variables listed.

1. Fill in inputs if the scenario has any, then start. A visible browser
   opens and waits before the start step.
2. **Step** runs the highlighted step and stops at the next one.
3. **Continue** runs until the next breakpoint. Click the dot at the left of
   a step to set a breakpoint there.
4. **Restart** goes back to the start step, keeping the same browser and
   variables.
5. The panel shows every variable after each step. Finished steps turn green
   or red; the current one glows.

You can change steps while paused; the change is used from the next step
on, saved or not. **Pick** and **Test** under target fields work on the
debugger's browser, so you can fix a target on the exact page that failed.

## Reading a failed run

Open the run on the **Runs** page and unfold a red job:

- the step table shows each step, its time and its result; the failed one
  has the error message
- **Variables** shows the values at the end; `lastError` holds the error
- files the job wrote are listed and open with a click

Set **on any error, go to** with a screenshot (in the scenario's JSON:
`"onError": {"screenshot": true}`) to get `error-<step>.png` of the page at
the moment it failed.

## Log lines

Each step has a **log** field: a line written to the run log after the step
succeeds, e.g. `Logged in as {{login}}, balance {{balance}}`. **log on error**
is written when it fails: `Failed on {{pageUrl}}: {{lastError}}`.

- A line with a missing or empty name is skipped; `{{name?}}` makes a name optional.
- Start a line with `warn:` to mark it as a warning.
- Secrets are hidden.

Log lines appear under their step in the run view and the debugger.

## Common problems

| Problem | Usually |
| --- | --- |
| "element not found" on a click or type | The target is wrong (**Test** it), or the element takes more than 10 s to appear: raise the step's **timeout (ms)**. |
| "unknown name 'x'" | A `{{x}}` that nothing has set yet. Check the Variables tab for *nothing sets it*. |
| Works in the debugger, fails in runs | Runs are faster: wait for the thing the page shows when it is ready. Or a hidden window behaves differently: tick **show browser**. |
| Every job fails at once | Often the proxy or the profile: run `whoami` with that profile. |

Next: [Schedules, secrets and outside services](11-automation.md)
