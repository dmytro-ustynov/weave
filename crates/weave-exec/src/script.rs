//! `ext.script`: JavaScript that runs inside Weave (QuickJS), not in the
//! page, with helpers for files, folders, CSV and JSON.
//!
//! Scripts are synchronous. They see `vars` and `inputs`; changes to `vars`
//! and a returned object both become scenario variables.

use crate::files::Files;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde_json::{Value, json};

/// JS side of the helpers: thin wrappers around one native call.
const PRELUDE: &str = r#"
const __call = (op, ...args) => {
  const r = JSON.parse(__weave(op, JSON.stringify(args)));
  if (r && typeof r === 'object' && '__error' in r) throw new Error(r.__error);
  return r;
};
const fs = {
  readText: (p) => __call('readText', p),
  readLines: (p) => __call('readText', p).split(/\r?\n/).filter((l) => l.trim() !== ''),
  readJson: (p) => JSON.parse(__call('readText', p)),
  writeText: (p, s) => __call('writeText', p, String(s)),
  appendText: (p, s) => __call('appendText', p, String(s)),
  writeJson: (p, v) => __call('writeText', p, JSON.stringify(v, null, 2)),
  list: (dir, pattern) => __call('list', dir ?? '.', pattern ?? '*'),
  glob: (pattern) => __call('glob', pattern),
  exists: (p) => __call('exists', p),
  stat: (p) => __call('stat', p),
  mkdir: (p) => __call('mkdir', p),
  copy: (from, to) => __call('copy', from, to),
  move: (from, to) => __call('move', from, to),
  remove: (p) => __call('remove', p),
};
const csv = {
  read: (p, opts) => csv.parse(fs.readText(p), opts),
  parse: (text, opts) => {
    const o = opts ?? {};
    const rows = __call('csvParse', String(text), { ...o, header: false });
    if (o.header === false) return rows;
    const [head, ...rest] = rows;
    return rest.map((r) => Object.fromEntries((head ?? []).map((h, i) => [h, r[i] ?? ''])));
  },
  stringify: (rows, opts) => {
    // JSON objects lose key order on the way to Rust; keep it from JS.
    const o = { ...(opts ?? {}) };
    if (!o.columns) {
      const cols = [];
      for (const r of rows) if (r && typeof r === 'object' && !Array.isArray(r))
        for (const k of Object.keys(r)) if (!cols.includes(k)) cols.push(k);
      if (cols.length) o.columns = cols;
    }
    return __call('csvWrite', rows, o);
  },
  write: (p, rows, opts) => fs.writeText(p, csv.stringify(rows, opts)),
  append: (p, rows, opts) => {
    const header = !fs.exists(p) || fs.stat(p).size === 0;
    return fs.appendText(p, csv.stringify(rows, { ...(opts ?? {}), header }));
  },
};
const path = {
  join: (...parts) => parts.filter((x) => x !== '' && x != null).join('/').replace(/\/+/g, '/'),
  base: (p) => String(p).replace(/\/+$/, '').split('/').pop(),
  dir: (p) => { const s = String(p).replace(/\/+$/, ''); const i = s.lastIndexOf('/'); return i < 0 ? '.' : (i === 0 ? '/' : s.slice(0, i)); },
  ext: (p) => { const b = path.base(p); const i = b.lastIndexOf('.'); return i <= 0 ? '' : b.slice(i); },
  resolve: (p) => __call('resolve', p),
};
const __log = [];
const log = (...a) => { __log.push(a.map((x) => typeof x === 'string' ? x : JSON.stringify(x)).join(' ')); };
const console = { log, info: log, warn: log, error: log };
"#;

pub struct Outcome {
    pub vars: BTreeMap<String, Value>,
    pub result: Value,
    pub log: Vec<String>,
}

/// Run `body` with `vars` and `inputs`. Relative paths resolve against
/// `base`. Blocks: call from `spawn_blocking`.
pub fn run(
    body: &str,
    vars: &BTreeMap<String, Value>,
    inputs: &BTreeMap<String, Value>,
    files: Files,
    timeout: Duration,
) -> Result<Outcome, String> {
    use rquickjs::{Context, Function, Runtime};

    let rt = Runtime::new().map_err(|e| e.to_string())?;
    rt.set_memory_limit(512 * 1024 * 1024);
    let deadline = Instant::now() + timeout;
    rt.set_interrupt_handler(Some(Box::new(move || Instant::now() > deadline)));
    let ctx = Context::full(&rt).map_err(|e| e.to_string())?;

    let prefix = format!(
        "(function() {{\n{PRELUDE}\nconst vars = {};\nconst inputs = {};\nconst outDir = {};\n\
         const __r = (function(vars, inputs) {{\n",
        serde_json::to_string(vars).map_err(|e| e.to_string())?,
        serde_json::to_string(inputs).map_err(|e| e.to_string())?,
        serde_json::to_string(&files.base.display().to_string()).map_err(|e| e.to_string())?,
    );
    // Error positions are reported in lines of the user's script.
    let offset = prefix.matches('\n').count();
    let source = format!(
        "{prefix}{body}\n}})(vars, inputs);\n\
         return JSON.stringify({{ vars, result: __r === undefined ? null : __r, log: __log }});\n}})()"
    );
    let out: String = ctx.with(|ctx| -> Result<String, String> {
        let f = Function::new(ctx.clone(), move |op: String, args: String| -> String {
            let args: Vec<Value> = serde_json::from_str(&args).unwrap_or_default();
            match dispatch(&files, &op, &args) {
                Ok(v) => v.to_string(),
                Err(e) => json!({ "__error": e }).to_string(),
            }
        })
        .map_err(|e| e.to_string())?;
        ctx.globals().set("__weave", f).map_err(|e| e.to_string())?;
        match ctx.eval::<String, _>(source) {
            Ok(s) => Ok(s),
            Err(rquickjs::Error::Exception) => {
                let ex = ctx.catch();
                let msg = ex
                    .as_object()
                    .and_then(|o| o.get::<_, String>("message").ok())
                    .or_else(|| ex.as_string().and_then(|s| s.to_string().ok()))
                    .unwrap_or_else(|| "script error".into());
                let stack = ex
                    .as_object()
                    .and_then(|o| o.get::<_, String>("stack").ok())
                    .unwrap_or_default();
                if Instant::now() > deadline {
                    return Err(format!("script took longer than {}s", timeout.as_secs()));
                }
                // The first stack line inside the user's code says where.
                let at = stack
                    .lines()
                    .filter_map(|l| {
                        let n = l.split("eval_script:").nth(1)?;
                        n.split(':').next()?.parse::<usize>().ok()
                    })
                    .find(|n| *n > offset && *n <= offset + body.lines().count())
                    .map(|n| format!(" (line {})", n - offset))
                    .unwrap_or_default();
                Err(format!("{msg}{at}"))
            }
            Err(e) => Err(e.to_string()),
        }
    })?;
    let v: Value = serde_json::from_str(&out).map_err(|e| e.to_string())?;
    let vars = match &v["vars"] {
        Value::Object(m) => m.clone().into_iter().collect(),
        _ => BTreeMap::new(),
    };
    let log = v["log"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    Ok(Outcome {
        vars,
        result: v["result"].clone(),
        log,
    })
}

fn arg_str(args: &[Value], i: usize) -> Result<&str, String> {
    args.get(i)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("argument {} must be a string", i + 1))
}

fn io(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

fn parent_dirs(p: &Path) -> Result<(), String> {
    match p.parent().filter(|d| !d.as_os_str().is_empty()) {
        Some(d) => weave_schema::private_fs::create_dir_all(d).map_err(io(d)),
        None => Ok(()),
    }
}

// std::fs::copy also copies potentially public source permissions.
fn copy_file(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut source = std::fs::File::open(from)?;
    if !source.metadata()?.is_file() || from == to {
        return Err(std::io::Error::other("expected distinct regular files"));
    }
    let mut dest = weave_schema::private_fs::create(to)?;
    std::io::copy(&mut source, &mut dest)?;
    Ok(())
}

fn stat_json(p: &Path) -> Result<Value, String> {
    let m = std::fs::metadata(p).map_err(io(p))?;
    let modified = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64);
    Ok(json!({
        "name": p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        "path": p.display().to_string(),
        "size": m.len(),
        "dir": m.is_dir(),
        "modified": modified,
    }))
}

fn dispatch(files: &Files, op: &str, args: &[Value]) -> Result<Value, String> {
    let path = |i| files.resolve(arg_str(args, i)?);
    match op {
        "resolve" => Ok(json!(path(0)?.display().to_string())),
        "readText" => {
            let p = path(0)?;
            Ok(json!(std::fs::read_to_string(&p).map_err(io(&p))?))
        }
        "writeText" | "appendText" => {
            let p = path(0)?;
            let text = arg_str(args, 1)?;
            parent_dirs(&p)?;
            if op == "writeText" {
                weave_schema::private_fs::write(&p, text).map_err(io(&p))?;
            } else {
                use std::io::Write;
                weave_schema::private_fs::append(&p)
                    .and_then(|mut f| f.write_all(text.as_bytes()))
                    .map_err(io(&p))?;
            }
            Ok(json!(p.display().to_string()))
        }
        "exists" => Ok(json!(path(0)?.exists())),
        "stat" => stat_json(&path(0)?),
        "mkdir" => {
            let p = path(0)?;
            weave_schema::private_fs::create_dir_all(&p).map_err(io(&p))?;
            Ok(Value::Null)
        }
        "copy" | "move" => {
            let (from, to) = if op == "move" {
                (
                    files.entry(arg_str(args, 0)?)?,
                    files.entry(arg_str(args, 1)?)?,
                )
            } else {
                (path(0)?, path(1)?)
            };
            // Copying into a folder keeps the file name.
            let to = if to.is_dir() {
                let dest = to.join(from.file_name().unwrap_or_default());
                if op == "move" {
                    files.checked_entry(&dest)?
                } else {
                    files.check(&dest)?
                }
            } else {
                to
            };
            parent_dirs(&to)?;
            if op == "copy" {
                copy_file(&from, &to).map_err(io(&from))?;
            } else if let Err(e) = std::fs::rename(&from, &to) {
                if from.is_symlink() || to.is_symlink() {
                    return Err(io(&from)(e));
                }
                // Across disks: copy, then delete.
                copy_file(&from, &to).map_err(io(&from))?;
                std::fs::remove_file(&from).map_err(io(&from))?;
            }
            Ok(json!(to.display().to_string()))
        }
        "remove" => {
            let p = files.entry(arg_str(args, 0)?)?;
            if !p.is_symlink() && p.is_dir() {
                return Err(format!(
                    "{}: fs.remove deletes files, not folders",
                    p.display()
                ));
            }
            match std::fs::remove_file(&p) {
                Ok(()) => Ok(json!(true)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!(false)),
                Err(e) => Err(io(&p)(e)),
            }
        }
        "list" => {
            let dir = path(0)?;
            let pattern = arg_str(args, 1).unwrap_or("*");
            let pat = glob::Pattern::new(pattern).map_err(|e| format!("pattern: {e}"))?;
            let mut out = Vec::new();
            for entry in std::fs::read_dir(&dir).map_err(io(&dir))? {
                let entry = entry.map_err(io(&dir))?;
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || !pat.matches(&name) {
                    continue;
                }
                files.check(&entry.path())?;
                out.push(stat_json(&entry.path())?);
            }
            out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
            Ok(Value::Array(out))
        }
        "glob" => {
            // Walk from the literal prefix without following directory links.
            let raw = weave_schema::paths::expand_tilde(arg_str(args, 0)?);
            let mut parts = raw.components().peekable();
            let mut prefix = files.base.clone();
            while let Some(c) = parts.peek() {
                if c.as_os_str().to_string_lossy().contains(['*', '?', '[']) {
                    break;
                }
                prefix.push(parts.next().unwrap());
            }
            let root = files.check(&prefix)?;
            let suffix: std::path::PathBuf = parts.collect();
            let pat = glob::Pattern::new(&suffix.to_string_lossy())
                .map_err(|e| format!("pattern: {e}"))?;
            let mut opts = glob::MatchOptions::new();
            opts.require_literal_separator = true;
            let mut walk = walkdir::WalkDir::new(&root)
                .min_depth(usize::from(!suffix.as_os_str().is_empty()))
                .follow_root_links(false)
                .sort_by_file_name();
            if !suffix.to_string_lossy().contains("**") {
                walk = walk.max_depth(suffix.components().count());
            }
            let mut out = Vec::new();
            for entry in walk.into_iter().flatten() {
                let p = entry.path();
                if pat.matches_path_with(p.strip_prefix(&root).unwrap(), opts) {
                    files.check(p)?;
                    out.push(stat_json(p)?);
                }
            }
            Ok(Value::Array(out))
        }
        "csvParse" => csv_parse(arg_str(args, 0)?, args.get(1).unwrap_or(&Value::Null)),
        "csvWrite" => csv_write(
            args.first().unwrap_or(&Value::Null),
            args.get(1).unwrap_or(&Value::Null),
        ),
        other => Err(format!("unknown helper '{other}'")),
    }
}

fn delimiter(opts: &Value) -> u8 {
    opts["delimiter"]
        .as_str()
        .and_then(|d| d.bytes().next())
        .unwrap_or(b',')
}

/// Rows as objects keyed by the header (default), or as arrays with
/// `{header: false}`.
fn csv_parse(text: &str, opts: &Value) -> Result<Value, String> {
    let header = opts["header"].as_bool().unwrap_or(true);
    let mut r = csv::ReaderBuilder::new()
        .delimiter(delimiter(opts))
        .has_headers(header)
        .flexible(true)
        .from_reader(text.trim_start_matches('\u{feff}').as_bytes());
    let names: Vec<String> = if header {
        r.headers()
            .map_err(|e| format!("csv: {e}"))?
            .iter()
            .map(str::to_owned)
            .collect()
    } else {
        Vec::new()
    };
    let mut rows = Vec::new();
    for rec in r.records() {
        let rec = rec.map_err(|e| format!("csv: {e}"))?;
        rows.push(if header {
            Value::Object(
                names
                    .iter()
                    .enumerate()
                    .map(|(i, n)| (n.clone(), json!(rec.get(i).unwrap_or(""))))
                    .collect(),
            )
        } else {
            Value::Array(rec.iter().map(|c| json!(c)).collect())
        });
    }
    Ok(Value::Array(rows))
}

fn cell(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn csv_write(rows: &Value, opts: &Value) -> Result<Value, String> {
    let rows = rows.as_array().ok_or("rows must be a list")?;
    let header = opts["header"].as_bool().unwrap_or(true);
    let mut w = csv::WriterBuilder::new()
        .delimiter(delimiter(opts))
        .flexible(true)
        .from_writer(Vec::new());
    // Columns: as given, or every key in order of first appearance.
    let mut columns: Vec<String> = opts["columns"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| c.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if columns.is_empty() {
        for r in rows {
            if let Value::Object(m) = r {
                for k in m.keys() {
                    if !columns.contains(k) {
                        columns.push(k.clone());
                    }
                }
            }
        }
    }
    if header && !columns.is_empty() {
        w.write_record(&columns).map_err(|e| e.to_string())?;
    }
    for r in rows {
        let rec: Vec<String> = match r {
            Value::Object(m) => columns
                .iter()
                .map(|c| cell(m.get(c).unwrap_or(&Value::Null)))
                .collect(),
            Value::Array(a) => a.iter().map(cell).collect(),
            other => vec![cell(other)],
        };
        w.write_record(&rec).map_err(|e| e.to_string())?;
    }
    let bytes = w.into_inner().map_err(|e| e.to_string())?;
    Ok(json!(String::from_utf8_lossy(&bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(body: &str, dir: &Path) -> Result<Outcome, String> {
        let vars = BTreeMap::from([("n".to_owned(), json!(2))]);
        let inputs = BTreeMap::from([("who".to_owned(), json!("me"))]);
        run(
            body,
            &vars,
            &inputs,
            Files::new(dir, &Default::default()),
            Duration::from_secs(5),
        )
    }

    #[test]
    fn files_csv_and_vars() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("in")).unwrap();
        std::fs::write(dir.path().join("in/a.csv"), "sku,price\nA,10\nB,5\n").unwrap();
        std::fs::write(dir.path().join("in/b.csv"), "sku,price\nC,7\n").unwrap();
        std::fs::write(dir.path().join("in/notes.txt"), "x").unwrap();
        let out = go(
            r#"
            const files = fs.list('in', '*.csv');
            const rows = files.flatMap((f) => csv.read(f.path));
            const total = rows.reduce((s, r) => s + Number(r.price), 0);
            csv.write('out/summary.csv', [{ files: files.length, rows: rows.length, total }]);
            csv.append('out/log.csv', [{ who: inputs.who, total }]);
            csv.append('out/log.csv', [{ who: 'again', total: 1 }]);
            vars.n += 1;
            log('total', total);
            return { total, path: path.base(files[0].path) };
            "#,
            dir.path(),
        )
        .unwrap();
        assert_eq!(out.result["total"], 22);
        assert_eq!(out.result["path"], "a.csv");
        assert_eq!(out.vars["n"], 3);
        assert_eq!(out.log, vec!["total 22"]);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("out/summary.csv")).unwrap(),
            "files,rows,total\n2,3,22\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("out/log.csv")).unwrap(),
            "who,total\nme,22\nagain,1\n"
        );
    }

    #[test]
    fn file_helpers_check_derived_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("out");
        std::fs::create_dir_all(dir.join("in")).unwrap();
        std::fs::write(dir.join("report.csv"), "ok").unwrap();
        std::fs::write(dir.join("in/inner.csv"), "ok").unwrap();
        assert_eq!(
            go("return fs.glob('**/*.csv').length", &dir)
                .unwrap()
                .result,
            2
        );
        assert!(go("fs.glob('../*.csv')", &dir).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(tmp.path().join("private"), dir.join("in/report.csv"))
                .unwrap();
            assert!(go("fs.copy('report.csv', 'in')", &dir).is_err());
            assert!(!tmp.path().join("private").exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn move_and_remove_keep_link_targets() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::write(dir.join("original"), "keep").unwrap();
        std::os::unix::fs::symlink("original", dir.join("alias")).unwrap();
        go("fs.move('alias', 'moved')", dir).unwrap();
        assert!(dir.join("moved").is_symlink());
        go("fs.remove('moved')", dir).unwrap();
        assert!(!dir.join("moved").is_symlink());
        assert_eq!(
            std::fs::read_to_string(dir.join("original")).unwrap(),
            "keep"
        );
    }

    #[test]
    fn errors_and_timeouts() {
        let dir = tempfile::tempdir().unwrap();
        let e = go("fs.readText('missing.txt')", dir.path()).err().unwrap();
        assert!(e.contains("missing.txt"), "{e}");
        let e = go("const a = 1;\nthrow new Error('boom')", dir.path())
            .err()
            .unwrap();
        assert_eq!(e, "boom (line 2)");
        let started = Instant::now();
        let e = run(
            "while (true) {}",
            &BTreeMap::new(),
            &BTreeMap::new(),
            Files::new(dir.path(), &Default::default()),
            Duration::from_millis(300),
        )
        .err()
        .unwrap();
        assert!(e.contains("longer than"), "{e}");
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}
