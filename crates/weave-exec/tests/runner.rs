//! Runs scenarios against an in-memory fake browser.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};
use weave_browser::{BrowserDriver, DriverError, Result, SaveFormat, Target};
use weave_exec::{RunStatus, Runner};
use weave_schema::Scenario;

#[derive(Default)]
struct FakeDriver {
    url: String,
    calls: Vec<String>,
    /// Text returned for `h1`; empty until `fill_after` navigations.
    heading_after: usize,
    navigations: usize,
}

impl BrowserDriver for FakeDriver {
    async fn navigate(&mut self, url: &str) -> Result<()> {
        self.navigations += 1;
        self.url = url.to_owned();
        self.calls.push(format!("navigate {url}"));
        Ok(())
    }
    async fn back(&mut self) -> Result<()> {
        Ok(())
    }
    async fn reload(&mut self) -> Result<()> {
        Ok(())
    }
    async fn current_url(&mut self) -> Result<String> {
        Ok(self.url.clone())
    }
    async fn click(&mut self, t: &Target) -> Result<()> {
        let css = t.to_string();
        if t.as_css() == Some("#missing") {
            return Err(DriverError::NotFound(t.clone()));
        }
        self.calls.push(format!("click {css}"));
        Ok(())
    }
    async fn type_text(&mut self, t: &Target, text: &str) -> Result<()> {
        let css = t
            .as_css()
            .map(str::to_owned)
            .unwrap_or_else(|| t.to_string());
        self.calls.push(format!("type {css} {text}"));
        Ok(())
    }
    async fn press_key(&mut self, key: &str) -> Result<()> {
        self.calls.push(format!("press {key}"));
        Ok(())
    }
    async fn text(&mut self, _: &Target) -> Result<String> {
        Ok(if self.navigations > self.heading_after {
            "Example Domain".into()
        } else {
            String::new()
        })
    }
    async fn wait_for(&mut self, _: &Target, _: u64) -> Result<()> {
        Ok(())
    }
    async fn evaluate(&mut self, _: &str) -> Result<Value> {
        Ok(json!(42))
    }
    async fn screenshot(&mut self, p: &Path, _: bool) -> Result<()> {
        self.calls.push(format!("screenshot {}", p.display()));
        Ok(())
    }
    async fn save_page(&mut self, f: SaveFormat, p: &Path) -> Result<()> {
        self.calls.push(format!("save {f:?} {}", p.display()));
        Ok(())
    }
    async fn close(self) -> Result<()> {
        Ok(())
    }
}

const EXAMPLE: &str = include_str!("../../../examples/example-com.scenario.json");

#[tokio::test]
async fn example_runs_to_the_end() {
    let s = Scenario::from_json(EXAMPLE).unwrap();
    let mut d = FakeDriver::default();
    let report = Runner::new(&s, &mut d, BTreeMap::new()).run().await;
    assert_eq!(report.status, RunStatus::Ok, "{report:?}");
    assert_eq!(report.variables["heading"], json!("Example Domain"));
    assert_eq!(d.calls.first().unwrap(), "navigate https://example.com/");
    let expected = Path::new(".")
        .canonicalize()
        .unwrap()
        .join("out/example.mhtml");
    assert!(
        d.calls
            .contains(&format!("save Mhtml {}", expected.display())),
        "{:?}",
        d.calls
    );
}

#[tokio::test]
async fn retry_loops_then_succeeds() {
    let s = Scenario::from_json(EXAMPLE).unwrap();
    let mut d = FakeDriver {
        heading_after: 2,
        ..Default::default()
    };
    let report = Runner::new(&s, &mut d, BTreeMap::new()).run().await;
    assert_eq!(report.status, RunStatus::Ok);
    assert_eq!(d.navigations, 3);
    assert_eq!(report.variables["attempt"], json!(2));
}

#[tokio::test]
async fn retry_exhausts_into_error_end() {
    let s = Scenario::from_json(EXAMPLE).unwrap();
    let mut d = FakeDriver {
        heading_after: 100,
        ..Default::default()
    };
    let report = Runner::new(&s, &mut d, BTreeMap::new()).run().await;
    assert_eq!(report.status, RunStatus::Error);
    assert_eq!(d.navigations, 4);
}

#[tokio::test]
async fn failing_step_follows_scenario_on_error() {
    let json = r##"{
      "formatVersion": 1, "name": "x", "start": "a",
      "inputs": { "who": { "type": "string" } },
      "steps": [
        { "id": "a", "type": "input.type", "params": { "target": "#q", "text": "hi {{inputs.who}}" }, "next": "b" },
        { "id": "b", "type": "input.click", "params": { "target": { "css": "#missing" } }, "next": "ok" },
        { "id": "ok", "type": "flow.end" },
        { "id": "failed", "type": "flow.end", "params": { "status": "error", "message": "caught: {{lastError}}" } }
      ],
      "onError": { "screenshot": true, "goto": "failed" }
    }"##;
    let s = Scenario::from_json(json).unwrap();
    let mut d = FakeDriver::default();
    let inputs = BTreeMap::from([("who".to_string(), json!("Dmytro"))]);
    let report = Runner::new(&s, &mut d, inputs).run().await;
    assert_eq!(report.status, RunStatus::Error);
    assert!(report.message.unwrap().contains("element not found"));
    assert_eq!(d.calls[0], "type #q hi Dmytro");
    assert!(d.calls.iter().any(|c| c.contains("error-b.png")));
}

#[tokio::test]
async fn steps_write_log_lines() {
    let json = r##"{
      "formatVersion": 1, "name": "x", "start": "a",
      "inputs": { "who": { "type": "string" } },
      "steps": [
        { "id": "a", "type": "data.set", "params": { "name": "n", "value": "7" }, "next": "b",
          "log": "n={{n}} for {{inputs.who}}{{page?}}" },
        { "id": "b", "type": "data.set", "params": { "name": "m", "value": "1" }, "next": "c",
          "log": "skipped: {{nothing}}" },
        { "id": "c", "type": "input.click", "params": { "target": { "css": "#missing" } },
          "log": "never", "logError": "click failed: {{lastError}}", "onError": "d" },
        { "id": "d", "type": "flow.end" }
      ]
    }"##;
    let s = Scenario::from_json(json).unwrap();
    let mut d = FakeDriver::default();
    let inputs = BTreeMap::from([("who".to_string(), json!("Ann"))]);
    let report = Runner::new(&s, &mut d, inputs).run().await;
    assert_eq!(report.status, RunStatus::Ok);
    let logs: Vec<_> = report.events.iter().map(|e| e.log.as_deref()).collect();
    assert_eq!(logs[0], Some("n=7 for Ann"));
    assert_eq!(logs[1], None);
    assert!(
        logs[2]
            .unwrap()
            .starts_with("click failed: element not found")
    );
    assert_eq!(logs[3], None);
}
