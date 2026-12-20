# 2. Your first scenario

Goal: open example.com, read its heading and save it to a text file.

## Start Weave

Start the desktop app (`cargo run -p weave-desktop` while developing, or the
installed app). The window has three parts: the sidebar on the left, the
editor in the middle and a side panel on the right.

> 📷 **Screenshot:** the whole window with a new scenario open, sidebar, step list, graph and side panel labelled.

## 1. Make a new scenario

Click **+ New scenario**. A new tab opens with two steps already joined:
`open` (opens https://example.com/) and `done` (the end).

## 2. Read the heading

1. Click the `open` step in the graph to select it.
2. In the **Steps** list on the left, unfold **Page** and click **extract**.
   The preview at the bottom of the list explains it: it reads the visible
   text of an element into a variable.
3. Double click **extract**. A new step `extract_1` appears under `open`,
   already joined into the chain: `open` → `extract_1` → `done`.

> 📷 **Screenshot:** the step list with *extract* clicked and its preview showing.

4. In the side panel, set the params of `extract_1`:
   - **target**: `h1` (the page's main heading)
   - **into**: `heading` (the variable that gets the text)

Starred params are required. The **valid** badge at the top turns red and
lists problems while something is missing.

## 3. Save the heading to a file

1. Keep `extract_1` selected. In the step list, unfold **Data** and double
   click **appendFile**.
2. Set its params:
   - **path**: `headings.txt`
   - **text**: type `{{` and pick `heading` from the list that opens, so the field reads `{{heading}}`

`{{heading}}` means "the value of the variable heading". The file path is
relative, so the file goes into the job's own output folder.

> 📷 **Screenshot:** the side panel with the `{{` list open in the text field.

## 4. Save and run

1. Type a name into the file name box, for example `first`, and click **Save**.
2. Click **Run…**. The run dialog opens; for now leave everything as it is
   and click **Start**.
3. Weave switches to **Runs**. A browser window opens, the steps run, and the
   run turns green: `1/1 ok`.
4. Click the run to see each step, how long it took, and the variables at
   the end: `heading` is `Example Domain`.
5. In the sidebar, **Run output** has the run's folder with `headings.txt` in it.

> 📷 **Screenshot:** the Runs page with the finished run open, step table and variables visible.

## What you learned

- Selecting a step and then double clicking a step type adds the new step after it.
- Params are the step's settings; `{{name}}` puts a variable into a param.
- Each run writes its files into its own folder under **Run output**.

## Try next

- Change `open`'s **url** to another site and `extract_1`'s **target** to
  another element. The [picker](04-targets.md) can fill targets for you.
- Make the address an input so each run can use a different one: see
  [Variables and inputs](05-variables.md).
- Look at the example scenarios: in the repo's `examples/` folder, or use
  **Import folder…** to bring them into the app.

Next: [The editor](03-editor.md)
