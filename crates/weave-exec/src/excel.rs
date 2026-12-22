//! `data.excelRead` and `data.excelWrite`: .xlsx/.xls/.ods in, .xlsx out.

use std::path::Path;

use calamine::{Data, Reader, open_workbook_auto};
use rust_xlsxwriter::Workbook;
use serde_json::{Map, Value, json};

fn cell(d: &Data) -> Value {
    match d {
        Data::Empty => Value::Null,
        Data::Int(i) => json!(i),
        Data::Float(f) => crate::text::number(*f),
        Data::String(s) => json!(s),
        Data::Bool(b) => json!(b),
        Data::DateTime(dt) => match dt.as_datetime() {
            Some(t) if t.time() == chrono::NaiveTime::MIN => json!(t.date().to_string()),
            Some(t) => json!(t.format("%Y-%m-%d %H:%M:%S").to_string()),
            None => json!(dt.as_f64()),
        },
        Data::DateTimeIso(s) | Data::DurationIso(s) => json!(s),
        Data::Error(e) => json!(format!("#{e:?}")),
    }
}

/// Rows of one sheet (by name, by 0-based number, or the first). With
/// `header`, each row is an object keyed by the first row's cells.
pub fn read(path: &Path, sheet: Option<String>, header: bool) -> Result<Value, String> {
    let mut wb = open_workbook_auto(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let names = wb.sheet_names();
    let name = match sheet {
        None => names.first().cloned(),
        Some(s) => names
            .iter()
            .find(|n| **n == s)
            .cloned()
            .or_else(|| s.parse::<usize>().ok().and_then(|i| names.get(i).cloned())),
    }
    .ok_or_else(|| {
        format!(
            "{}: no such sheet (sheets: {})",
            path.display(),
            names.join(", ")
        )
    })?;
    let range = wb
        .worksheet_range(&name)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let mut rows = range.rows();
    let mut out = Vec::new();
    if header {
        let Some(first) = rows.next() else {
            return Ok(Value::Array(out));
        };
        let keys: Vec<String> = first
            .iter()
            .enumerate()
            .map(|(i, d)| match d {
                Data::Empty => format!("col{}", i + 1),
                d => d.to_string(),
            })
            .collect();
        for row in rows {
            if row.iter().all(|d| matches!(d, Data::Empty)) {
                continue;
            }
            let mut m = Map::new();
            for (k, d) in keys.iter().zip(row.iter()) {
                m.insert(k.clone(), cell(d));
            }
            out.push(Value::Object(m));
        }
    } else {
        for row in rows {
            out.push(Value::Array(row.iter().map(cell).collect()));
        }
    }
    Ok(Value::Array(out))
}

/// Write rows (lists, or objects that become columns under a header row).
/// With `append`, existing rows of every sheet are kept (formatting is not).
/// Returns the number of rows written.
pub fn write(
    path: &Path,
    sheet: Option<String>,
    rows: Vec<Value>,
    append: bool,
) -> Result<usize, String> {
    let target = sheet.unwrap_or_else(|| "Sheet1".into());
    // Existing sheets, as plain values, when appending.
    let mut sheets: Vec<(String, Vec<Vec<Value>>)> = Vec::new();
    if append && path.exists() {
        let mut wb = open_workbook_auto(path).map_err(|e| format!("{}: {e}", path.display()))?;
        for name in wb.sheet_names() {
            let range = wb
                .worksheet_range(&name)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let (r0, c0) = range.start().unwrap_or((0, 0));
            let mut grid: Vec<Vec<Value>> = vec![Vec::new(); r0 as usize];
            for row in range.rows() {
                let mut cells = vec![Value::Null; c0 as usize];
                cells.extend(row.iter().map(cell));
                grid.push(cells);
            }
            sheets.push((name, grid));
        }
    }
    if !sheets.iter().any(|(n, _)| *n == target) {
        sheets.push((target.clone(), Vec::new()));
    }
    let grid = &mut sheets.iter_mut().find(|(n, _)| *n == target).unwrap().1;
    // Objects: a header row (kept from the file when it has one).
    let mut header: Vec<String> = match grid.first() {
        Some(first) if rows.iter().any(Value::is_object) => first
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string())
            })
            .collect(),
        _ => Vec::new(),
    };
    let had_header = !header.is_empty();
    for r in &rows {
        if let Value::Object(m) = r {
            for k in m.keys() {
                if !header.contains(k) {
                    header.push(k.clone());
                }
            }
        }
    }
    if !header.is_empty() {
        let row: Vec<Value> = header.iter().map(|h| json!(h)).collect();
        if had_header {
            grid[0] = row;
        } else {
            grid.insert(0, row);
        }
    }
    for r in &rows {
        grid.push(match r {
            Value::Object(m) => header
                .iter()
                .map(|h| m.get(h).cloned().unwrap_or(Value::Null))
                .collect(),
            Value::Array(a) => a.clone(),
            other => vec![other.clone()],
        });
    }
    let mut wb = Workbook::new();
    for (name, grid) in &sheets {
        let ws = wb.add_worksheet();
        ws.set_name(name).map_err(|e| e.to_string())?;
        for (r, row) in grid.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                let (r, c) = (r as u32, c as u16);
                let res = match v {
                    Value::Null => continue,
                    Value::Bool(b) => ws.write_boolean(r, c, *b).map(|_| ()),
                    Value::Number(n) => {
                        ws.write_number(r, c, n.as_f64().unwrap_or(0.0)).map(|_| ())
                    }
                    Value::String(s) => ws.write_string(r, c, s).map(|_| ()),
                    other => ws.write_string(r, c, other.to_string()).map(|_| ()),
                };
                res.map_err(|e| e.to_string())?;
            }
        }
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        weave_schema::private_fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let file = weave_schema::private_fs::create(path).map_err(|e| e.to_string())?;
    wb.save_to_writer(file)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(rows.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_appends_and_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out/accounts.xlsx");
        let n = write(
            &path,
            Some("Accounts".into()),
            vec![
                json!({"login": "anna", "age": 31}),
                json!({"login": "bob", "age": 2.5}),
            ],
            false,
        )
        .unwrap();
        assert_eq!(n, 2);
        write(
            &path,
            Some("Accounts".into()),
            vec![json!({"login": "carl", "ok": true})],
            true,
        )
        .unwrap();
        write(&path, Some("Other".into()), vec![json!(["x", 1])], true).unwrap();
        let rows = read(&path, Some("Accounts".into()), true).unwrap();
        assert_eq!(
            rows,
            json!([
                {"login": "anna", "age": 31, "ok": null},
                {"login": "bob", "age": 2.5, "ok": null},
                {"login": "carl", "age": null, "ok": true}
            ])
        );
        assert_eq!(
            read(&path, Some("1".into()), false).unwrap(),
            json!([["x", 1]])
        );
        assert!(read(&path, Some("Nope".into()), true).is_err());
    }
}
