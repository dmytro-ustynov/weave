//! Loops, switch and shared data, against a fake browser.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};
use weave_browser::{BrowserDriver, Result, SaveFormat, Target};
use weave_exec::{RunReport, RunStatus, Runner};
use weave_schema::Scenario;

#[derive(Default)]
struct Fake {
    typed: Vec<String>,
}

impl BrowserDriver for Fake {
    async fn navigate(&mut self, _: &str) -> Result<()> {
        Ok(())
    }
    async fn back(&mut self) -> Result<()> {
        Ok(())
    }
    async fn reload(&mut self) -> Result<()> {
        Ok(())
    }
    async fn current_url(&mut self) -> Result<String> {
        Ok("about:blank".into())
    }
    async fn click(&mut self, _: &Target) -> Result<()> {
        Ok(())
    }
    async fn type_text(&mut self, _: &Target, text: &str) -> Result<()> {
        self.typed.push(text.to_owned());
        Ok(())
    }
    async fn press_key(&mut self, _: &str) -> Result<()> {
        Ok(())
    }
    async fn text(&mut self, _: &Target) -> Result<String> {
        Ok(String::new())
    }
    async fn wait_for(&mut self, _: &Target, _: u64) -> Result<()> {
        Ok(())
    }
    async fn evaluate(&mut self, _: &str) -> Result<Value> {
        Ok(Value::Null)
    }
    async fn screenshot(&mut self, _: &Path, _: bool) -> Result<()> {
        Ok(())
    }
    async fn save_page(&mut self, _: SaveFormat, _: &Path) -> Result<()> {
        Ok(())
    }
    async fn close(self) -> Result<()> {
        Ok(())
    }
}

async fn run(steps: Value, out: &Path) -> (RunReport, Fake) {
    run_with(steps, out, json!({})).await
}

async fn run_with(steps: Value, out: &Path, variables: Value) -> (RunReport, Fake) {
    let first = steps[0]["id"].as_str().unwrap().to_owned();
    let s = Scenario::from_json(
        &json!({
            "formatVersion": 1, "name": "t", "start": first,
            "variables": variables, "steps": steps
        })
        .to_string(),
    )
    .unwrap();
    let issues: Vec<_> = weave_schema::validate(&s)
        .into_iter()
        .filter(|i| i.severity == weave_schema::Severity::Error)
        .collect();
    assert!(issues.is_empty(), "{issues:?}");
    let mut d = Fake::default();
    let mut r = Runner::new(&s, &mut d, BTreeMap::new());
    r.out_dir = out.to_owned();
    let report = r.run().await;
    (report, d)
}

#[tokio::test]
async fn loops_nest_and_restart_after_leaving_early() {
    let dir = tempfile::tempdir().unwrap();
    let (report, d) = run(
        json!([
            { "id": "outer", "type": "flow.loop", "params": { "times": 3, "counter": "round" },
              "body": "each", "next": "again" },
            { "id": "each", "type": "flow.forEach",
              "params": { "items": ["a", "b", "c"], "as": "letter" },
              "body": "stop?", "next": "outer" },
            // Leave the inner loop at "c" in round 2.
            { "id": "stop?", "type": "flow.if",
              "params": { "condition": "letter == 'c'" }, "then": "maybeOut", "else": "type" },
            { "id": "maybeOut", "type": "flow.if",
              "params": { "condition": "round == 2" }, "then": "outer", "else": "type" },
            { "id": "type", "type": "input.type",
              "params": { "target": "#q", "text": "{{round}}{{letter}}{{index}}" }, "next": "each" },
            { "id": "again", "type": "flow.forEach",
              "params": { "items": "x\ny" }, "body": "type2", "next": "end" },
            { "id": "type2", "type": "input.type",
              "params": { "target": "#q", "text": "{{item}}" }, "next": "again" },
            { "id": "end", "type": "flow.end", "params": { "status": "ok" } }
        ]),
        dir.path(),
    )
    .await;
    assert_eq!(report.status, RunStatus::Ok, "{report:?}");
    // Round 3 starts the inner loop afresh although round 2 left it early.
    assert_eq!(
        d.typed,
        [
            "1a0", "1b1", "1c2", "2a0", "2b1", "3a0", "3b1", "3c2", "x", "y"
        ]
    );
}

#[tokio::test]
async fn while_loops_and_switch() {
    let dir = tempfile::tempdir().unwrap();
    let (report, d) = run_with(
        json!([
            { "id": "loop", "type": "flow.loop", "params": { "while": "n < 5" },
              "body": "inc", "next": "end" },
            { "id": "inc", "type": "data.text",
              "params": { "op": "math", "input": "{{n}} + 1", "into": "n" }, "next": "sw" },
            { "id": "sw", "type": "flow.switch",
              "params": { "value": "{{n}}", "cases": { "2": "two", "4": "four" } },
              "else": "loop" },
            { "id": "two", "type": "input.type",
              "params": { "target": "#q", "text": "two" }, "next": "loop" },
            { "id": "four", "type": "input.type",
              "params": { "target": "#q", "text": "four" }, "next": "loop" },
            { "id": "end", "type": "flow.end", "params": { "status": "ok" } }
        ]),
        dir.path(),
        json!({ "n": 0 }),
    )
    .await;
    assert_eq!(report.status, RunStatus::Ok, "{report:?}");
    assert_eq!(report.variables["n"], json!(5));
    assert_eq!(report.variables["loop"], json!(5));
    assert_eq!(d.typed, ["two", "four"]);
}

#[tokio::test]
async fn loop_without_limit_stops_at_max() {
    let dir = tempfile::tempdir().unwrap();
    let (report, _) = run(
        json!([
            { "id": "loop", "type": "flow.loop", "params": { "while": "1 == 1", "max": 50 },
              "body": "wait", "next": "end" },
            { "id": "wait", "type": "flow.wait", "params": { "ms": 0 }, "next": "loop" },
            { "id": "end", "type": "flow.end", "params": { "status": "ok" } }
        ]),
        dir.path(),
    )
    .await;
    assert_eq!(report.status, RunStatus::Error);
    assert!(report.message.unwrap().contains("after 50 iterations"));
}

#[tokio::test]
async fn parallel_jobs_never_take_the_same_line() {
    let dir = tempfile::tempdir().unwrap();
    let lines: Vec<String> = (0..40).map(|i| format!("acc{i}")).collect();
    std::fs::write(dir.path().join("accounts.txt"), lines.join("\n")).unwrap();
    let steps = json!([
        { "id": "take", "type": "data.list",
          "params": { "op": "take", "path": "accounts.txt", "into": "acc" }, "next": "used" },
        { "id": "used", "type": "data.list",
          "params": { "op": "add", "path": "used.txt", "value": "{{acc}}" }, "next": "count" },
        { "id": "count", "type": "data.global",
          "params": { "op": "incr", "name": "parallelTakes" } }
    ]);
    let mut jobs = Vec::new();
    for _ in 0..40 {
        let steps = steps.clone();
        let out = dir.path().to_owned();
        jobs.push(tokio::spawn(async move { run(steps, &out).await.0 }));
    }
    let mut taken = Vec::new();
    for j in jobs {
        let report = j.await.unwrap();
        assert_eq!(report.status, RunStatus::Ok, "{report:?}");
        taken.push(report.variables["acc"].as_str().unwrap().to_owned());
    }
    taken.sort();
    taken.dedup();
    assert_eq!(taken.len(), 40);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("accounts.txt")).unwrap(),
        ""
    );
    let used = std::fs::read_to_string(dir.path().join("used.txt")).unwrap();
    assert_eq!(used.lines().count(), 40);
    // The global counter saw every job.
    let total = weave_exec::shared::with_globals(|g| g["parallelTakes"].clone());
    assert_eq!(total, json!(40));

    // An empty list is an error a scenario can route with onError.
    let (report, _) = run(
        json!([{ "id": "take", "type": "data.list",
                 "params": { "op": "take", "path": "accounts.txt" } }]),
        dir.path(),
    )
    .await;
    assert_eq!(report.status, RunStatus::Error);
    assert!(report.message.unwrap().contains("is empty"));
}

#[tokio::test]
async fn tables_add_find_update_take() {
    let dir = tempfile::tempdir().unwrap();
    let (report, _) = run_with(
        json!([
            { "id": "add", "type": "data.table",
              "params": { "op": "add", "path": "t.csv", "row": "{{rows}}" }, "next": "upd" },
            { "id": "upd", "type": "data.table",
              "params": { "op": "update", "path": "t.csv",
                          "where": { "login": "bob" }, "set": { "status": "banned" } },
              "next": "find" },
            { "id": "find", "type": "data.table",
              "params": { "op": "find", "path": "t.csv", "where": { "status": "new" }, "all": true,
                          "into": "fresh" }, "next": "take" },
            { "id": "take", "type": "data.table",
              "params": { "op": "take", "path": "t.csv", "where": { "status": "new" } },
              "next": "count" },
            { "id": "count", "type": "data.table",
              "params": { "op": "count", "path": "t.csv" } }
        ]),
        dir.path(),
        json!({ "rows": [
            { "login": "anna", "status": "new" },
            { "login": "bob", "status": "new" },
            { "login": "carl", "status": "new", "note": "x, y" }
        ]}),
    )
    .await;
    assert_eq!(report.status, RunStatus::Ok, "{report:?}");
    assert_eq!(report.variables["fresh"].as_array().unwrap().len(), 2);
    assert_eq!(report.variables["row"]["login"], "anna");
    assert_eq!(report.variables["count"], 2);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("t.csv")).unwrap(),
        "login,status,note\nbob,banned,\ncarl,new,\"x, y\"\n"
    );
}

#[tokio::test]
async fn parse_text_and_fake() {
    let dir = tempfile::tempdir().unwrap();
    let (report, _) = run_with(
        json!([
            { "id": "p", "type": "data.parse",
              "params": { "input": "{{resp}}", "json": "$.items[*].name", "all": true,
                          "into": "names" }, "next": "each" },
            { "id": "each", "type": "flow.forEach", "params": { "items": "{{names}}" },
              "body": "up", "next": "spin" },
            { "id": "up", "type": "data.text",
              "params": { "op": "upper", "input": "{{item}}", "into": "last" }, "next": "each" },
            { "id": "spin", "type": "data.text",
              "params": { "op": "spin", "input": "{a|a} {b|b}", "into": "spun" }, "next": "tr" },
            { "id": "tr", "type": "data.text",
              "params": { "op": "translit", "input": "Київ", "into": "city" }, "next": "fake" },
            { "id": "fake", "type": "data.fake", "params": { "locale": "uk", "domain": "ex.com" } }
        ]),
        dir.path(),
        json!({ "resp": { "status": 200, "body": "{\"items\":[{\"name\":\"x\"},{\"name\":\"y\"}]}" } }),
    )
    .await;
    assert_eq!(report.status, RunStatus::Ok, "{report:?}");
    assert_eq!(report.variables["names"], json!(["x", "y"]));
    assert_eq!(report.variables["last"], "Y");
    assert_eq!(report.variables["spun"], "a b");
    assert_eq!(report.variables["city"], "Kyiv");
    assert!(
        report.variables["person"]["email"]
            .as_str()
            .unwrap()
            .ends_with("@ex.com")
    );
}

#[tokio::test]
async fn excel_and_sqlite_steps() {
    let dir = tempfile::tempdir().unwrap();
    let (report, _) = run_with(
        json!([
            { "id": "xw", "type": "data.excelWrite",
              "params": { "path": "out/a.xlsx", "rows": "{{rows}}" }, "next": "xr" },
            { "id": "xr", "type": "data.excelRead",
              "params": { "path": "out/a.xlsx", "into": "sheet" }, "next": "mk" },
            { "id": "mk", "type": "data.sql",
              "params": { "url": "sqlite:out/a.db",
                          "query": "CREATE TABLE IF NOT EXISTS t (login TEXT, n INTEGER)" },
              "next": "each" },
            { "id": "each", "type": "flow.forEach", "params": { "items": "{{sheet}}", "as": "r" },
              "body": "ins", "next": "sel" },
            { "id": "ins", "type": "data.sql",
              "params": { "url": "sqlite:out/a.db", "query": "INSERT INTO t VALUES (?, ?)",
                          "params": ["{{r.login}}", "{{r.n}}"] }, "next": "each" },
            { "id": "sel", "type": "data.sql",
              "params": { "url": "sqlite:out/a.db",
                          "query": "SELECT login, n FROM t ORDER BY login", "into": "db" } }
        ]),
        dir.path(),
        json!({ "rows": [{ "login": "anna", "n": 1 }, { "login": "bob", "n": 2 }] }),
    )
    .await;
    assert_eq!(report.status, RunStatus::Ok, "{report:?}");
    assert_eq!(
        report.variables["sheet"],
        json!([{ "login": "anna", "n": 1 }, { "login": "bob", "n": 2 }])
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for name in ["out/a.xlsx", "out/a.db"] {
            assert_eq!(
                dir.path()
                    .join(name)
                    .metadata()
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600,
                "{name}"
            );
        }
    }
    // Rendered params arrive as text; SQLite keeps what it was given.
    assert_eq!(report.variables["db"][1]["login"], "bob");
}

#[tokio::test]
async fn file_steps_use_the_same_sandbox() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let private = tmp.path().join("private.json");
    std::fs::write(&private, "[]").unwrap();
    let scenario =
        Scenario::from_json(r#"{"formatVersion":1,"name":"sandbox","start":"a","steps":[]}"#)
            .unwrap();
    let mut driver = Fake::default();
    let mut runner = Runner::new(&scenario, &mut driver, BTreeMap::new());
    runner.out_dir = out.clone();
    let url = reqwest::Url::from_file_path(&private).unwrap();
    for (kind, params) in [
        ("data.readFile", json!({"path": private, "into":"data"})),
        (
            "data.appendFile",
            json!({"path":"../private.json", "text":"bad"}),
        ),
        ("data.excelRead", json!({"path":private})),
        (
            "data.sql",
            json!({"url":"sqlite://%2E%2E/private.json","query":"SELECT 1"}),
        ),
        ("browser.importCookies", json!({"path":private})),
        ("browser.exportCookies", json!({"path":private})),
        ("browser.navigate", json!({"url":url.as_str()})),
        ("browser.newTab", json!({"url":url.as_str()})),
        (
            "input.uploadFile",
            json!({"target":"#file","path":["ok",private]}),
        ),
        ("page.screenshot", json!({"path":private})),
        ("page.save", json!({"path":private,"format":"pdf"})),
        (
            "net.download",
            json!({"path":private,"url":"https://example.org/"}),
        ),
        ("ext.runScript", json!({"file":private})),
        ("ext.script", json!({"file":private})),
        (
            "ext.script",
            json!({"script":"fs.copy('../private.json', 'copied')"}),
        ),
        (
            "ext.script",
            json!({"script":"csv.write('../private.json', [])"}),
        ),
    ] {
        let step = serde_json::from_value(json!({"id":"a","type":kind,"params":params})).unwrap();
        let e = runner.exec_step(&step).await.unwrap_err();
        assert!(
            e.to_string().contains("outside the allowed folders"),
            "{kind}: {e}"
        );
    }
    assert_eq!(std::fs::read_to_string(&private).unwrap(), "[]");
    let read = serde_json::from_value(
        json!({"id":"read","type":"data.readFile","params":{"path":private,"into":"data"}}),
    )
    .unwrap();
    runner.env.allow_host_files = true;
    runner.exec_step(&read).await.unwrap();
}

#[tokio::test]
async fn named_calls_cross_folders_without_granting_script_access() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("scenarios");
    std::fs::create_dir_all(root.join("lib")).unwrap();
    std::fs::write(root.join("lib/helper.js"), "return {ok: true}").unwrap();
    std::fs::write(root.join("lib/task.scenario.json"), r#"{"formatVersion":1,"name":"child","start":"js","steps":[{"id":"js","type":"ext.script","params":{"file":"helper.js"}}]}"#).unwrap();
    let scenario = Scenario::from_json(r#"{"formatVersion":1,"name":"caller","start":"call","steps":[{"id":"call","type":"flow.call","params":{"scenario":"lib/task"}}]}"#).unwrap();
    let mut driver = Fake::default();
    let mut runner = Runner::new(&scenario, &mut driver, BTreeMap::new());
    runner.out_dir = tmp.path().join("out");
    runner.env.scenarios_dir = Some(root.clone());
    assert!(runner.step_once("call").await.event.ok);
    assert!(runner.step_once("js").await.event.ok);
    assert!(runner.env.scenario_dir.is_none());
    let step = serde_json::from_value(
        json!({"id":"js","type":"ext.script","params":{"file":root.join("lib/helper.js")}}),
    )
    .unwrap();
    assert!(runner.exec_step(&step).await.is_err());
}
