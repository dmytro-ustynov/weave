const files = fs.list(inputs.folder, 'orders-*.csv');
const rows = files.flatMap((f) => csv.read(f.path).map((r) => ({ file: f.name, ...r })));
const total = rows.reduce((s, r) => s + Number(r.price) * Number(r.qty), 0);
csv.write('summary.csv', rows);
log(`${rows.length} rows from ${files.length} files`);
return { total, rows: rows.length };
