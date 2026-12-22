//! Data steps: shared lists and tables, global values, parsing, text tools,
//! made-up people, Excel, SQL and Google Sheets.

use std::path::Path;

use serde_json::{Map, Value, json};
use weave_browser::BrowserDriver;
use weave_schema::Step;

use crate::shared::{self, read_or_empty, write_atomic};
use crate::text::{self, Rng};
use crate::{Runner, StepError, excel, expr, file_err, sheets, sql};

pub(crate) fn handles(kind: &str) -> bool {
    matches!(
        kind,
        "data.list"
            | "data.table"
            | "data.global"
            | "data.parse"
            | "data.text"
            | "data.fake"
            | "data.excelRead"
            | "data.excelWrite"
            | "data.sql"
            | "data.sheets"
    )
}

pub(crate) async fn exec<D: BrowserDriver>(
    r: &mut Runner<'_, D>,
    step: &Step,
) -> Result<(), StepError> {
    match step.kind.as_str() {
        "data.list" => list(r, step).await,
        "data.table" => table(r, step).await,
        "data.global" => global(r, step),
        "data.parse" => parse(r, step).await,
        "data.text" => text_op(r, step),
        "data.fake" => {
            let locale = r.opt_render(step, "locale")?.unwrap_or_else(|| "en".into());
            let gender = r.opt_render(step, "gender")?.unwrap_or_default();
            let domain = r.opt_render(step, "domain")?;
            let person = text::fake_person(&locale, &gender, domain.as_deref(), &mut Rng::new());
            let into = into(r, step, "person")?;
            r.vars.insert(into, person);
            Ok(())
        }
        "data.excelRead" => {
            let path = r.path(step)?;
            let sheet = r.opt_render(step, "sheet")?;
            let header = flag(step, "header", true);
            let rows = tokio::task::spawn_blocking(move || excel::read(&path, sheet, header))
                .await
                .map_err(|e| StepError::Data(e.to_string()))?
                .map_err(StepError::Data)?;
            let into = r.render(step, "into")?;
            r.vars.insert(into, rows);
            Ok(())
        }
        "data.excelWrite" => {
            let path = r.path(step)?;
            let sheet = r.opt_render(step, "sheet")?;
            let rows = rows_param(r, step, "rows")?;
            let append = flag(step, "append", false);
            let lock = shared::file_lock(&path);
            let _guard = lock.lock().await;
            let n = tokio::task::spawn_blocking(move || excel::write(&path, sheet, rows, append))
                .await
                .map_err(|e| StepError::Data(e.to_string()))?
                .map_err(StepError::Data)?;
            if step.params.get("into").is_some() {
                let into = r.render(step, "into")?;
                r.vars.insert(into, json!(n));
            }
            Ok(())
        }
        "data.sql" => {
            let url = r.render(step, "url")?;
            let url = sql_url(&r.files(), &url)?;
            let query = r.render(step, "query")?;
            let params = match step.params.get("params") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(a)) => a.iter().map(|x| typed(r, x)).collect::<Result<_, _>>()?,
                Some(raw) => match typed(r, raw)? {
                    Value::Array(a) => a,
                    other => vec![other],
                },
            };
            let out = sql::run_with_policy(&url, &query, params, r.env.allow_host_files)
                .await
                .map_err(|e| StepError::Data(r.secrets.mask(&e)))?;
            let into = into(r, step, "rows")?;
            r.vars.insert(into, out);
            Ok(())
        }
        "data.sheets" => {
            let op = r.render(step, "op")?;
            let spreadsheet = sheets::spreadsheet_id(&r.render(step, "spreadsheet")?);
            let range = r.render(step, "range")?;
            let credentials = match r
                .opt_render(step, "credentials")?
                .or_else(|| std::env::var("WEAVE_GOOGLE_CREDENTIALS").ok())
            {
                Some(c) if c.trim_start().starts_with('{') => c,
                Some(path) => {
                    let p = r.resolve_path(&path)?;
                    tokio::fs::read_to_string(&p)
                        .await
                        .map_err(|e| file_err(&p, e))?
                }
                None => {
                    return Err(StepError::Params(
                        "Missing credentials or WEAVE_GOOGLE_CREDENTIALS".into(),
                    ));
                }
            };
            let values = match op.as_str() {
                "append" | "update" | "write" => rows_param(r, step, "values")?,
                _ => Vec::new(),
            };
            let req = sheets::Request {
                op,
                spreadsheet,
                range,
                values,
                api_base: r.opt_render(step, "apiBase")?,
                token_url: r.opt_render(step, "tokenUrl")?,
                header: flag(step, "header", false),
            };
            let out = sheets::call(&credentials, req)
                .await
                .map_err(|e| StepError::Data(r.secrets.mask(&e)))?;
            if step.params.get("into").is_some() || out.is_array() {
                let into = into(r, step, "rows")?;
                r.vars.insert(into, out);
            }
            Ok(())
        }
        other => Err(StepError::NotImplemented(other.to_owned())),
    }
}

/// Parse with SQLx first so percent escapes and both SQLite URL forms
/// are interpreted exactly as they will be when opening the connection.
fn sql_url(files: &crate::files::Files, url: &str) -> Result<String, StepError> {
    // SQLx can also load local TLS credentials from network database URLs.
    if !url.starts_with("sqlite:") {
        let Ok(mut parsed) = reqwest::Url::parse(url) else {
            return Ok(url.to_owned());
        };
        if let Some(host) = parsed.host_str() {
            let decoded = percent_encoding::percent_decode_str(host).decode_utf8_lossy();
            if decoded.starts_with('/') {
                files.resolve(&decoded).map_err(StepError::Params)?;
            }
        }
        let mut pairs = parsed.query_pairs().into_owned().collect::<Vec<_>>();
        let mut changed = false;
        for (key, value) in &mut pairs {
            if matches!(
                key.as_str(),
                "sslrootcert"
                    | "ssl-root-cert"
                    | "sslca"
                    | "ssl-ca"
                    | "sslcert"
                    | "ssl-cert"
                    | "sslkey"
                    | "ssl-key"
                    | "socket"
            ) || (key == "host" && value.starts_with('/'))
            {
                *value = files
                    .resolve(value)
                    .map_err(StepError::Params)?
                    .to_string_lossy()
                    .into_owned();
                changed = true;
            }
        }
        if changed {
            parsed.query_pairs_mut().clear().extend_pairs(pairs);
            return Ok(parsed.into());
        }
        return Ok(url.to_owned());
    }
    if matches!(
        url.split('?').next(),
        Some("sqlite::memory:" | "sqlite://:memory:")
    ) {
        return Ok(url.to_owned());
    }
    let opts = url
        .parse::<sqlx::sqlite::SqliteConnectOptions>()
        .map_err(|e| StepError::Params(e.to_string()))?;
    let path = files
        .resolve(&opts.get_filename().to_string_lossy())
        .map_err(StepError::Params)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = path.as_os_str().to_owned();
        sidecar.push(suffix);
        files
            .check(Path::new(&sidecar))
            .map_err(StepError::Params)?;
    }
    let name = path
        .to_str()
        .ok_or_else(|| StepError::Params("Invalid SQLite path".into()))?;
    let encoded = percent_encoding::utf8_percent_encode(name, percent_encoding::NON_ALPHANUMERIC);
    let query = url.find('?').map(|i| &url[i..]).unwrap_or("");
    Ok(format!("sqlite://{encoded}{query}"))
}

/// A boolean param, without templates.
fn flag(step: &Step, key: &str, default: bool) -> bool {
    match step.params.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => matches!(s.as_str(), "true" | "yes" | "1"),
        _ => default,
    }
}

/// The `into` variable name, or a default.
fn into<D: BrowserDriver>(
    r: &Runner<'_, D>,
    step: &Step,
    default: &str,
) -> Result<String, StepError> {
    Ok(r.opt_render(step, "into")?
        .unwrap_or_else(|| default.to_owned()))
}

/// A param as a typed value: `"{{rows}}"` gives the variable itself (a list
/// stays a list), other strings are rendered, objects and arrays are
/// rendered inside.
pub(crate) fn typed<D: BrowserDriver>(r: &Runner<'_, D>, raw: &Value) -> Result<Value, StepError> {
    if let Value::String(s) = raw {
        let t = s.trim();
        let whole = t
            .strip_prefix("{{")
            .and_then(|x| x.strip_suffix("}}"))
            .map(str::trim)
            .filter(|n| !n.contains("{{") && !n.contains("}}") && !n.starts_with("secret:"));
        if let Some(v) = whole.and_then(|n| r.scope().lookup(n).cloned()) {
            return Ok(v);
        }
    }
    r.render_json(raw)
}

fn param<D: BrowserDriver>(r: &Runner<'_, D>, step: &Step, key: &str) -> Result<Value, StepError> {
    let raw = step
        .params
        .get(key)
        .ok_or_else(|| StepError::Params(format!("missing '{key}'")))?;
    typed(r, raw)
}

/// Rows for writing: a list of lists or of objects. A JSON text is parsed.
fn rows_param<D: BrowserDriver>(
    r: &Runner<'_, D>,
    step: &Step,
    key: &str,
) -> Result<Vec<Value>, StepError> {
    let v = param(r, step, key)?;
    let v = match v {
        Value::String(s) if s.trim_start().starts_with('[') => serde_json::from_str(&s)
            .map_err(|e| StepError::Params(format!("'{key}' is not valid JSON: {e}")))?,
        other => other,
    };
    Ok(match v {
        Value::Array(rows) => {
            // A single flat row is written as one row.
            if rows.iter().all(|x| !x.is_array() && !x.is_object()) {
                vec![Value::Array(rows)]
            } else {
                rows
            }
        }
        obj @ Value::Object(_) => vec![obj],
        Value::Null => Vec::new(),
        other => vec![Value::Array(vec![other])],
    })
}

/// Values given for `add`, `contains`, `remove`: one value or a list.
fn values_param<D: BrowserDriver>(
    r: &Runner<'_, D>,
    step: &Step,
) -> Result<Vec<String>, StepError> {
    Ok(match param(r, step, "value")? {
        Value::Array(a) => a.iter().map(as_text).collect(),
        v => vec![as_text(&v)],
    })
}

fn as_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn pick_index(step: &Step, len: usize, rng: &mut Rng, index: Option<u64>) -> usize {
    if flag(step, "random", false) {
        rng.below(len as u64) as usize
    } else {
        index.unwrap_or(0) as usize
    }
}

/// `data.list`: a text file with one item per line, shared by every job.
async fn list<D: BrowserDriver>(r: &mut Runner<'_, D>, step: &Step) -> Result<(), StepError> {
    let op = r.render(step, "op")?;
    let path = r.path(step)?;
    let lock = shared::file_lock(&path);
    let _guard = lock.lock().await;
    let content = read_or_empty(&path).await.map_err(|e| file_err(&path, e))?;
    let mut items: Vec<String> = content
        .lines()
        .map(|l| l.trim_end_matches('\r').to_owned())
        .filter(|l| !l.is_empty())
        .collect();
    let index = match step.params.get("index") {
        Some(_) => Some(r.num(step, "index", 0)?),
        None => None,
    };
    let mut changed = false;
    let result: Option<(String, Value)> = match op.as_str() {
        "take" | "get" => {
            if items.is_empty() {
                return Err(StepError::Data(format!("list {} is empty", path.display())));
            }
            let i = pick_index(step, items.len(), &mut Rng::new(), index);
            if i >= items.len() {
                return Err(StepError::Data(format!(
                    "list {} has {} items; no item {i}",
                    path.display(),
                    items.len()
                )));
            }
            let item = if op == "take" {
                changed = true;
                items.remove(i)
            } else {
                items[i].clone()
            };
            Some((into(r, step, "item")?, Value::String(item)))
        }
        "add" => {
            let unique = flag(step, "unique", false);
            let at_start = flag(step, "first", false);
            let mut added = 0;
            for v in values_param(r, step)? {
                for line in v.lines().filter(|l| !l.is_empty()) {
                    if unique && items.iter().any(|x| x == line) {
                        continue;
                    }
                    if at_start {
                        items.insert(added, line.to_owned());
                    } else {
                        items.push(line.to_owned());
                    }
                    added += 1;
                }
            }
            changed = added > 0;
            None
        }
        "count" => Some((into(r, step, "count")?, json!(items.len()))),
        "contains" => {
            let wanted = values_param(r, step)?;
            let found = wanted.iter().all(|w| items.iter().any(|x| x == w));
            Some((into(r, step, "found")?, json!(found)))
        }
        "remove" => {
            let gone = values_param(r, step)?;
            let before = items.len();
            items.retain(|x| !gone.contains(x));
            changed = items.len() != before;
            Some((into(r, step, "removed")?, json!(before - items.len())))
        }
        "read" => Some((
            into(r, step, "list")?,
            Value::Array(items.iter().cloned().map(Value::String).collect()),
        )),
        "shuffle" => {
            let mut rng = Rng::new();
            for i in (1..items.len()).rev() {
                items.swap(i, rng.below(i as u64 + 1) as usize);
            }
            changed = true;
            None
        }
        "clear" => {
            changed = !items.is_empty();
            items.clear();
            None
        }
        other => {
            return Err(StepError::Params(format!(
                "unknown list op '{other}' (take, get, add, count, contains, remove, read, \
                 shuffle, clear)"
            )));
        }
    };
    if changed {
        let mut out = items.join("\n");
        if !out.is_empty() {
            out.push('\n');
        }
        write_atomic(&path, out.as_bytes())
            .await
            .map_err(|e| file_err(&path, e))?;
    }
    if let Some((name, value)) = result {
        r.vars.insert(name, value);
    }
    Ok(())
}

/// A CSV file read as a header and rows.
struct Csv {
    header: Vec<String>,
    rows: Vec<Vec<String>>,
    delimiter: u8,
}

impl Csv {
    fn parse(content: &str, delimiter: Option<u8>) -> Result<Self, String> {
        let first = content.lines().next().unwrap_or("");
        let delimiter = delimiter.unwrap_or_else(|| {
            b",;\t"
                .iter()
                .copied()
                .max_by_key(|d| first.bytes().filter(|b| b == d).count())
                .filter(|d| first.as_bytes().contains(d))
                .unwrap_or(b',')
        });
        let mut rd = csv::ReaderBuilder::new()
            .delimiter(delimiter)
            .flexible(true)
            .has_headers(false)
            .from_reader(content.as_bytes());
        let mut records = rd.records();
        let header = match records.next() {
            Some(h) => h
                .map_err(|e| e.to_string())?
                .iter()
                .map(str::to_owned)
                .collect(),
            None => Vec::new(),
        };
        let mut rows = Vec::new();
        for rec in records {
            let rec = rec.map_err(|e| e.to_string())?;
            if rec.iter().all(str::is_empty) {
                continue;
            }
            rows.push(rec.iter().map(str::to_owned).collect());
        }
        Ok(Self {
            header,
            rows,
            delimiter,
        })
    }

    fn object(&self, row: &[String]) -> Value {
        let mut m = Map::new();
        for (i, name) in self.header.iter().enumerate() {
            m.insert(
                name.clone(),
                Value::String(row.get(i).cloned().unwrap_or_default()),
            );
        }
        Value::Object(m)
    }

    /// A row from an object (by column name, adding new columns) or a list.
    fn row_from(&mut self, v: &Value) -> Vec<String> {
        match v {
            Value::Object(m) => {
                if self.header.is_empty() {
                    self.header = m.keys().cloned().collect();
                }
                for k in m.keys() {
                    if !self.header.contains(k) {
                        self.header.push(k.clone());
                    }
                }
                self.header
                    .iter()
                    .map(|h| m.get(h).map(as_text).unwrap_or_default())
                    .collect()
            }
            Value::Array(a) => a.iter().map(as_text).collect(),
            other => vec![as_text(other)],
        }
    }

    fn matches(&self, row: &[String], filter: &Map<String, Value>) -> bool {
        filter.iter().all(|(col, want)| {
            let Some(i) = self.header.iter().position(|h| h == col) else {
                return false;
            };
            row.get(i).map(String::as_str).unwrap_or("") == as_text(want)
        })
    }

    fn write(&self) -> Result<Vec<u8>, String> {
        let mut w = csv::WriterBuilder::new()
            .delimiter(self.delimiter)
            .flexible(true)
            .from_writer(Vec::new());
        if !self.header.is_empty() {
            w.write_record(&self.header).map_err(|e| e.to_string())?;
        }
        for row in &self.rows {
            w.write_record(row).map_err(|e| e.to_string())?;
        }
        w.into_inner().map_err(|e| e.to_string())
    }
}

/// `data.table`: a CSV file with a header row, shared by every job.
async fn table<D: BrowserDriver>(r: &mut Runner<'_, D>, step: &Step) -> Result<(), StepError> {
    let op = r.render(step, "op")?;
    let path = r.path(step)?;
    let delimiter = r.opt_render(step, "delimiter")?.map(|d| {
        if d == "\\t" || d == "tab" {
            b'\t'
        } else {
            d.bytes().next().unwrap_or(b',')
        }
    });
    let lock = shared::file_lock(&path);
    let _guard = lock.lock().await;
    let content = read_or_empty(&path).await.map_err(|e| file_err(&path, e))?;
    let mut t = Csv::parse(&content, delimiter).map_err(|e| table_err(&path, e))?;
    let filter = match step.params.get("where") {
        None | Some(Value::Null) => None,
        Some(raw) => match typed(r, raw)? {
            Value::Object(m) => Some(m),
            _ => {
                return Err(StepError::Params(
                    "'where' must be an object: {\"column\": \"value\"}".into(),
                ));
            }
        },
    };
    let index = match step.params.get("index") {
        Some(_) => Some(r.num(step, "index", 0)?),
        None => None,
    };
    let mut changed = false;
    let result: Option<(String, Value)> = match op.as_str() {
        "take" | "get" => {
            let candidates: Vec<usize> = (0..t.rows.len())
                .filter(|&i| filter.as_ref().is_none_or(|f| t.matches(&t.rows[i], f)))
                .collect();
            if candidates.is_empty() {
                return Err(StepError::Data(format!(
                    "table {} has no {}rows",
                    path.display(),
                    if filter.is_some() { "matching " } else { "" }
                )));
            }
            let k = pick_index(step, candidates.len(), &mut Rng::new(), index);
            let Some(&i) = candidates.get(k) else {
                return Err(StepError::Data(format!(
                    "table {} has {} rows; no row {k}",
                    path.display(),
                    candidates.len()
                )));
            };
            let row = t.object(&t.rows[i]);
            if op == "take" {
                t.rows.remove(i);
                changed = true;
            }
            Some((into(r, step, "row")?, row))
        }
        "add" => {
            let rows = rows_param(r, step, "row")?;
            for row in &rows {
                let row = t.row_from(row);
                t.rows.push(row);
            }
            changed = !rows.is_empty();
            None
        }
        "count" => {
            let n = t
                .rows
                .iter()
                .filter(|row| filter.as_ref().is_none_or(|f| t.matches(row, f)))
                .count();
            Some((into(r, step, "count")?, json!(n)))
        }
        "find" | "read" => {
            let all: Vec<Value> = t
                .rows
                .iter()
                .filter(|row| filter.as_ref().is_none_or(|f| t.matches(row, f)))
                .map(|row| t.object(row))
                .collect();
            if op == "read" || flag(step, "all", false) {
                Some((into(r, step, "rows")?, Value::Array(all)))
            } else {
                Some((
                    into(r, step, "row")?,
                    all.into_iter().next().unwrap_or(Value::Null),
                ))
            }
        }
        "update" => {
            let Some(f) = &filter else {
                return Err(StepError::Params("update needs 'where'".into()));
            };
            let set = match step.params.get("set") {
                Some(raw) => match typed(r, raw)? {
                    Value::Object(m) => m,
                    _ => return Err(StepError::Params("'set' must be an object".into())),
                },
                None => return Err(StepError::Params("update needs 'set'".into())),
            };
            for k in set.keys() {
                if !t.header.contains(k) {
                    t.header.push(k.clone());
                }
            }
            let width = t.header.len();
            let cols: Vec<(usize, String)> = set
                .iter()
                .map(|(k, v)| (t.header.iter().position(|h| h == k).unwrap(), as_text(v)))
                .collect();
            let mut n = 0;
            for i in 0..t.rows.len() {
                if t.matches(&t.rows[i], f) {
                    let row = &mut t.rows[i];
                    row.resize(width.max(row.len()), String::new());
                    for (c, v) in &cols {
                        row[*c] = v.clone();
                    }
                    n += 1;
                }
            }
            changed = n > 0;
            Some((into(r, step, "updated")?, json!(n)))
        }
        "remove" => {
            let Some(f) = &filter else {
                return Err(StepError::Params("remove needs 'where'".into()));
            };
            let before = t.rows.len();
            let header = t.header.clone();
            let probe = Csv {
                header,
                rows: Vec::new(),
                delimiter: t.delimiter,
            };
            t.rows.retain(|row| !probe.matches(row, f));
            changed = t.rows.len() != before;
            Some((into(r, step, "removed")?, json!(before - t.rows.len())))
        }
        "clear" => {
            changed = !t.rows.is_empty();
            t.rows.clear();
            None
        }
        other => {
            return Err(StepError::Params(format!(
                "unknown table op '{other}' (take, get, add, count, find, read, update, \
                 remove, clear)"
            )));
        }
    };
    if changed {
        let bytes = t.write().map_err(|e| table_err(&path, e))?;
        write_atomic(&path, &bytes)
            .await
            .map_err(|e| file_err(&path, e))?;
    }
    if let Some((name, value)) = result {
        r.vars.insert(name, value);
    }
    Ok(())
}

fn table_err(path: &Path, e: String) -> StepError {
    StepError::Data(format!("table {}: {e}", path.display()))
}

/// `data.global`: values and counters shared by every run in this process.
fn global<D: BrowserDriver>(r: &mut Runner<'_, D>, step: &Step) -> Result<(), StepError> {
    let op = r.render(step, "op")?;
    let name = r.render(step, "name")?;
    let value = match step.params.get("value") {
        Some(raw) => Some(typed(r, raw)?),
        None => None,
    };
    let by = match step.params.get("by") {
        Some(raw) => match typed(r, raw)? {
            Value::Number(n) => n.as_f64().unwrap_or(1.0),
            v => as_text(&v)
                .trim()
                .parse()
                .map_err(|_| StepError::Params("'by' must be a number".into()))?,
        },
        None => 1.0,
    };
    let out = shared::with_globals(|g| -> Result<Option<Value>, StepError> {
        Ok(match op.as_str() {
            "set" => {
                g.insert(name.clone(), value.clone().unwrap_or(Value::Null));
                None
            }
            "setIfMissing" => Some(
                g.entry(name.clone())
                    .or_insert_with(|| value.clone().unwrap_or(Value::Null))
                    .clone(),
            ),
            "get" => Some(
                g.get(&name)
                    .cloned()
                    .or_else(|| value.clone())
                    .unwrap_or(Value::Null),
            ),
            "incr" => {
                let cur = match g.get(&name) {
                    Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
                    Some(Value::String(s)) => s.trim().parse().unwrap_or(0.0),
                    _ => 0.0,
                };
                let v = text::number(cur + by);
                g.insert(name.clone(), v.clone());
                Some(v)
            }
            "delete" => g
                .remove(&name)
                .map(|_| Value::Bool(true))
                .or(Some(Value::Bool(false))),
            other => {
                return Err(StepError::Params(format!(
                    "unknown global op '{other}' (set, setIfMissing, get, incr, delete)"
                )));
            }
        })
    })?;
    if let Some(v) = out {
        let into = r.opt_render(step, "into")?.unwrap_or_else(|| name.clone());
        r.vars.insert(into, v);
    }
    Ok(())
}

/// `data.parse`: JSONPath on JSON; CSS or XPath on HTML/XML (parsed by the
/// browser, which knows real-world HTML best).
async fn parse<D: BrowserDriver>(r: &mut Runner<'_, D>, step: &Step) -> Result<(), StepError> {
    let input = param(r, step, "input")?;
    let into = r.render(step, "into")?;
    let all = flag(step, "all", false);
    let value = if let Some(path) = r.opt_render(step, "json")? {
        let doc = match input {
            Value::String(s) => serde_json::from_str(&s)
                .map_err(|e| StepError::Data(format!("input is not JSON: {e}")))?,
            // An HTTP response variable: parse its body.
            Value::Object(ref m) if m.contains_key("body") && m.contains_key("status") => {
                match &m["body"] {
                    Value::String(s) => serde_json::from_str(s).unwrap_or(Value::String(s.clone())),
                    other => other.clone(),
                }
            }
            other => other,
        };
        let found = text::json_path(&doc, &path).map_err(StepError::Params)?;
        if all {
            Value::Array(found)
        } else {
            found.into_iter().next().unwrap_or(Value::Null)
        }
    } else {
        let (kind, query) = match (r.opt_render(step, "css")?, r.opt_render(step, "xpath")?) {
            (Some(css), _) => ("css", css),
            (None, Some(xp)) => ("xpath", xp),
            _ => {
                return Err(StepError::Params(
                    "data.parse needs 'json', 'css' or 'xpath'".into(),
                ));
            }
        };
        let html = match input {
            Value::String(s) => s,
            Value::Object(m) if m.get("body").is_some_and(Value::is_string) => {
                m["body"].as_str().unwrap_or_default().to_owned()
            }
            other => as_text(&other),
        };
        let attr = r.opt_render(step, "attr")?.unwrap_or_else(|| "text".into());
        let xml = flag(step, "xml", false);
        let script = format!(
            "(() => {{ const html = {html}, q = {q}, attr = {attr}, all = {all};\n\
             const doc = new DOMParser().parseFromString(html, {mime});\n\
             let nodes = [];\n\
             if ({kind} === 'css') nodes = Array.from(doc.querySelectorAll(q));\n\
             else {{ const r = doc.evaluate(q, doc, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null);\n\
               for (let i = 0; i < r.snapshotLength; i++) nodes.push(r.snapshotItem(i)); }}\n\
             const val = n => {{\n\
               if (n.nodeType !== 1) return n.nodeValue ?? n.textContent;\n\
               if (attr === 'text') return n.textContent.replace(/\\s+/g, ' ').trim();\n\
               if (attr === 'html') return n.outerHTML;\n\
               if (attr === 'inner') return n.innerHTML;\n\
               return n.getAttribute(attr);\n\
             }};\n\
             const vals = nodes.map(val);\n\
             return all ? vals : (vals.length ? vals[0] : null); }})()",
            html = json!(html),
            q = json!(query),
            attr = json!(attr),
            all = all,
            kind = json!(kind),
            mime = json!(if xml { "application/xml" } else { "text/html" }),
        );
        r.driver.evaluate(&script).await?
    };
    r.vars.insert(into, value);
    Ok(())
}

/// `data.text`: one text operation, result in `into`.
fn text_op<D: BrowserDriver>(r: &mut Runner<'_, D>, step: &Step) -> Result<(), StepError> {
    let op = r.render(step, "op")?;
    let into = r.render(step, "into")?;
    let input = || -> Result<String, StepError> {
        match step.params.get("input") {
            Some(Value::String(s)) => expr::render(s, &r.scope()).map_err(StepError::Expr),
            Some(other) => Ok(as_text(&r.render_json(other)?)),
            None => Err(StepError::Params(format!("op '{op}' needs 'input'"))),
        }
    };
    let mut rng = Rng::new();
    let value = match op.as_str() {
        "spin" => json!(text::spin(&input()?, &mut rng)),
        "random" => {
            let len = r.num(step, "length", 8)? as usize;
            let chars = r.opt_render(step, "chars")?.unwrap_or_default();
            json!(text::random_string(len, &chars, &mut rng))
        }
        "number" => {
            let min = r.signed(step, "min", 0.0)? as i64;
            let max = r.signed(step, "max", 100.0)? as i64;
            json!(rng.range(min, max))
        }
        "uuid" => json!(text::uuid(&mut rng)),
        "translit" => json!(text::translit(&input()?)),
        "upper" => json!(input()?.to_uppercase()),
        "lower" => json!(input()?.to_lowercase()),
        "title" => json!(text::title_case(&input()?)),
        "trim" => json!(input()?.trim()),
        "length" => json!(input()?.chars().count()),
        "replace" => {
            let s = input()?;
            let find = r.render(step, "find")?;
            let with = r.opt_render(step, "with")?.unwrap_or_default();
            if flag(step, "regex", false) {
                let re = regex::Regex::new(&find)
                    .map_err(|e| StepError::Params(format!("bad pattern: {e}")))?;
                json!(re.replace_all(&s, with.as_str()))
            } else {
                json!(s.replace(&find, &with))
            }
        }
        "split" => {
            let s = input()?;
            let sep = r.opt_render(step, "separator")?;
            let parts: Vec<Value> = match sep.as_deref() {
                None | Some("\\n") => s.lines().map(|x| json!(x.trim())).collect(),
                Some(sep) => s.split(sep).map(|x| json!(x.trim())).collect(),
            };
            Value::Array(
                parts
                    .into_iter()
                    .filter(|v| v.as_str().is_some_and(|x| !x.is_empty()))
                    .collect(),
            )
        }
        "join" => {
            let items = match param(r, step, "items")? {
                Value::Array(a) => a,
                other => vec![other],
            };
            let sep = r
                .opt_render(step, "separator")?
                .unwrap_or_else(|| ",".into());
            let sep = if sep == "\\n" { "\n".to_owned() } else { sep };
            json!(items.iter().map(as_text).collect::<Vec<_>>().join(&sep))
        }
        "substring" => {
            let s = input()?;
            let start = r.num(step, "start", 0)? as usize;
            let len = match step.params.get("length") {
                Some(_) => r.num(step, "length", 0)? as usize,
                None => usize::MAX,
            };
            json!(s.chars().skip(start).take(len).collect::<String>())
        }
        "between" => {
            let s = input()?;
            let left = r.render(step, "left")?;
            let right = r.render(step, "right")?;
            let found = s.find(&left).and_then(|i| {
                let rest = &s[i + left.len()..];
                rest.find(&right).map(|j| rest[..j].to_owned())
            });
            found.map(Value::String).unwrap_or(Value::Null)
        }
        "base64" => {
            use base64::Engine;
            json!(base64::engine::general_purpose::STANDARD.encode(input()?))
        }
        "unbase64" => {
            use base64::Engine;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(input()?.trim())
                .map_err(|e| StepError::Data(format!("not base64: {e}")))?;
            json!(String::from_utf8_lossy(&bytes))
        }
        "urlencode" => json!(text::url_encode(&input()?)),
        "urldecode" => json!(text::url_decode(&input()?)),
        "md5" => {
            use md5::Digest;
            json!(hex(&md5::Md5::digest(input()?.as_bytes())))
        }
        "sha1" => {
            use sha1::Digest;
            json!(hex(&sha1::Sha1::digest(input()?.as_bytes())))
        }
        "sha256" => {
            use sha2::Digest;
            json!(hex(&sha2::Sha256::digest(input()?.as_bytes())))
        }
        "math" => text::number(text::math(&input()?).map_err(StepError::Expr)?),
        "now" => {
            let fmt = r
                .opt_render(step, "format")?
                .unwrap_or_else(|| "%Y-%m-%d %H:%M:%S".into());
            json!(chrono::Local::now().format(&fmt).to_string())
        }
        other => {
            return Err(StepError::Params(format!(
                "unknown text op '{other}' (spin, random, number, uuid, translit, upper, lower, \
                 title, trim, length, replace, split, join, substring, between, base64, \
                 unbase64, urlencode, urldecode, md5, sha1, sha256, math, now)"
            )));
        }
    };
    r.vars.insert(into, value);
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
