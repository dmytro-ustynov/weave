import { useCallback, useEffect, useState, type ReactNode } from 'react';
import { api } from './api';
import type { FileEntry, FileRoot, ScenarioSummary } from './types';

const SCENARIO = /\.scenario\.json$/i;

/** Icon-ish label for a file kind. */
function kindOf(name: string) {
  const ext = name.split('.').pop()?.toLowerCase() ?? '';
  if (SCENARIO.test(name)) return 'flow';
  if (['js', 'mjs', 'cjs', 'ts'].includes(ext)) return 'js';
  if (['csv', 'tsv'].includes(ext)) return 'csv';
  if (['png', 'jpg', 'jpeg', 'gif', 'webp'].includes(ext)) return 'img';
  if (['html', 'htm'].includes(ext)) return 'html';
  return ext.slice(0, 4) || 'file';
}

/**
 * A folder tree for one of the browsable roots. Folders load when opened;
 * open folders are remembered. In the scenarios root, scenario files show
 * their title and open on the graph board.
 */
export function FileTree({ root, label, actions, scenarios, refreshKey, defaultOpen, newestFirst, activeKey, onOpenFile, onOpenScenario }: {
  root: FileRoot;
  label: string;
  actions?: ReactNode;
  scenarios?: ScenarioSummary[];
  refreshKey: number;
  defaultOpen: boolean;
  newestFirst?: boolean;
  /** `root:path` of the open tab, to highlight it. */
  activeKey: string | null;
  onOpenFile: (root: FileRoot, path: string) => void;
  onOpenScenario?: (name: string) => void;
}) {
  const storeKey = `weave-tree-${root}`;
  const [collapsed, setCollapsed] = useState(() => localStorage.getItem(`${storeKey}-closed`) === '1');
  const [toggled, setToggled] = useState<Set<string>>(() => new Set(JSON.parse(localStorage.getItem(storeKey) ?? '[]')));
  const [children, setChildren] = useState<Map<string, FileEntry[]>>(new Map());
  const [error, setError] = useState('');

  const isOpen = (dir: string) => defaultOpen !== toggled.has(dir);

  const load = useCallback(
    async (dir: string) => {
      try {
        let list = await api.listFiles(root, dir);
        if (newestFirst && dir === '') list = [...list].sort((a, b) => (b.modified ?? 0) - (a.modified ?? 0));
        setChildren((m) => new Map(m).set(dir, list));
        setError('');
      } catch (e) {
        setError((e as Error).message);
      }
    },
    [root, newestFirst],
  );

  // Load the top level and every open folder; reload them all on refresh.
  useEffect(() => {
    if (collapsed) return;
    void load('');
    for (const dir of children.keys()) if (dir !== '') void load(dir);
  }, [refreshKey, collapsed, load]); // eslint-disable-line react-hooks/exhaustive-deps

  // Open folders inside freshly loaded ones load too.
  useEffect(() => {
    for (const list of children.values())
      for (const e of list) if (e.dir && isOpen(e.path) && !children.has(e.path)) void load(e.path);
  }, [children]); // eslint-disable-line react-hooks/exhaustive-deps

  const toggle = (dir: string) => {
    const next = new Set(toggled);
    if (next.has(dir)) next.delete(dir);
    else next.add(dir);
    localStorage.setItem(storeKey, JSON.stringify([...next]));
    setToggled(next);
    if (!children.has(dir)) void load(dir);
  };

  const byName = new Map((scenarios ?? []).map((s) => [s.name, s]));

  const render = (dir: string, depth: number): ReactNode => {
    const list = children.get(dir);
    if (!list) return null;
    if (dir === '' && list.length === 0) return <p className="muted small tree-empty">Empty</p>;
    return list.map((e) => {
      const pad = { paddingLeft: 8 + depth * 12 };
      if (e.dir) {
        const open = isOpen(e.path);
        return (
          <div key={e.path}>
            <button className="tree-row tree-dir" style={pad} onClick={() => toggle(e.path)} title={e.path}>
              <span className="caret">{open ? '▾' : '▸'}</span>
              <span className="tree-name">{e.name}</span>
            </button>
            {open && render(e.path, depth + 1)}
          </div>
        );
      }
      const scenarioName = root === 'scenarios' && SCENARIO.test(e.name) ? e.path.replace(SCENARIO, '') : null;
      const s = scenarioName ? byName.get(scenarioName) : undefined;
      const key = scenarioName ? `scenario:${scenarioName}` : `${root}:${e.path}`;
      return (
        <button
          key={e.path}
          className={`tree-row tree-file ${activeKey === key ? 'on' : ''} ${scenarioName ? 'is-scenario' : ''}`}
          style={pad}
          onClick={() => (scenarioName && onOpenScenario ? onOpenScenario(scenarioName) : onOpenFile(root, e.path))}
          title={s?.description ?? s?.error ?? e.path}
        >
          <span className={`kind kind-${kindOf(e.name)}`}>{kindOf(e.name)}</span>
          <span className="tree-name">
            {s?.title ?? e.name}
            {scenarioName && <small>{s?.error ? 'unreadable' : `${e.name.replace(SCENARIO, '')} · ${s?.steps ?? '?'} steps`}</small>}
          </span>
        </button>
      );
    });
  };

  return (
    <div className="tree">
      <div className="section">
        <button
          className="section-toggle"
          onClick={() => {
            localStorage.setItem(`${storeKey}-closed`, collapsed ? '0' : '1');
            setCollapsed(!collapsed);
          }}
        >
          <span className="caret">{collapsed ? '▸' : '▾'}</span> {label}
        </button>
        <span className="section-actions">{actions}</span>
      </div>
      {!collapsed && render('', 0)}
      {error && <div className="error small">{error}</div>}
    </div>
  );
}
