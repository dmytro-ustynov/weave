import { useEffect, useState, type ReactNode } from 'react';
import { api } from './api';
import { formatSize } from './FileView';
import type { FileEntry, FileRoot, Json, ScenarioOverview, ScenarioSummary } from './types';

const OPEN_KEY = 'weave-scenario-tree';

/**
 * Scenarios as the root of everything that belongs to them: the flow with its
 * scripts and called scenarios, inputs, other files, results (declared
 * outputs and past runs) and schedules. Sections appear only when they have
 * something in them.
 */
export function ScenarioTree({ scenarios, refreshKey, activeKey, onOpenScenario, onOpenFile, onOpenSchedules }: {
  scenarios: ScenarioSummary[];
  refreshKey: number;
  activeKey: string | null;
  onOpenScenario: (name: string, script?: string) => void;
  onOpenFile: (root: FileRoot, path: string) => void;
  onOpenSchedules: () => void;
}) {
  const [open, setOpen] = useState<Set<string>>(() => new Set(JSON.parse(localStorage.getItem(OPEN_KEY) ?? '[]')));
  const [closedFolders, setClosedFolders] = useState<Set<string>>(() => new Set(JSON.parse(localStorage.getItem('weave-closed-folders') ?? '[]')));
  const [overviews, setOverviews] = useState<Map<string, ScenarioOverview | string>>(new Map());

  const load = (name: string) =>
    api.overview(name).then(
      (o) => setOverviews((m) => new Map(m).set(name, o)),
      (e) => setOverviews((m) => new Map(m).set(name, (e as Error).message)),
    );

  // Load every expanded scenario; reload them when files may have changed.
  useEffect(() => {
    for (const s of scenarios) if (open.has(s.name)) void load(s.name);
  }, [refreshKey, scenarios]); // eslint-disable-line react-hooks/exhaustive-deps

  const flip = (key: string) => {
    if (!open.has(key) && !key.includes('#') && !overviews.has(key)) void load(key);
    setOpen((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      localStorage.setItem(OPEN_KEY, JSON.stringify([...next]));
      return next;
    });
  };

  const flipFolder = (folder: string) => {
    const next = new Set(closedFolders);
    if (next.has(folder)) next.delete(folder);
    else next.add(folder);
    localStorage.setItem('weave-closed-folders', JSON.stringify([...next]));
    setClosedFolders(next);
  };

  const scenarioNode = (s: ScenarioSummary, depth: number) => {
    const expanded = open.has(s.name);
    const o = overviews.get(s.name);
    return (
      <div key={s.name} className="scn">
        <div className={`tree-row scn-head ${activeKey === `scenario:${s.name}` ? 'on' : ''}`} style={{ paddingLeft: 4 + depth * 12 }}>
          <button className="caret-btn" onClick={() => flip(s.name)} aria-label={expanded ? 'Collapse' : 'Expand'}>
            {expanded ? '▾' : '▸'}
          </button>
          <button className="scn-title" onClick={() => onOpenScenario(s.name)} title={s.description ?? s.error ?? s.name}>
            <span className="tree-name">
              {s.title ?? s.name.split('/').pop()}
              <small>{s.error ? 'unreadable' : `${s.name.split('/').pop()} · ${s.steps} steps`}</small>
            </span>
          </button>
        </div>
        {expanded && (
          <div className="scn-body">
            {o === undefined && <Leaf depth={depth + 1} muted label="Loading…" />}
            {typeof o === 'string' && <Leaf depth={depth + 1} muted label={o} />}
            {o && typeof o !== 'string' && body(o, depth + 1)}
          </div>
        )}
      </div>
    );
  };

  const section = (o: ScenarioOverview, id: string, label: string, count: number, depth: number, children: ReactNode, defaultOpen = true) => {
    const key = `${o.name}#${id}`;
    const isOpen = defaultOpen !== open.has(key);
    return (
      <div key={id}>
        <button className="tree-row tree-section" style={{ paddingLeft: 8 + depth * 12 }} onClick={() => flip(key)}>
          <span className="caret">{isOpen ? '▾' : '▸'}</span>
          <span className="tree-name">{label}</span>
          <span className="count">{count}</span>
        </button>
        {isOpen && children}
      </div>
    );
  };

  const body = (o: ScenarioOverview, depth: number) => {
    const d = depth + 1;
    const results = o.outputs.length + o.runs.length;
    return (
      <>
        {section(
          o,
          'flow',
          'Flow',
          o.steps,
          depth,
          <>
            <Leaf depth={d} kind="flow" label="Open the graph" onClick={() => onOpenScenario(o.name)} active={activeKey === `scenario:${o.name}`} />
            {o.scripts.map((sc) => (
              <Leaf
                key={sc.file}
                depth={d}
                kind="js"
                label={sc.file}
                sub={!sc.exists ? 'missing' : `${sc.shared ? 'shared · ' : ''}used by ${sc.steps.join(', ')}`}
                bad={!sc.exists}
                link={sc.shared}
                onClick={sc.exists && sc.path ? () => onOpenScenario(o.name, sc.path) : undefined}
                title={sc.path ?? sc.file}
              />
            ))}
            {o.calls.map((c) => (
              <Leaf
                key={c.scenario}
                depth={d}
                kind="flow"
                label={c.scenario}
                sub={c.exists ? `called by ${c.steps.join(', ')}` : 'missing'}
                bad={!c.exists}
                link
                onClick={c.exists ? () => onOpenScenario(c.scenario) : undefined}
              />
            ))}
          </>,
        )}
        {o.inputs.length > 0 &&
          section(
            o,
            'inputs',
            'Inputs',
            o.inputs.length,
            depth,
            o.inputs.map((i) => (
              <Leaf key={i.name} depth={d} kind={i.kind.slice(0, 4)} label={i.name} sub={i.default !== undefined ? `= ${short(i.default)}` : i.required ? 'required' : 'optional'} title={JSON.stringify(i.default ?? null)} />
            )),
            false,
          )}
        {o.files.length > 0 &&
          section(
            o,
            'files',
            'Files',
            o.files.length,
            depth,
            o.files.map((f) =>
              f.dir ? (
                <Dir key={f.path} root="scenarios" entry={f} depth={d} open={open} flip={flip} onOpenFile={onOpenFile} activeKey={activeKey} />
              ) : (
                <Leaf key={f.path} depth={d} kind={kindOf(f.name)} label={f.name} sub={formatSize(f.size)} onClick={() => onOpenFile('scenarios', f.path)} active={activeKey === `scenarios:${f.path}`} />
              ),
            ),
            false,
          )}
        {results > 0 &&
          section(
            o,
            'results',
            'Results',
            results,
            depth,
            <>
              {o.outputs.map((out) => (
                <Leaf
                  key={out.template}
                  depth={d}
                  kind={kindOf(out.path ?? out.template)}
                  label={(out.path ?? out.template).split('/').pop() ?? out.template}
                  sub={out.note ?? (!out.exists ? 'not created yet' : out.rows !== undefined ? `${out.rows} rows · ${formatSize(out.size)}` : formatSize(out.size))}
                  onClick={out.root && out.rel && out.exists ? () => onOpenFile(out.root!, out.rel!) : undefined}
                  active={!!out.root && activeKey === `${out.root}:${out.rel}`}
                  title={out.path ?? out.template}
                />
              ))}
              {o.runs.map((r) => (
                <Dir
                  key={r.id}
                  root="out"
                  entry={{ name: r.id, path: r.id, dir: true, size: 0, modified: null }}
                  label={`${r.state === 'running' ? '…' : r.summary?.failed ? '✗' : '✓'} ${when(r.startedAt)}`}
                  sub={r.summary ? `${r.summary.ok}/${r.summary.jobs} ok${r.schedule ? ` · ${r.schedule}` : ''}` : r.state}
                  depth={d}
                  open={open}
                  flip={flip}
                  onOpenFile={onOpenFile}
                  activeKey={activeKey}
                  skipSingleJob
                />
              ))}
            </>,
          )}
        {o.schedules.length > 0 &&
          section(
            o,
            'schedules',
            'Schedules',
            o.schedules.length,
            depth,
            o.schedules.map((sc) => <Leaf key={sc.name} depth={d} kind="time" label={sc.name} sub={`${sc.when}${sc.enabled ? '' : ' · off'}`} onClick={onOpenSchedules} />),
          )}
      </>
    );
  };

  // Folder groups, as on disk; top-level scenarios first.
  const groups = new Map<string, ScenarioSummary[]>();
  for (const s of scenarios) {
    const cut = s.name.lastIndexOf('/');
    const folder = cut < 0 ? '' : s.name.slice(0, cut);
    groups.set(folder, [...(groups.get(folder) ?? []), s]);
  }
  const sorted = [...groups.entries()].sort(([a], [b]) => (a === '' ? -1 : b === '' ? 1 : a.localeCompare(b)));

  return (
    <div className="tree scenario-tree">
      {sorted.map(([folder, items]) =>
        folder === '' ? (
          items.map((s) => scenarioNode(s, 0))
        ) : (
          <div key={folder}>
            <button className="tree-row tree-dir" onClick={() => flipFolder(folder)} title={folder}>
              <span className="caret">{closedFolders.has(folder) ? '▸' : '▾'}</span>
              <span className="tree-name">{folder}</span>
            </button>
            {!closedFolders.has(folder) && items.map((s) => scenarioNode(s, 1))}
          </div>
        ),
      )}
      {scenarios.length === 0 && <p className="muted small tree-empty">No scenarios yet.</p>}
    </div>
  );
}

function Leaf({ depth, kind, label, sub, onClick, active, bad, link, muted, title }: {
  depth: number;
  kind?: string;
  label: string;
  sub?: string;
  onClick?: () => void;
  active?: boolean;
  bad?: boolean;
  link?: boolean;
  muted?: boolean;
  title?: string;
}) {
  return (
    <button
      className={`tree-row tree-file ${active ? 'on' : ''} ${bad ? 'bad' : ''} ${muted ? 'muted' : ''} ${onClick ? '' : 'static'}`}
      style={{ paddingLeft: 8 + depth * 12 }}
      onClick={onClick}
      title={title ?? label}
    >
      {kind && <span className={`kind kind-${kind}`}>{kind}</span>}
      <span className="tree-name">
        <span>
          {label}
          {link && <span className="link-mark"> ↗</span>}
        </span>
        {sub && <small>{sub}</small>}
      </span>
    </button>
  );
}

/** A folder that lists its files when opened (run output, sub-folders). */
function Dir({ root, entry, depth, open, flip, onOpenFile, activeKey, label, sub, skipSingleJob }: {
  root: FileRoot;
  entry: FileEntry;
  depth: number;
  open: Set<string>;
  flip: (key: string) => void;
  onOpenFile: (root: FileRoot, path: string) => void;
  activeKey: string | null;
  label?: string;
  sub?: string;
  skipSingleJob?: boolean;
}) {
  const key = `dir#${root}:${entry.path}`;
  const isOpen = open.has(key);
  const [items, setItems] = useState<FileEntry[] | null>(null);
  useEffect(() => {
    if (!isOpen) return;
    (async () => {
      let list = await api.listFiles(root, entry.path).catch(() => [] as FileEntry[]);
      // A run with one job: show the job's files directly.
      const jobs = list.filter((f) => f.dir && f.name.startsWith('job-'));
      if (skipSingleJob && jobs.length === 1) list = [...list.filter((f) => !f.dir && f.name !== 'run.json'), ...(await api.listFiles(root, jobs[0].path).catch(() => []))];
      setItems(list.filter((f) => f.name !== 'run.json'));
    })();
  }, [isOpen]); // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <div>
      <button className="tree-row tree-dir" style={{ paddingLeft: 8 + depth * 12 }} onClick={() => flip(key)} title={entry.path}>
        <span className="caret">{isOpen ? '▾' : '▸'}</span>
        <span className="tree-name">
          {label ?? entry.name}
          {sub && <small>{sub}</small>}
        </span>
      </button>
      {isOpen &&
        (items === null ? (
          <Leaf depth={depth + 1} muted label="Loading…" />
        ) : items.length === 0 ? (
          <Leaf depth={depth + 1} muted label="Empty" />
        ) : (
          items.map((f) =>
            f.dir ? (
              <Dir key={f.path} root={root} entry={f} depth={depth + 1} open={open} flip={flip} onOpenFile={onOpenFile} activeKey={activeKey} />
            ) : (
              <Leaf key={f.path} depth={depth + 1} kind={kindOf(f.name)} label={f.name} sub={formatSize(f.size)} onClick={() => onOpenFile(root, f.path)} active={activeKey === `${root}:${f.path}`} />
            ),
          )
        ))}
    </div>
  );
}

export function kindOf(name: string) {
  const ext = name.split('.').pop()?.toLowerCase() ?? '';
  if (/\.scenario\.json$/i.test(name)) return 'flow';
  if (['js', 'mjs', 'cjs', 'ts'].includes(ext)) return 'js';
  if (['csv', 'tsv'].includes(ext)) return 'csv';
  if (['png', 'jpg', 'jpeg', 'gif', 'webp'].includes(ext)) return 'img';
  if (['html', 'htm'].includes(ext)) return 'html';
  return ext.slice(0, 4) || 'file';
}

function short(v: Json): string {
  const t = typeof v === 'string' ? v : JSON.stringify(v);
  return t.length > 40 ? `${t.slice(0, 39)}…` : t;
}

function when(secs: number) {
  const d = new Date(secs * 1000);
  const today = new Date();
  const time = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  return d.toDateString() === today.toDateString() ? `today ${time}` : `${d.toLocaleDateString([], { day: 'numeric', month: 'short' })} ${time}`;
}
