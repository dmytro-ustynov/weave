import { useCallback, useEffect, useRef, useState } from 'react';
import { SettingsDialog } from './SettingsDialog';
import { api } from './api';
import { EMPTY_SCENARIO, Editor, type EditorReport, type PanelRequest } from './editor/Editor';
import { ScenarioTree } from './ScenarioTree';
import { FileTree } from './FileTree';
import { FileView, ROOT_LABEL, type FileReport } from './FileView';
import { Modal, type ModalButton } from './Modal';
import { OpenFileContext } from './openFile';
import { ProfilesPage } from './pages/ProfilesPage';
import { RunsPage } from './pages/RunsPage';
import { SecretsPage } from './pages/SecretsPage';
import { KeysPage } from './pages/KeysPage';
import { SchedulesPage } from './pages/SchedulesPage';
import { HelpPage, type HelpTarget } from './pages/HelpPage';
import type { AppInfo, FileRoot, Scenario, ScenarioSummary, StepType, TabState, UiState } from './types';
import { Resizer } from './Resizer';
import { Brand } from './Logo';

type Page = 'scenario' | 'runs' | 'profiles' | 'secrets' | 'schedules' | 'keys' | 'help';

const PAGE_LABEL: Record<string, string> = { keys: 'API keys' };

/** An open editor tab. `initial` is only read when the editor mounts. */
interface Tab extends TabState {
  initial?: { scenario: Scenario; fileName: string; dirty: boolean };
  initialText?: string;
  panelRequest?: PanelRequest;
  title: string;
}

type Report = EditorReport | FileReport;
const scenarioReport = (r: Report | undefined) => (r && 'scenario' in r ? r : undefined);

interface Dialog {
  title: string;
  body: React.ReactNode;
  buttons: ModalButton[];
}

const LOCAL_KEY = 'weave-ui-state';
let tabSeq = 0;
const newKey = () => `t${Date.now().toString(36)}${(tabSeq++).toString(36)}`;

export function App() {
  const [scenarios, setScenarios] = useState<ScenarioSummary[]>([]);
  const [catalogue, setCatalogue] = useState<StepType[]>([]);
  const [page, setPage] = useState<Page>('scenario');
  const [tabs, setTabs] = useState<Tab[]>([]);
  const [active, setActive] = useState<string | null>(null);
  const [restored, setRestored] = useState(false);
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [showSettings, setShowSettings] = useState(false);
  const [dialog, setDialog] = useState<Dialog | null>(null);
  const [dropping, setDropping] = useState(false);
  const [treeMode, setTreeMode] = useState<'scenarios' | 'files'>(() => (localStorage.getItem('weave-tree-mode') === 'files' ? 'files' : 'scenarios'));
  const switchTree = (m: 'scenarios' | 'files') => {
    localStorage.setItem('weave-tree-mode', m);
    setTreeMode(m);
  };
  const [notice, setNotice] = useState('');
  const [helpTarget, setHelpTarget] = useState<HelpTarget | null>(null);
  const [offline, setOffline] = useState('');

  // Latest editor state per tab, kept out of React state so typing does not re-render the app.
  const reports = useRef(new Map<string, Report>());
  const [treeKey, setTreeKey] = useState(0);
  const saves = useRef(new Map<string, () => Promise<boolean>>());
  const lastScenario = useRef<string | null>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const folderInput = useRef<HTMLInputElement>(null);
  const tabsRef = useRef(tabs);
  tabsRef.current = tabs;


  const refresh = useCallback(
    () =>
      api.listScenarios().then(
        (s) => {
          setScenarios(s);
          setOffline('');
          setTreeKey((k) => k + 1);
          return s;
        },
        (e) => {
          setOffline(e.message);
          return [] as ScenarioSummary[];
        },
      ),
    [],
  );

  // ---- Persisting open tabs and unsaved drafts -------------------------------------------

  const snapshot = useCallback((): UiState => {
    const ts = tabsRef.current.map((t): TabState => {
      const raw = reports.current.get(t.key);
      const dirty = raw?.dirty ?? t.dirty;
      if (t.kind === 'file') {
        const text = raw && 'text' in raw ? raw.text : t.initialText;
        return { key: t.key, kind: 'file', root: t.root, path: t.path, name: null, fileName: t.path ?? '', dirty, draftText: dirty ? (text ?? undefined) : undefined };
      }
      const r = scenarioReport(raw);
      const draft = dirty ? (r?.scenario ?? t.initial?.scenario) : undefined;
      const panel = r ? r.panel : t.panelRequest && { root: t.panelRequest.root, path: t.panelRequest.path, text: t.panelRequest.text };
      return { key: t.key, name: r?.name ?? t.name, fileName: r?.fileName ?? t.fileName, dirty, draft: draft ?? undefined, panel };
    });
    return { tabs: ts, active: activeRef.current, page: pageRef.current, lastScenario: lastScenario.current };
  }, []);
  const activeRef = useRef(active);
  activeRef.current = active;
  const pageRef = useRef(page);
  pageRef.current = page;

  const persistTimer = useRef<number | undefined>(undefined);
  const persistNow = useCallback(async (state?: UiState) => {
    window.clearTimeout(persistTimer.current);
    const s = state ?? snapshot();
    localStorage.setItem(LOCAL_KEY, JSON.stringify(s));
    await api.saveUiState(s).catch(() => undefined);
  }, [snapshot]);
  const persist = useCallback(() => {
    if (!restored || quitting.current) return;
    window.clearTimeout(persistTimer.current);
    persistTimer.current = window.setTimeout(() => void persistNow(), 600);
  }, [restored, persistNow]);

  useEffect(persist, [tabs, active, page, persist]);

  // ---- Tabs ------------------------------------------------------------------------------

  const titleOf = (name: string | null, fileName: string, scenario?: Scenario | null, path?: string) =>
    path ? (path.split('/').pop() ?? path) :
    (name ?? fileName).split('/').pop() || scenario?.name || 'Untitled';

  const openTab = useCallback((tab: Omit<Tab, 'key' | 'title'> & { key?: string }) => {
    const key = tab.key ?? newKey();
    setTabs((ts) => [...ts, { ...tab, key, title: titleOf(tab.name, tab.fileName, tab.initial?.scenario, tab.path) }]);
    setActive(key);
    setPage('scenario');
    return key;
  }, []);

  /** Opens (or shows) a scenario's tab, optionally with a script in its side panel. */
  const openScenario = (name: string, script?: string) => {
    const panelRequest: PanelRequest | undefined = script ? { root: 'scenarios', path: script, seq: Date.now() } : undefined;
    const existing = tabsRef.current.find((t) => t.kind !== 'file' && (scenarioReport(reports.current.get(t.key))?.name ?? t.name) === name);
    if (existing) {
      setActive(existing.key);
      if (panelRequest) setTabs((ts) => ts.map((t) => (t.key === existing.key ? { ...t, panelRequest } : t)));
    } else openTab({ name, fileName: name, dirty: false, panelRequest });
    setPage('scenario');
  };

  const openFile = useCallback(
    (root: FileRoot, path: string, text?: string) => {
      const existing = tabsRef.current.find((t) => t.kind === 'file' && t.root === root && t.path === path);
      if (existing) setActive(existing.key);
      else openTab({ kind: 'file', root, path, name: null, fileName: path, dirty: text !== undefined, initialText: text });
      setPage('scenario');
    },
    [openTab],
  );

  const onFileReport = useCallback((key: string, r: FileReport) => {
    const before = reports.current.get(key);
    reports.current.set(key, r);
    if (before?.dirty !== r.dirty) setTabs((ts) => ts.map((x) => (x.key === key ? { ...x, dirty: r.dirty } : x)));
    else persistLater.current();
  }, []);

  const newScenario = () => openTab({ name: null, fileName: '', dirty: true, initial: { scenario: EMPTY_SCENARIO, fileName: '', dirty: true } });

  const onReport = useCallback((key: string, r: EditorReport) => {
    reports.current.set(key, r);
    if (r.name) lastScenario.current = r.name;
    setTabs((ts) => {
      const t = ts.find((x) => x.key === key);
      const title = titleOf(r.name, r.fileName, r.scenario);
      if (!t || (t.dirty === r.dirty && t.title === title && t.name === r.name)) {
        // Content changed but nothing on the tab bar did: just save the draft later.
        persistLater.current();
        return ts;
      }
      return ts.map((x) => (x.key === key ? { ...x, dirty: r.dirty, title, name: r.name, fileName: r.fileName } : x));
    });
  }, []);
  const persistLater = useRef(persist);
  persistLater.current = persist;

  const registerSave = useCallback((key: string, fn: (() => Promise<boolean>) | null) => {
    if (fn) saves.current.set(key, fn);
    else saves.current.delete(key);
  }, []);

  const dropTab = (key: string) => {
    reports.current.delete(key);
    setTabs((ts) => {
      const i = ts.findIndex((t) => t.key === key);
      const next = ts.filter((t) => t.key !== key);
      if (activeRef.current === key) setActive(next[Math.min(i, next.length - 1)]?.key ?? null);
      return next;
    });
  };

  const isDirty = (t: Tab) => reports.current.get(t.key)?.dirty ?? t.dirty;

  const closeTab = (key: string) => {
    const t = tabsRef.current.find((x) => x.key === key);
    if (!t) return;
    if (!isDirty(t)) return dropTab(key);
    setActive(key);
    setPage('scenario');
    setDialog({
      title: 'Unsaved changes',
      body: (
        <>
          You have unsaved changes in <b>{t.title}</b>. Save them before closing the tab?
        </>
      ),
      buttons: [
        {
          label: 'Save',
          kind: 'primary',
          onClick: async () => {
            setDialog(null);
            if (await saves.current.get(key)?.()) dropTab(key);
          },
        },
        { label: "Don't save", kind: 'danger', onClick: () => (setDialog(null), dropTab(key)) },
        { label: 'Cancel', onClick: () => setDialog(null) },
      ],
    });
  };

  // ---- Quitting --------------------------------------------------------------------------

  const quitting = useRef(false);
  const quit = useCallback(
    async (discard: boolean) => {
      quitting.current = true;
      const s = snapshot();
      if (discard) {
        // Forget the unsaved edits: keep saved scenarios open, drop never-saved ones.
        s.tabs = s.tabs
          .filter((t) => t.name || t.kind === 'file')
          .map((t) => ({ ...t, dirty: false, draft: undefined, draftText: undefined, fileName: t.name ?? t.fileName, panel: t.panel && { root: t.panel.root, path: t.panel.path } }));
        if (!s.tabs.some((t) => t.key === s.active)) s.active = s.tabs[0]?.key ?? null;
      }
      await persistNow(s);
      await api.quit().catch(() => (quitting.current = false));
    },
    [snapshot, persistNow],
  );

  const requestClose = useCallback(() => {
    const dirty = tabsRef.current.filter(isDirty);
    if (!dirty.length) return void quit(false);
    setPage('scenario');
    setActive(dirty[0].key);
    setDialog({
      title: 'Unsaved changes',
      body: (
        <>
          You have unsaved changes in {dirty.length === 1 ? 'scenario' : `${dirty.length} scenarios`}:{' '}
          <b>{dirty.map((t) => t.title).join(', ')}</b>. Save before quitting?
        </>
      ),
      buttons: [
        {
          label: dirty.length === 1 ? 'Save' : 'Save all',
          kind: 'primary',
          onClick: async () => {
            setDialog(null);
            for (const t of dirty) {
              setActive(t.key);
              if (!(await saves.current.get(t.key)?.())) return; // the tab shows why it did not save
            }
            await quit(false);
          },
        },
        { label: "Don't save", kind: 'danger', onClick: () => (setDialog(null), void quit(true)) },
        { label: 'Cancel', onClick: () => setDialog(null) },
      ],
    });
  }, [quit]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    (window as unknown as { __weaveRequestClose?: () => void }).__weaveRequestClose = requestClose;
  }, [requestClose]);

  // Help: the sidebar button, F1, and the desktop app's Help menu.
  useEffect(() => {
    const openHelp = (file?: string, anchor?: string) => {
      if (file) setHelpTarget({ file, anchor });
      setPage('help');
    };
    (window as unknown as { __weaveOpenHelp?: typeof openHelp }).__weaveOpenHelp = openHelp;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'F1') {
        e.preventDefault();
        openHelp();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  // In a plain browser tab, fall back to the browser's own "leave page?" prompt.
  useEffect(() => {
    const onUnload = (e: BeforeUnloadEvent) => {
      if (quitting.current) return;
      void persistNow();
      if (!info?.desktop && tabsRef.current.some(isDirty)) {
        e.preventDefault();
        e.returnValue = '';
      }
    };
    window.addEventListener('beforeunload', onUnload);
    return () => window.removeEventListener('beforeunload', onUnload);
  }, [info, persistNow]); // eslint-disable-line react-hooks/exhaustive-deps

  // Files change outside the app (runs, editors, Finder): refresh the trees on return.
  useEffect(() => {
    const onFocus = () => void refresh();
    window.addEventListener('focus', onFocus);
    return () => window.removeEventListener('focus', onFocus);
  }, [refresh]);

  // ---- Startup: restore tabs, or open the last scenario, or an empty one --------------------

  useEffect(() => {
    (async () => {
      api.stepTypes().then(setCatalogue, (e) => setOffline(e.message));
      api.appInfo().then(setInfo, () => setInfo(null));
      const list = await refresh();
      let state: UiState | null = await api.uiState().catch(() => null);
      if (!state || !Array.isArray(state.tabs)) state = JSON.parse(localStorage.getItem(LOCAL_KEY) ?? 'null') as UiState | null;
      const known = new Set(list.map((s) => s.name));
      const restoredTabs: Tab[] = [];
      for (const t of state?.tabs ?? []) {
        if (t.kind === 'file' && t.root && t.path) {
          restoredTabs.push({ ...t, title: titleOf(null, t.path, null, t.path), initialText: t.dirty ? t.draftText : undefined, dirty: !!(t.dirty && t.draftText !== undefined) });
        } else {
          const panelRequest = t.panel && { ...t.panel, seq: Date.now() };
          if (t.dirty && t.draft) {
            restoredTabs.push({ ...t, title: titleOf(t.name, t.fileName, t.draft), initial: { scenario: t.draft, fileName: t.fileName, dirty: true }, panelRequest });
          } else if (t.name && known.has(t.name)) {
            restoredTabs.push({ key: t.key, name: t.name, fileName: t.name, dirty: !!t.panel?.text, title: titleOf(t.name, t.name), panelRequest });
          }
        }
      }
      lastScenario.current = state?.lastScenario ?? null;
      if (restoredTabs.length) {
        setTabs(restoredTabs);
        setActive(restoredTabs.some((t) => t.key === state?.active) ? state!.active : restoredTabs[0].key);
        setPage((state?.page as Page) ?? 'scenario');
      } else if (lastScenario.current && known.has(lastScenario.current)) {
        openTab({ name: lastScenario.current, fileName: lastScenario.current, dirty: false });
      } else {
        newScenario();
      }
      setRestored(true);
      api.uiReady().catch(() => undefined);
    })();
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  // ---- Opening files and folders ----------------------------------------------------------

  const scenarioNameFrom = (file: string) =>
    file
      .replace(/\.scenario\.json$|\.json$/i, '')
      .replace(/[^a-zA-Z0-9._/-]/g, '-')
      .replace(/^[-.]+/, '');

  /** Opens .json files as new unsaved tabs. */
  const openFiles = async (files: File[]) => {
    const bad: string[] = [];
    const notes: string[] = [];
    for (const f of files) {
      if (!/\.json$/i.test(f.name)) {
        bad.push(`${f.name} (not a .json file)`);
        continue;
      }
      try {
        const scenario = JSON.parse(await f.text()) as Scenario;
        if (!scenario || !Array.isArray(scenario.steps)) throw new Error('no "steps" list, so not a scenario');
        const fileName = scenarioNameFrom(f.name);
        openTab({ name: null, fileName, dirty: true, initial: { scenario, fileName, dirty: true } });
        const needs = [...new Set(scenario.steps.map((st) => st.params?.file).filter((x): x is string => typeof x === 'string' && !x.includes('{{')))];
        if (needs.length)
          notes.push(
            `${f.name} uses ${needs.join(', ')}, which only this file doesn't bring along. To get its scripts too, use Import folder… or drop the whole folder; or put them next to it after saving.`,
          );
      } catch (e) {
        bad.push(`${f.name}: ${(e as Error).message}`);
      }
    }
    setNotice([...(bad.length ? [`Could not open ${bad.join('; ')}`] : []), ...notes].join(' '));
  };

  /** Copies a whole folder (scenario plus its scripts and data) into the scenarios folder. */
  const importFolder = async (entries: { path: string; file: File }[]) => {
    const allowed = entries.filter((e) => /\.(json|js|csv|txt|md)$/i.test(e.path) && !e.path.split('/').some((p) => p.startsWith('.')));
    const clean = allowed.map((e) => ({ ...e, path: e.path.split('/').map((p) => p.replace(/[^a-zA-Z0-9._-]/g, '-')).join('/') }));
    const scenariosIn = clean.filter((e) => /\.scenario\.json$/i.test(e.path));
    if (!clean.length) return setNotice('That folder has no scenario files (.json, .js, .csv, .txt, .md).');
    const known = new Set(scenarios.map((s) => s.name));
    const clashes = scenariosIn.filter((e) => known.has(e.path.replace(/\.scenario\.json$/i, '')));
    const folder = clean[0].path.split('/')[0];
    const run = async (overwrite: boolean) => {
      setDialog(null);
      let done = 0;
      const failed: string[] = [];
      for (const e of clean) {
        try {
          await api.putFile(e.path, e.file, overwrite);
          done++;
        } catch (err) {
          failed.push(`${e.path}: ${(err as Error).message}`);
        }
      }
      await refresh();
      setNotice(`Imported ${done} file(s) into ${folder}/${failed.length ? `. Skipped ${failed.length}: ${failed.join('; ')}` : '.'}`);
      for (const s of scenariosIn.slice(0, 5)) openScenario(s.path.replace(/\.scenario\.json$/i, ''));
    };
    setDialog({
      title: `Import folder “${folder}”?`,
      body: (
        <>
          Copy {clean.length} file(s), {scenariosIn.length} of them scenario(s), into the scenarios folder as <b>{folder}/</b>.
          {clashes.length > 0 && (
            <>
              {' '}
              {clashes.length} scenario(s) already exist there: <b>{clashes.map((c) => c.path).join(', ')}</b>.
            </>
          )}
        </>
      ),
      buttons: [
        { label: clashes.length ? 'Import and replace' : 'Import', kind: clashes.length ? 'danger' : 'primary', onClick: () => void run(true) },
        ...(clashes.length ? [{ label: 'Import new files only', onClick: () => void run(false) }] : []),
        { label: 'Cancel', onClick: () => setDialog(null) },
      ],
    });
  };

  const onDrop = async (e: React.DragEvent) => {
    e.preventDefault();
    setDropping(false);
    const items = [...e.dataTransfer.items];
    const entries = items.map((i) => i.webkitGetAsEntry?.()).filter(Boolean) as FileSystemEntry[];
    const dir = entries.find((en) => en.isDirectory);
    if (dir) return importFolder(await walk(dir as FileSystemDirectoryEntry, dir.name));
    await openFiles([...e.dataTransfer.files]);
  };

  // ---- Render ----------------------------------------------------------------------------

  const activeTab = tabs.find((t) => t.key === active);
  const activeKey =
    page !== 'scenario' || !activeTab ? null : activeTab.kind === 'file' ? `${activeTab.root}:${activeTab.path}` : activeTab.name ? `scenario:${activeTab.name}` : null;
  /** In the Files view a script opens next to its scenario's graph when the folder has one. */
  const openFromFiles = (root: FileRoot, path: string) => {
    const dir = path.split('/').slice(0, -1).join('/');
    const owner = /\.(js|mjs|cjs)$/i.test(path) ? scenarios.find((s) => s.name.split('/').slice(0, -1).join('/') === dir) : undefined;
    if (owner) openScenario(owner.name, path);
    else openFile(root, path);
  };

  const reveal = (root: FileRoot) => api.reveal(root).catch((e) => setNotice(e.message));
  const treeActions = (root: FileRoot, dir: string | null | undefined) => (
    <>
      <button className="link" title="Refresh" onClick={() => setTreeKey((k) => k + 1)}>
        ↻
      </button>
      {info?.desktop && (
        <button className="link" onClick={() => reveal(root)} title={dir ?? ''}>
          Show
        </button>
      )}
    </>
  );

  const scenarioActions = (
    <>
      <span className="mini-seg" role="group" aria-label="Sidebar view">
        <button className={treeMode === 'scenarios' ? 'on' : ''} onClick={() => switchTree('scenarios')} title="Each scenario with its scripts, inputs, results and schedules">
          Scenarios
        </button>
        <button className={treeMode === 'files' ? 'on' : ''} onClick={() => switchTree('files')} title="The scenarios folder as it is on disk">
          Files
        </button>
      </span>
      {treeActions('scenarios', info?.scenariosDir)}
    </>
  );

  return (
    <OpenFileContext.Provider value={openFile}>
    <div
      className="app"
      onDragOver={(e) => {
        if (![...e.dataTransfer.types].includes('Files')) return;
        e.preventDefault();
        setDropping(true);
      }}
      onDragLeave={(e) => {
        if (e.relatedTarget === null) setDropping(false);
      }}
      onDrop={onDrop}
    >
      <Resizer side="left" />
      <nav className="sidebar">
        <Brand />
        <button className="new" onClick={newScenario}>
          + New scenario
        </button>
        <div className="open-row">
          <button onClick={() => fileInput.current?.click()} title="Open a .json scenario file in a new tab">
            Open file…
          </button>
          <button onClick={() => folderInput.current?.click()} title="Copy a scenario folder (with its scripts and data) into Weave">
            Import folder…
          </button>
        </div>
        <input
          ref={fileInput}
          type="file"
          accept=".json,application/json"
          multiple
          hidden
          onChange={(e) => {
            void openFiles([...(e.target.files ?? [])]);
            e.target.value = '';
          }}
        />
        <input
          ref={folderInput}
          type="file"
          hidden
          {...({ webkitdirectory: '' } as object)}
          onChange={(e) => {
            const files = [...(e.target.files ?? [])];
            e.target.value = '';
            void importFolder(files.map((file) => ({ path: file.webkitRelativePath || file.name, file })));
          }}
        />
        <div className="engine-nav">
          {(['runs', 'schedules', 'profiles', 'secrets', 'keys', 'help'] as Page[]).map((p) => (
            <button key={p} className={`nav-item ${page === p ? 'on' : ''}`} onClick={() => setPage(p)} title={p === 'help' ? 'The how-to guide, with search (F1)' : undefined}>
              {PAGE_LABEL[p] ?? p[0].toUpperCase() + p.slice(1)}
            </button>
          ))}
          <button className="nav-item" onClick={() => setShowSettings(true)}>Settings</button>
        </div>
        {treeMode === 'files' ? (
          <FileTree
            root="scenarios"
            label="Scenarios"
            scenarios={scenarios}
            refreshKey={treeKey}
            defaultOpen
            activeKey={activeKey}
            onOpenFile={openFromFiles}
            onOpenScenario={openScenario}
            actions={scenarioActions}
          />
        ) : (
          <div className="tree">
            <div className="section">
              <span className="section-title">Scenarios</span>
              <span className="section-actions">{scenarioActions}</span>
            </div>
            <ScenarioTree
              scenarios={scenarios}
              refreshKey={treeKey}
              activeKey={activeKey}
              onOpenScenario={openScenario}
              onOpenFile={openFile}
              onOpenSchedules={() => setPage('schedules')}
            />
          </div>
        )}
        {info?.dataDir && (
          <FileTree root="data" label="Data" refreshKey={treeKey} defaultOpen={false} activeKey={activeKey} onOpenFile={openFile} actions={treeActions('data', info.dataDir)} />
        )}
        <FileTree root="out" label="Run output" refreshKey={treeKey} defaultOpen={false} newestFirst activeKey={activeKey} onOpenFile={openFile} actions={treeActions('out', info?.outDir)} />
        {offline && <div className="error small">Engine unreachable: {offline}</div>}
      </nav>
      <div className="content">
        <div className="tab-area" style={{ display: page === 'scenario' ? 'flex' : 'none' }}>
          <div className="tabs" role="tablist">
            {tabs.map((t) => (
              <div
                key={t.key}
                role="tab"
                aria-selected={t.key === active}
                className={`tab ${t.key === active ? 'on' : ''} ${t.dirty ? 'dirty' : ''} ${t.kind === 'file' ? 'file' : ''}`}
                title={t.kind === 'file' ? `${ROOT_LABEL[t.root!]} / ${t.path}` : t.name ? `${t.name}.scenario.json` : 'Not saved yet'}
                onClick={() => setActive(t.key)}
                onAuxClick={(e) => e.button === 1 && closeTab(t.key)}
              >
                <span className="tab-title">{t.title}</span>
                <button
                  className="tab-close"
                  aria-label={`Close ${t.title}`}
                  onClick={(e) => {
                    e.stopPropagation();
                    closeTab(t.key);
                  }}
                >
                  <span className="dot">●</span>
                  <span className="x">×</span>
                </button>
              </div>
            ))}
            <button className="tab-new" onClick={newScenario} title="New scenario">
              +
            </button>
          </div>
          {notice && (
            <div className="notice">
              {notice} <button className="link" onClick={() => setNotice('')}>dismiss</button>
            </div>
          )}
          {catalogue.length > 0 &&
            tabs.map((t) => (
              <div key={t.key} className="tab-pane" style={{ display: t.key === active ? 'flex' : 'none' }}>
                {t.kind === 'file' ? (
                  <FileView
                    tabKey={t.key}
                    root={t.root!}
                    path={t.path!}
                    initialText={t.initialText}
                    active={page === 'scenario' && t.key === active}
                    desktop={!!info?.desktop}
                    onReport={onFileReport}
                    registerSave={registerSave}
                    onSaved={() => void refresh()}
                  />
                ) : (
                <Editor
                  tabKey={t.key}
                  name={t.name}
                  initial={t.initial}
                  active={page === 'scenario' && t.key === active}
                  catalogue={catalogue}
                  exists={(n) => scenarios.some((s) => s.name === n)}
                  onReport={onReport}
                  registerSave={registerSave}
                  onSaved={() => void refresh()}
                  panelRequest={t.panelRequest}
                  onOpenFile={openFile}
                  desktop={!!info?.desktop}
                  onDeleted={(key) => {
                    dropTab(key);
                    void refresh();
                  }}
                />
                )}
              </div>
            ))}
          {restored && tabs.length === 0 && (
            <div className="empty">
              <p>No scenario open.</p>
              <p>
                <button onClick={newScenario}>New scenario</button> <button onClick={() => fileInput.current?.click()}>Open file…</button>
              </p>
              <p className="muted small">You can also drop a .json scenario or a scenario folder here.</p>
            </div>
          )}
        </div>
        {page === 'runs' && <RunsPage />}
        {page === 'profiles' && <ProfilesPage />}
        {page === 'secrets' && <SecretsPage />}
        {page === 'keys' && <KeysPage />}
        {page === 'schedules' && <SchedulesPage scenarios={scenarios} />}
        {page === 'help' && <HelpPage target={helpTarget} />}
      </div>
      {dropping && (
        <div className="drop-overlay">
          <div>Drop a .json scenario to open it, or a folder to import it</div>
        </div>
      )}
      {showSettings && <SettingsDialog onClose={() => setShowSettings(false)} />}
      {dialog && (
        <Modal title={dialog.title} buttons={dialog.buttons}>
          {dialog.body}
        </Modal>
      )}
    </div>
    </OpenFileContext.Provider>
  );
}

/** Reads every file under a dropped folder, with paths starting at the folder's own name. */
async function walk(dir: FileSystemDirectoryEntry, prefix: string): Promise<{ path: string; file: File }[]> {
  const reader = dir.createReader();
  const all: FileSystemEntry[] = [];
  for (;;) {
    const batch = await new Promise<FileSystemEntry[]>((res, rej) => reader.readEntries(res, rej));
    if (!batch.length) break;
    all.push(...batch);
  }
  const out: { path: string; file: File }[] = [];
  for (const e of all) {
    const path = `${prefix}/${e.name}`;
    if (e.isDirectory) out.push(...(await walk(e as FileSystemDirectoryEntry, path)));
    else out.push({ path, file: await new Promise<File>((res, rej) => (e as FileSystemFileEntry).file(res, rej)) });
  }
  return out;
}
