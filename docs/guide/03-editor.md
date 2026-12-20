# 3. The editor

> 📷 **Screenshot:** the editor with each area numbered: toolbar, step list, graph, side panel, sidebar.

## Toolbar

- **file name box**: where the scenario is saved, e.g. `shop/login` saves
  `scenarios/shop/login.scenario.json`. Folders group scenarios in the sidebar.
- **Save** (`Cmd+S` / `Ctrl+S`), **Run…** (asks for inputs and how many jobs),
  **Record…** (turns your clicks into steps), **Debug** (step by step).
- **Graph / Variables / JSON**: three views of the same scenario.
  - **Graph**: steps as boxes joined by arrows.
  - **Variables**: every input, variable and built-in value, with the steps
    that use them. See [Variables](05-variables.md).
  - **JSON**: the file itself. Edit and click **Apply JSON**.
- **valid** badge: turns red with the number of errors (a missing param, an
  arrow to a step that doesn't exist). The list of problems is under the graph;
  click one to select its step.

## The step list

The left column lists every step type by group.

- Click a group name to fold or unfold it; **fold all** / **unfold all** at the
  top. The app remembers which groups you keep open.
- Type in **Search steps** to filter by name or description.
- **Click** a step type to see its help at the bottom: what it does and every
  setting, with required ones starred. **Add to graph** adds it.
- **Double click** adds it right away: under the selected step and into its
  chain, or at the bottom when nothing is selected.
- **Drag** it onto the graph to put it exactly where you drop it. A dropped
  step isn't joined to anything yet; draw its arrows yourself.

## The graph

- Drag a step to move it. Scroll or pinch to zoom; drag the background to pan.
- Each step has coloured dots along its bottom edge, one per arrow it can have
  (**next**, **on error**, **then**, **body** ...). Drag from a dot to another
  step to join them. Click an arrow and press `Delete` to remove it.
- Select a step and press `Delete` to remove it.
- The ▶ marks the start step. The minimap in the corner shows where you are in a big graph.

Shapes and colours tell the groups apart: decisions (`flow.if`, `flow.switch`)
are diamonds, loops and retries are hexagons, the end is a circle (red when it ends with an error).

## The side panel

With a step selected, the panel shows:

- **id** (rename it here; arrows follow) and **type** (change it here)
- **Params**: one field per setting. Type `{{` in any field for a list of
  variables. Target fields have **Pick** and **Test** buttons
  ([Targets](04-targets.md)). **add param…** adds a setting that isn't shown.
- **Edges**: where each arrow goes, as dropdowns (the same as drawing them)
- **Log** / **log on error**: a line for the run log, see [Debugging](10-debugging.md)
- **timeout (ms)**: how long the step may wait for the page
- **note**: your own comment
- **Set as start**, **Delete step**

With nothing selected, it shows the scenario's title, description, start
step, the step to go to on any error, and the files the scenario produces
(**outputs**).

## Sidebar

- **+ New scenario**, **Open file…** (open a `.json` from anywhere),
  **Import folder…** (copy a scenario folder with its scripts and data).
- **Runs**, **Schedules**, **Profiles**, **Secrets**: the other pages.
- **Scenarios**: every saved scenario. Unfold one to see its scripts, the
  scenarios it calls, its inputs, its files, its results and last runs, and
  its schedules. **Files** switches to a plain folder view.
- **Data**: a folder for your own data files (CSV lists, results).
- **Run output**: what every run wrote, newest first.

Click any file to open it in a tab: CSV files open as a table, scripts and
JSON in a code editor, pictures as pictures.

Each scenario opens in its own tab. Unsaved changes survive closing the app;
closing a tab with changes asks first.

Next: [Finding elements on a page](04-targets.md)
