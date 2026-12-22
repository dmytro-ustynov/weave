//! Scheduled runs. Each schedule is a shareable JSON file
//! (`schedules/<name>.schedule.json`) that says when to start which run.
//!
//! ```json
//! { "cron": "0 9 * * 1-5", "run": { "scenario": "form", "tag": "shop" } }
//! { "everyMinutes": 30, "jobsCsv": "data/emails.csv", "run": { "scenario": "form" } }
//! ```

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use chrono::{DateTime, Local};
use croner::Cron;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::app::{App, AppError, Result, RunRequest, RunState};

pub const SCHEDULE_EXT: &str = ".schedule.json";

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Schedule {
    #[serde(rename = "$schema", default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Five-field cron in local time: minute hour day-of-month month weekday,
    /// e.g. `*/15 8-20 * * 1-5`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cron: Option<String>,
    /// Or simply every N minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every_minutes: Option<u32>,
    /// What to run, as for `POST /runs`.
    pub run: RunRequest,
    /// CSV file (header row; relative to the schedules folder) read at each
    /// start; every row becomes a job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jobs_csv: Option<String>,
    /// Do not start while the previous run of this schedule is still going
    /// (default true).
    #[serde(default = "yes")]
    pub skip_if_running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

fn yes() -> bool {
    true
}

enum When {
    Cron(Box<Cron>),
    Every(chrono::Duration),
}

impl Schedule {
    fn when(&self) -> std::result::Result<When, String> {
        match (&self.cron, self.every_minutes) {
            (Some(c), None) => Cron::from_str(c)
                .map(|c| When::Cron(Box::new(c)))
                .map_err(|e| format!("bad cron '{c}': {e}")),
            (None, Some(m)) if m > 0 => Ok(When::Every(chrono::Duration::minutes(m.into()))),
            (None, Some(_)) => Err("everyMinutes must be at least 1".into()),
            _ => Err("set exactly one of cron or everyMinutes".into()),
        }
    }

    /// Check the timing and the run request (without touching the disk).
    pub fn check(&self) -> std::result::Result<(), String> {
        self.when()?;
        match (&self.run.scenario, &self.run.scenario_json) {
            (Some(_), None) | (None, Some(_)) => Ok(()),
            _ => Err("run needs exactly one of scenario or scenarioJson".into()),
        }
    }

    /// The first start strictly after `after`.
    pub fn next_after(
        &self,
        after: DateTime<Local>,
    ) -> std::result::Result<DateTime<Local>, String> {
        match self.when()? {
            When::Cron(c) => c
                .find_next_occurrence(&after, false)
                .map_err(|e| e.to_string()),
            When::Every(d) => Ok(after + d),
        }
    }

    /// The next `n` start times, to show people what a schedule means.
    pub fn preview(&self, n: usize) -> std::result::Result<Vec<DateTime<Local>>, String> {
        let mut t = Local::now();
        let mut out = Vec::new();
        for _ in 0..n {
            t = self.next_after(t)?;
            out.push(t);
        }
        Ok(out)
    }
}

/// What the app knows about a schedule while running.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_run: Option<DateTime<Local>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_run: Option<DateTime<Local>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    pub runs: u64,
}

/// A schedule file plus its live state, as the API lists it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleInfo {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule: Option<Schedule>,
    /// Set when the file cannot be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(flatten)]
    pub state: ScheduleState,
}

/// Rows of a CSV file as job inputs.
pub fn read_csv(path: &Path) -> Result<Vec<BTreeMap<String, Value>>> {
    let bad = |e: &dyn std::fmt::Display| AppError::BadRequest(format!("{}: {e}", path.display()));
    let mut reader = csv::Reader::from_path(path).map_err(|e| bad(&e))?;
    let headers = reader.headers().map_err(|e| bad(&e))?.clone();
    let mut rows = Vec::new();
    for record in reader.records() {
        let record = record.map_err(|e| bad(&e))?;
        rows.push(
            headers
                .iter()
                .zip(record.iter())
                .map(|(h, v)| (h.to_owned(), Value::String(v.to_owned())))
                .collect(),
        );
    }
    Ok(rows)
}

/// The background loop: wakes every 15 seconds and starts what is due.
/// Schedule files are re-read on every tick, so edits apply without a restart.
pub async fn run_loop(mut app: App) {
    app.lock_context.client = "schedule";
    let mut due: HashMap<String, DateTime<Local>> = HashMap::new();
    loop {
        tick(&app, &mut due).await;
        tokio::time::sleep(Duration::from_secs(15)).await;
    }
}

async fn tick(app: &App, due: &mut HashMap<String, DateTime<Local>>) {
    let now = Local::now();
    let list = match app.list_schedules() {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!("schedules: {e}");
            return;
        }
    };
    due.retain(|name, _| list.iter().any(|i| &i.name == name));
    for info in list {
        let Some(s) = info.schedule.filter(|s| s.enabled) else {
            due.remove(&info.name);
            app.set_schedule_state(&info.name, |st| st.next_run = None);
            continue;
        };
        let next = match due.get(&info.name) {
            Some(t) => *t,
            None => match s.next_after(now) {
                Ok(t) => {
                    due.insert(info.name.clone(), t);
                    app.set_schedule_state(&info.name, |st| st.next_run = Some(t));
                    continue;
                }
                Err(e) => {
                    app.set_schedule_state(&info.name, |st| st.last_error = Some(e.clone()));
                    continue;
                }
            },
        };
        if now < next {
            continue;
        }
        // Due: start it (unless the previous run is still going), then plan
        // the next start from now, so a sleeping laptop does not replay
        // every missed start.
        let busy = s.skip_if_running
            && info
                .state
                .last_run_id
                .as_deref()
                .and_then(|id| app.get_run(id).ok())
                .is_some_and(|r| r.state == RunState::Running);
        if busy {
            tracing::info!(schedule = %info.name, "previous run still going; skipped");
        } else if let Err(e) = app.run_schedule(&info.name) {
            tracing::warn!(schedule = %info.name, "could not start: {e}");
        }
        if let Ok(t) = s.next_after(now) {
            due.insert(info.name.clone(), t);
            app.set_schedule_state(&info.name, |st| st.next_run = Some(t));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn sched(json: &str) -> Schedule {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn cron_and_interval_timing() {
        let s = sched(r#"{"cron":"30 9 * * *","run":{"scenario":"a"}}"#);
        s.check().unwrap();
        let t = Local.with_ymd_and_hms(2026, 3, 2, 10, 0, 0).unwrap();
        let next = s.next_after(t).unwrap();
        assert_eq!(next, Local.with_ymd_and_hms(2026, 3, 3, 9, 30, 0).unwrap());

        let e = sched(r#"{"everyMinutes":20,"run":{"scenario":"a"}}"#);
        assert_eq!(e.next_after(t).unwrap(), t + chrono::Duration::minutes(20));
        assert_eq!(e.preview(3).unwrap().len(), 3);
    }

    #[test]
    fn rejects_bad_schedules() {
        assert!(sched(r#"{"run":{"scenario":"a"}}"#).check().is_err());
        assert!(
            sched(r#"{"cron":"nope","run":{"scenario":"a"}}"#)
                .check()
                .is_err()
        );
        assert!(
            sched(r#"{"everyMinutes":5,"cron":"* * * * *","run":{"scenario":"a"}}"#)
                .check()
                .is_err()
        );
        assert!(sched(r#"{"everyMinutes":5,"run":{}}"#).check().is_err());
    }
}
