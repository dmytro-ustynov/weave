import { useEffect, useMemo, useRef, useState } from 'react';
import { api, fileUrl } from './api';
import { CodeEditor } from './CodeEditor';
import { parseCsv } from './csv';
import type { FileRoot } from './types';

export interface FileReport {
  dirty: boolean;
  text: string | null;
}

export const ROOT_LABEL: Record<FileRoot, string> = { scenarios: 'Scenarios', data: 'Data', out: 'Run output' };

const IMAGE = /\.(png|jpe?g|gif|webp)$/i;
const TEXT = /\.(js|mjs|cjs|ts|json|csv|tsv|txt|md|log|html?|xml|ya?ml|ini|env)$/i;
/** Rows drawn at once in the table; the filter narrows the rest. */
const ROW_LIMIT = 2000;

/** Extra controls when the file is shown in the side panel next to a graph. */
export interface PanelControls {
  onClose: () => void;
  onOpenAsTab: () => void;
  onShowInGraph?: () => void;
  usedBy?: string[];
}

export function FileView({ tabKey, root, path, initialText, active, desktop, onReport, registerSave, onSaved, panel }: {
  tabKey: string;
  root: FileRoot;
  path: string;
  /** Unsaved text restored from the last session. */
  initialText?: string;
  active: boolean;
  desktop: boolean;
  onReport: (key: string, r: FileReport) => void;
  registerSave: (key: string, save: (() => Promise<boolean>) | null) => void;
  onSaved: () => void;
  panel?: PanelControls;
}) {
  const name = path.split('/').pop() ?? path;
  const isCsv = /\.(csv|tsv)$/i.test(name);
  const isImage = IMAGE.test(name);
  const readOnly = root === 'out';
  const [saved, setSaved] = useState<string | null>(null);
  const [draft, setDraft] = useState<string | null>(initialText ?? null);
  const [resetKey, setResetKey] = useState(0);
  const [error, setError] = useState('');
  const [status, setStatus] = useState('');
  const [mode, setMode] = useState<'table' | 'text'>(isCsv ? 'table' : 'text');
  const [filter, setFilter] = useState('');
  const [picked, setPicked] = useState<number | null>(null);
  const dirty = draft !== null && saved !== null && draft !== saved;

  const load = async (keepDraft: boolean) => {
    if (isImage) return setSaved('');
    if (!TEXT.test(name)) {
      setError("This kind of file can't be shown here.");
      return;
    }
    try {
      const text = await api.readFile(root, path);
      setSaved(text);
      setError('');
      if (!keepDraft) {
        setDraft(text);
        setResetKey((k) => k + 1);
      }
    } catch (e) {
      setError((e as Error).message);
    }
  };

  useEffect(() => {
    void load(initialText !== undefined);
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    onReport(tabKey, { dirty, text: dirty ? draft : null });
  }, [dirty, draft]); // eslint-disable-line react-hooks/exhaustive-deps

  // Results grow while a scenario runs: refresh a clean table every few seconds.
  useEffect(() => {
    if (!active || dirty || root === 'scenarios' || mode !== 'table' || !isCsv) return;
    const t = window.setInterval(() => void load(false), 3000);
    return () => window.clearInterval(t);
  }, [active, dirty, mode]); // eslint-disable-line react-hooks/exhaustive-deps

  const save = async (): Promise<boolean> => {
    if (readOnly || draft === null) return false;
    try {
      await api.putFile(path, draft, true, root);
      setSaved(draft);
      setStatus(`Saved ${name}`);
      onSaved();
      return true;
    } catch (e) {
      setStatus(`Not saved: ${(e as Error).message}`);
      return false;
    }
  };
  const saveRef = useRef(save);
  saveRef.current = save;
  useEffect(() => {
    registerSave(tabKey, () => saveRef.current());
    return () => registerSave(tabKey, null);
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (!active) return;
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') {
        e.preventDefault();
        void saveRef.current();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [active]);

  const table = useMemo(() => (isCsv && mode === 'table' && draft !== null ? parseCsv(draft) : null), [isCsv, mode, draft]);
  const shown = useMemo(() => {
    if (!table) return [];
    const q = filter.trim().toLowerCase();
    const all = table.rows.map((r, i) => [i, r] as const);
    return (q ? all.filter(([, r]) => r.some((c) => c.toLowerCase().includes(q))) : all).slice(0, ROW_LIMIT);
  }, [table, filter]);

  const size = saved !== null ? new Blob([saved]).size : 0;

  return (
    <div className={`file-view ${panel ? 'in-panel' : ''}`}>
      {panel && (
        <div className="panel-head">
          <b title={path}>{name}</b>
          {panel.usedBy && panel.usedBy.length > 0 && <span className="muted small">used by {panel.usedBy.join(', ')}</span>}
          <span className="grow" />
          {panel.onShowInGraph && (
            <button onClick={panel.onShowInGraph} title="Select the steps that use this file">
              Show in graph
            </button>
          )}
          <button onClick={panel.onOpenAsTab} title="Open in its own full-size tab">
            Open as tab
          </button>
          <button className="link close-x" onClick={panel.onClose} aria-label="Close panel">
            ×
          </button>
        </div>
      )}
      <div className="toolbar">
        {!panel && (
          <span className="crumbs" title={path}>
            <span className="muted">{ROOT_LABEL[root]} /</span> {path}
          </span>
        )}
        {!isImage && saved !== null && <span className="muted small">{formatSize(size)}</span>}
        {isCsv && (
          <div className="seg">
            <button className={mode === 'table' ? 'on' : ''} onClick={() => setMode('table')}>
              Table
            </button>
            <button className={mode === 'text' ? 'on' : ''} onClick={() => setMode('text')}>
              Text
            </button>
          </div>
        )}
        {!readOnly && !isImage && (
          <button className="primary" onClick={() => void save()} disabled={!dirty}>
            {dirty ? 'Save' : 'Saved'}
          </button>
        )}
        {readOnly && <span className="pill">read-only</span>}
        <button onClick={() => void load(false)} disabled={dirty} title={dirty ? 'Save or undo your changes first' : 'Read the file again from disk'}>
          Reload
        </button>
        {desktop && !panel && (
          <button onClick={() => api.reveal(root, path).catch((e) => setStatus(e.message))} title="Show in Finder">
            Show in folder
          </button>
        )}
        <span className="status">{status}</span>
      </div>
      <div className="file-body">
        {error ? (
          <div className="empty">{error}</div>
        ) : isImage ? (
          <div className="image-view">
            <img src={`${fileUrl(root, path)}&v=${resetKey}`} alt={name} />
          </div>
        ) : draft === null ? (
          <div className="empty">Loading…</div>
        ) : table ? (
          <div className="csv-view">
            <div className="csv-bar">
              <input placeholder="Filter rows…" value={filter} onChange={(e) => setFilter(e.target.value)} />
              <span className="muted small">
                {filter ? `${shown.length} of ` : ''}
                {table.rows.length} rows · {table.header.length} columns
                {shown.length >= ROW_LIMIT ? ` · showing the first ${ROW_LIMIT}` : ''}
              </span>
            </div>
            <div className="csv-scroll">
              <table className="csv">
                <thead>
                  <tr>
                    <th className="n">#</th>
                    {table.header.map((h, i) => (
                      <th key={i}>{h}</th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {shown.map(([i, r]) => (
                    <tr key={i} className={picked === i ? 'on' : ''} onClick={() => setPicked(picked === i ? null : i)}>
                      <td className="n">{i + 1}</td>
                      {table.header.map((_, c) => (
                        <td key={c} title={r[c] ?? ''}>
                          {r[c] ?? ''}
                        </td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
              {table.rows.length === 0 && <div className="empty">No rows yet.</div>}
            </div>
            {picked !== null && table.rows[picked] && (
              <div className="csv-detail">
                <div className="row">
                  <b>Row {picked + 1}</b>
                  <span className="grow" />
                  <button className="link" onClick={() => setPicked(null)}>
                    close
                  </button>
                </div>
                <dl>
                  {table.header.map((h, c) => (
                    <div key={c}>
                      <dt>{h}</dt>
                      <dd>{table.rows[picked][c] ?? ''}</dd>
                    </div>
                  ))}
                </dl>
              </div>
            )}
          </div>
        ) : (
          <CodeEditor value={draft} resetKey={resetKey} file={name} readOnly={readOnly} onChange={setDraft} />
        )}
      </div>
    </div>
  );
}

export function formatSize(n: number) {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}
