# 8. Running many jobs

## The run dialog

**Run…** in the editor saves the scenario and opens the run dialog.

> 📷 **Screenshot:** the run dialog with inputs, jobs and profiles filled in.

- **Inputs**: one field per input from the Variables tab. Required ones are
  starred.
- **Jobs**:
  - **CSV**: paste CSV text; each row becomes one job, and the header line
    names the inputs (`email,password`). A row's values win over the input
    fields above, which fill in whatever the CSV doesn't have.
  - **repeat**: without a CSV, how many jobs to run with the same inputs.
  - **parallel**: how many jobs (browsers) run at once.
  - **until ok**: keep starting jobs, going round the rows again, until this
    many succeed. **max attempts** caps the total (10 per wanted success
    unless set).
  - **priority**: when browsers are limited, higher-priority runs get them first.
  - **min free RAM, MB** / **max CPU, %**: start a new job only while the
    computer has room.
- **Profiles**: tick the profiles jobs may borrow. With profiles,
  **parallel** is at most the number ticked. (Schedules and the command line
  can also pick profiles by tag.)
- **show browser**: watch the jobs in windows, or untick to run them hidden.

**Start** begins the run; the dialog shows its progress, and the run is on
the **Runs** page as well.

## The Runs page

> 📷 **Screenshot:** the Runs page with one running and one finished run.

- The list shows every run, newest first, with its live count
  (`3/10 · 2 running`) and when it started or finished (`finished 3 min ago`;
  hover for the exact time and duration).
- At the top: free memory, CPU, and **browsers** in use out of the limit for
  all runs together. Type a number to cap it.
- Click a run to open it.

While a run is running:

- **Pause** starts no new jobs (running ones finish); **Resume** goes on.
- **Stop** ends the run once the running jobs finish.
- **Cancel now** closes every browser of the run at once.
- **−** / **+** next to **threads** change how many jobs run at once.
- Small live pictures show what each browser is doing.

When it has finished, each job shows its status, message, the steps it ran
(with times and errors), its log lines, its variables at the end, and the
files it wrote. Click a file to open it.

## Where results go

Each run has a folder under **Run output** (`~/Weave/out/run-…`), with a
`job-N` folder per job. Files with relative paths, screenshots and error
pictures go there. Shared results (lists, CSV tables) go wherever their path
points, often the **Data** folder.

On macOS and Linux, new Weave output files are readable and writable
only by their owner (`0600`). New directories use `0700`. Existing files
and folders keep their permissions. On Windows, use a folder under your
user profile so the results inherit your personal access controls.

List a scenario's result files under **outputs** (side panel with nothing
selected); the sidebar then shows them under the scenario with row counts.

## Job outcome

A job is **ok** if it reached a `flow.end` with status `ok` (or a step with
no next arrow), and **error** if a step failed with no error path, or it
ended at `flow.end` with status `error`. The run counts both.

## From the command line

```sh
weave batch shop.scenario.json --csv accounts.csv -j 5 --tag shop --out out/shop
weave batch shop.scenario.json --repeat 100 --until-ok 20 -j 3
```

Next: [Profiles, proxies and fingerprints](09-profiles.md)
