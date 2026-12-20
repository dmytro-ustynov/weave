import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  Background,
  Controls,
  MiniMap,
  ReactFlow,
  type Connection,
  type ReactFlowInstance,
  type Edge,
  type OnEdgesChange,
  type OnNodesChange,
} from '@xyflow/react';
import { api, ApiError } from '../api';
import { EDGE_FIELDS, type DebugView, type EdgeField, type Issue, type Profile, type Recorded, type Scenario, type Step, type StepType } from '../types';
import { buildEdges, buildNodes, nodeLook, insertChain, newStepId, removeStep, renameStep, LINEAR_BREAKERS, STARTER_PARAMS, type DebugMarks, type StepNodeT } from './graph';
import { DebugPanel } from './DebugPanel';
import { RecordDialog, RecordingBar } from './Recorder';
import { PageDialog, TargetToolsContext, type TargetTools } from './TargetTools';
import { ScenarioInspector, StepInspector } from './Inspector';
import { StepNode } from './StepNode';
import { StepPalette, STEP_DRAG } from './StepPalette';
import { VariablesView } from './VariablesView';
import { NamesContext, scenarioNames } from './names';
import { RunDialog } from '../pages/RunDialog';
import { Modal, type ModalButton } from '../Modal';
import { CodeEditor } from '../CodeEditor';
import { FileView, type FileReport } from '../FileView';
import type { FileRoot } from '../types';
import { Resizer } from '../Resizer';

const nodeTypes = { step: StepNode };

export const EMPTY_SCENARIO: Scenario = {
  formatVersion: 1,
  name: 'New scenario',
  start: 'open',
  steps: [
    { id: 'open', type: 'browser.navigate', params: { url: 'https://example.com/' }, next: 'done' },
    { id: 'done', type: 'flow.end', params: { status: 'ok' } },
  ],
};

/** What a tab reports to the app whenever its state changes. */
export interface EditorReport {
  name: string | null;
  fileName: string;
  dirty: boolean;
  scenario: Scenario | null;
  /** The script in the side panel, with its text when unsaved. */
  panel?: { root: FileRoot; path: string; text?: string };
}

export interface PanelRequest {
  root: FileRoot;
  path: string;
  /** Changes on every request, so asking for the same file again reopens it. */
  seq: number;
  text?: string;
}

export function Editor({ tabKey, name: initialName, initial, active, catalogue, exists, onReport, registerSave, onSaved, onDeleted, panelRequest, onOpenFile, desktop }: {
  tabKey: string;
  /** Saved scenario to load; null for a new one. */
  name: string | null;
  /** Unsaved content to start from instead of loading `name` (restored drafts, opened files). */
  initial?: { scenario: Scenario; fileName: string; dirty: boolean };
  /** Only the visible tab draws its canvas and takes keyboard shortcuts. */
  active: boolean;
  catalogue: StepType[];
  exists: (name: string) => boolean;
  onReport: (key: string, r: EditorReport) => void;
  registerSave: (key: string, save: (() => Promise<boolean>) | null) => void;
  onSaved: (key: string, name: string) => void;
  onDeleted: (key: string) => void;
  /** A script to show in the side panel. */
  panelRequest?: PanelRequest;
  onOpenFile: (root: FileRoot, path: string, text?: string) => void;
  desktop: boolean;
}) {
  const [name, setName] = useState<string | null>(initialName);
  const [scenario, setScenario] = useState<Scenario | null>(initial?.scenario ?? (initialName ? null : EMPTY_SCENARIO));
  const [fileName, setFileName] = useState(initial?.fileName ?? initialName ?? '');
  const [dirty, setDirty] = useState(initial?.dirty ?? !initialName);
  const [modal, setModal] = useState<{ title: string; body: string; buttons: ModalButton[] } | null>(null);
  const [panel, setPanel] = useState<PanelRequest | null>(null);
  const [panelState, setPanelState] = useState<FileReport>({ dirty: false, text: null });
  const panelSave = useRef<(() => Promise<boolean>) | null>(null);
  const rf = useRef<ReactFlowInstance<StepNodeT, Edge> | null>(null);
  const panelDirty = !!panel && panelState.dirty;

  useEffect(() => {
    if (panelRequest) {
      setPanel(panelRequest);
      setPanelState({ dirty: false, text: null });
    }
  }, [panelRequest?.seq]); // eslint-disable-line react-hooks/exhaustive-deps
  const [nodes, setNodes] = useState<StepNodeT[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [selectedEdge, setSelectedEdge] = useState<string | null>(null);
  const [issues, setIssues] = useState<Issue[]>([]);
  const [view, setView] = useState<'graph' | 'vars' | 'json'>('graph');
  const [jsonText, setJsonText] = useState('');
  const [jsonErr, setJsonErr] = useState('');
  const [status, setStatus] = useState('');
  const [running, setRunning] = useState(false);
  const [profiles, setProfiles] = useState<Profile[]>([]);
  const [breakpoints, setBreakpoints] = useState<Set<string>>(new Set());
  const [debugOpen, setDebugOpen] = useState(false);
  const [debug, setDebug] = useState<DebugView | null>(null);
  const [recordAsk, setRecordAsk] = useState(false);
  const [recording, setRecording] = useState<string | null>(null);
  const validateTimer = useRef<number | undefined>(undefined);
  const fileInputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!initialName || initial) return;
    api.getScenario(initialName).then(setScenario, (e) => setStatus(String(e.message)));
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    onReport(tabKey, {
      name,
      fileName,
      dirty: dirty || panelDirty,
      scenario,
      panel: panel ? { root: panel.root, path: panel.path, text: panelDirty ? (panelState.text ?? undefined) : undefined } : undefined,
    });
  }, [name, fileName, dirty, scenario, panel, panelState]); // eslint-disable-line react-hooks/exhaustive-deps

  // The app calls the latest save() when closing a tab or quitting.
  const saveRef = useRef<() => Promise<boolean>>(async () => false);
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

  // Re-validate shortly after every change.
  useEffect(() => {
    if (!scenario) return;
    window.clearTimeout(validateTimer.current);
    validateTimer.current = window.setTimeout(() => {
      api.validate(scenario).then((r) => setIssues(r.issues), (e) => setIssues([{ severity: 'error', message: e.message }]));
    }, 300);
  }, [scenario]);

  useEffect(() => {
    api.listProfiles().then(setProfiles, () => setProfiles([]));
  }, []);

  // Close a debugger browser when leaving the editor.
  const debugRef = useRef<DebugView | null>(null);
  debugRef.current = debug;
  useEffect(() => () => void (debugRef.current && api.debugStop(debugRef.current.id).catch(() => undefined)), []);

  // ---- page browser for Pick / Test on target fields ----------------------
  const [pageSession, setPageSession] = useState<string | null>(null);
  const [pageAsk, setPageAsk] = useState(false);
  const pageWaiter = useRef<((id: string | null) => void) | null>(null);
  const pageRef = useRef<string | null>(null);
  pageRef.current = pageSession;
  useEffect(() => () => void (pageRef.current && api.closeSession(pageRef.current).catch(() => undefined)), []);

  const firstUrl = useMemo(() => {
    const nav = scenario?.steps.find((s) => s.type === 'browser.navigate');
    const url = nav?.params?.url;
    return typeof url === 'string' && !url.includes('{{') ? url : 'https://';
  }, [scenario]);

  const targetTools: TargetTools = useMemo(() => {
    // The debugger's browser when it is paused, else the page browser
    // (opened on first use).
    const session = async (): Promise<string> => {
      const d = debugRef.current;
      if (d && d.state === 'paused') return d.id;
      if (pageRef.current) return pageRef.current;
      const id = await new Promise<string | null>((resolve) => {
        pageWaiter.current = resolve;
        setPageAsk(true);
      });
      if (!id) throw new Error('No page open');
      return id;
    };
    // A closed window ends the session; forget it and ask again next time.
    const forgetOnMissing = (id: string, e: unknown) => {
      if ((e as { status?: number }).status === 404 && pageRef.current === id) setPageSession(null);
      throw e;
    };
    return {
      pick: async () => {
        const id = await session();
        try {
          await api.pickStart(id);
          for (let i = 0; i < 600; i++) {
            await new Promise((r) => setTimeout(r, 400));
            const r = await api.pickPoll(id);
            if (r.status === 'picked') return r.target ?? null;
            if (r.status === 'cancelled') return null;
          }
          await api.pickStop(id);
          return null;
        } catch (e) {
          return forgetOnMissing(id, e);
        }
      },
      test: async (target) => {
        const id = await session();
        return api.testTarget(id, target).catch((e) => forgetOnMissing(id, e));
      },
    };
  }, []);

  const closePage = () => {
    if (pageSession) api.closeSession(pageSession).catch(() => undefined);
    setPageSession(null);
  };

  const toggleBreakpoint = useCallback((id: string) => {
    setBreakpoints((b) => {
      const n = new Set(b);
      if (n.has(id)) n.delete(id);
      else n.add(id);
      return n;
    });
  }, []);

  const marks: DebugMarks = useMemo(() => {
    const results: Record<string, boolean> = {};
    for (const e of debug?.events ?? []) results[e.step] = e.ok;
    return { current: debug?.current, results, breakpoints, onToggleBreakpoint: toggleBreakpoint };
  }, [debug, breakpoints, toggleBreakpoint]);

  useEffect(() => {
    if (scenario) setNodes((prev) => buildNodes(scenario, catalogue, issues, prev, selected, marks));
  }, [scenario, catalogue, issues, selected, marks]);

  const [jsonKey, setJsonKey] = useState(0);
  useEffect(() => {
    if (scenario && view === 'json') {
      setJsonText(JSON.stringify(scenario, null, 2));
      setJsonKey((k) => k + 1);
    }
  }, [view]); // eslint-disable-line react-hooks/exhaustive-deps

  const names = useMemo(() => (scenario ? scenarioNames(scenario) : []), [scenario]);
  const edges = useMemo(() => (scenario ? buildEdges(scenario, selectedEdge) : []), [scenario, selectedEdge]);

  const update = useCallback((fn: (s: Scenario) => Scenario) => {
    setScenario((s) => (s ? fn(s) : s));
    setDirty(true);
  }, []);

  const onNodesChange: OnNodesChange<StepNodeT> = useCallback(
    (changes) => {
      setNodes((ns) => changes.applyTo(ns));
      for (const c of changes.toArray()) {
        if (c.type === 'select' && c.selected) {
          setSelected(c.id);
          setSelectedEdge(null);
        }
        if (c.type === 'position' && c.position && c.dragging === false) {
          const { x, y } = c.position;
          update((s) => ({ ...s, layout: { ...(s.layout ?? {}), [c.id]: [Math.round(x), Math.round(y)] } }));
        }
        if (c.type === 'remove') {
          update((s) => removeStep(s, c.id));
          setSelected(null);
        }
      }
    },
    [update],
  );

  const onNodeDragStop = useCallback(
    (_: unknown, node: StepNodeT) => {
      update((s) => ({ ...s, layout: { ...(s.layout ?? {}), [node.id]: [Math.round(node.position.x), Math.round(node.position.y)] } }));
    },
    [update],
  );

  const onEdgesChange: OnEdgesChange<Edge> = useCallback(
    (changes) => {
      for (const c of changes.toArray()) {
        if (c.type === 'select') setSelectedEdge(c.selected ? c.id : null);
        if (c.type === 'remove') {
          const [src, field] = c.id.split(':') as [string, EdgeField];
          if (!EDGE_FIELDS.includes(field)) continue;
          update((s) => ({
            ...s,
            steps: s.steps.map((st) => {
              if (st.id !== src) return st;
              const copy = { ...st };
              delete copy[field];
              return copy;
            }),
          }));
        }
      }
    },
    [update],
  );

  const onConnect = useCallback(
    (c: Connection) => {
      const field = (c.sourceHandle ?? 'next') as EdgeField;
      if (!c.source || !c.target || c.source === c.target) return;
      update((s) => ({ ...s, steps: s.steps.map((st) => (st.id === c.source ? { ...st, [field]: c.target } : st)) }));
    },
    [update],
  );

  if (!scenario) return <div className="empty">{status || 'Loading…'}</div>;

  const step = scenario.steps.find((s) => s.id === selected) ?? null;
  const errors = issues.filter((i) => i.severity === 'error');
  const warnings = issues.filter((i) => i.severity === 'warning');

  /** Positions of every node as currently drawn. */
  // ---- Scripts in the side panel ----------------------------------------

  /** Folder of this scenario inside the scenarios folder. */
  const folder = (name ?? fileName).split('/').slice(0, -1).join('/');
  /** Where a step's `file` may live, in the order runs look for it. */
  const candidates = (file: string) => [...(folder ? [`${folder}/${file}`] : []), file];
  const stepsUsing = (path: string) => scenario.steps.filter((st) => typeof st.params?.file === 'string' && candidates(st.params.file as string).includes(path)).map((st) => st.id);

  const openScript = async (file: string) => {
    for (const path of candidates(file)) {
      try {
        await api.readFile('scenarios', path);
        setPanel({ root: 'scenarios', path, seq: Date.now() });
        setPanelState({ dirty: false, text: null });
        return;
      } catch {
        /* try the next place */
      }
    }
    setStatus(`${file} is not in ${folder ? `${folder}/ or ` : ''}the scenarios folder.${name ? '' : ' Save the scenario first.'}`);
  };

  const showInGraph = (ids: string[]) => {
    if (!ids.length) return;
    setView('graph');
    setSelected(ids[0]);
    setSelectedEdge(null);
    window.setTimeout(() => rf.current?.fitView({ nodes: ids.map((id) => ({ id })), duration: 400, maxZoom: 1.1, padding: 0.4 }), 50);
  };

  const closePanel = () => {
    if (!panel) return;
    if (!panelDirty) return setPanel(null);
    void ask('Unsaved changes', `You have unsaved changes in ${panel.path.split('/').pop()}. Save them?`, [
      ['Save', 'primary'],
      ["Don't save", 'danger'],
    ]).then(async (pick) => {
      if (pick === 0 && !(await panelSave.current?.())) return;
      if (pick >= 0) setPanel(null);
    });
  };

  const currentLayout = (): Record<string, [number, number]> =>
    Object.fromEntries(nodes.map((n) => [n.id, [Math.round(n.position.x), Math.round(n.position.y)]]));

  /** Add a step: under the selected one (and into its chain), or at `at` when dropped on the graph. */
  const addStep = (type: string, at?: [number, number]) => {
    const def = catalogue.find((d) => d.type === type);
    const id = newStepId(scenario, type);
    const params = { ...Object.fromEntries((def?.requiredParams ?? []).map((p) => [p, ''])), ...STARTER_PARAMS[type] };
    const layout = currentLayout();
    const anchor = selected && !at ? scenario.steps.find((st) => st.id === selected) : undefined;
    const linear = anchor && !LINEAR_BREAKERS.includes(anchor.type);
    const newStep: Step = { id, type, params };
    let pos: [number, number];
    if (at) {
      pos = at;
    } else if (anchor && layout[anchor.id]) {
      // Open a gap under the selected step and put the new one there.
      const [ax, ay] = layout[anchor.id];
      for (const k of Object.keys(layout)) if (layout[k][1] > ay) layout[k] = [layout[k][0], layout[k][1] + 120];
      pos = [ax, ay + 120];
    } else {
      const maxY = Math.max(0, ...Object.values(layout).map((p) => p[1]));
      pos = [0, maxY + 120];
    }
    layout[id] = pos;
    update((s) => {
      const steps = s.steps.map((st) => {
        if (!linear || st.id !== anchor!.id) return st;
        // Insert into the chain: anchor -> new -> anchor's old next.
        if (st.next && !def?.terminal) newStep.next = st.next;
        return { ...st, next: id };
      });
      return { ...s, steps: [...steps, newStep], layout };
    });
    setSelected(id);
  };

  const closeDebug = () => {
    if (debug) api.debugStop(debug.id).catch(() => undefined);
    setDebug(null);
    setDebugOpen(false);
  };

  const addRecorded = (rec: Recorded | null) => {
    setRecording(null);
    if (!rec) return;
    if (!rec.steps.length) {
      setStatus('Nothing was recorded.');
      return;
    }
    // A brand-new scenario: the recording replaces the placeholder steps.
    const fresh = !name && JSON.stringify(scenario.steps) === JSON.stringify(EMPTY_SCENARIO.steps);
    const base: Scenario = fresh ? { ...scenario, steps: [{ id: 'done', type: 'flow.end', params: { status: 'ok' } }], start: '', layout: {} } : scenario;
    const layout = fresh ? {} : currentLayout();
    const { scenario: next, first } = insertChain(base, rec.steps, fresh ? null : selected, layout);
    if (fresh && first) {
      next.start = first;
      const last = next.steps.find((st) => st.type !== 'flow.end' && !st.next);
      if (last) last.next = 'done';
      next.layout = { ...(next.layout ?? {}), done: [0, 120 * (rec.steps.length + 1)] };
    }
    next.inputs = { ...(rec.inputs ?? {}), ...(next.inputs ?? {}) };
    update(() => next);
    setSelected(first ?? null);
    setStatus(`Added ${rec.steps.length} recorded step(s).`);
  };

  const ask = (title: string, body: string, labels: [string, 'primary' | 'danger'][]) =>
    new Promise<number>((resolve) =>
      setModal({
        title,
        body,
        buttons: [...labels.map(([label, kind], i) => ({ label, kind, onClick: () => (setModal(null), resolve(i)) })), { label: 'Cancel', onClick: () => (setModal(null), resolve(-1)) }],
      }),
    );

  const save = async (): Promise<boolean> => {
    if (panelDirty && !(await panelSave.current?.())) return false;
    if (!dirty) return true;
    const target = fileName.trim().replace(/^\/+|\/+$/g, '');
    if (!target) {
      setStatus('Enter a file name first.');
      return false;
    }
    if (errors.length) {
      setStatus('Fix the errors before saving.');
      return false;
    }
    if (target !== name && exists(target)) {
      const pick = await ask('Replace scenario?', `${target}.scenario.json already exists. Replace it with this one?`, [['Replace', 'danger']]);
      if (pick !== 0) return false;
    }
    try {
      const r = await api.saveScenario(target, { ...scenario, layout: currentLayout() });
      setDirty(false);
      setName(target);
      setFileName(target);
      setStatus(`Saved ${target}.scenario.json${r.warnings.length ? ` with ${r.warnings.length} warning(s)` : ''}`);
      onSaved(tabKey, target);
      return true;
    } catch (e) {
      const err = e as ApiError;
      if (err.issues) setIssues(err.issues);
      setStatus(`Not saved: ${err.message}`);
      return false;
    }
  };
  saveRef.current = save;

  const applyJson = () => {
    try {
      const parsed = JSON.parse(jsonText) as Scenario;
      setScenario(parsed);
      setDirty(true);
      setJsonErr('');
      setView('graph');
    } catch (e) {
      setJsonErr((e as Error).message);
    }
  };


  return (
    <div className="editor">
      <div className="toolbar">
        <input
          ref={fileInputRef}
          className="file-name"
          value={fileName}
          disabled={!!name}
          placeholder="folder/file-name"
          onChange={(e) => setFileName(e.target.value.replace(/[^a-zA-Z0-9._/-]/g, '-').replace(/\/{2,}/g, '/'))}
          title="Saved as <name>.scenario.json"
        />
        <span className="muted">.scenario.json</span>
        <button
          className="primary"
          onClick={() => void save()}
          disabled={!(dirty || panelDirty) || (dirty && errors.length > 0)}
          title={dirty && errors.length ? 'Fix errors before saving' : panelDirty ? 'Saves the script in the side panel too' : ''}
        >
          {dirty || panelDirty ? 'Save' : 'Saved'}
        </button>
        <button
          onClick={async () => {
            if (!name || dirty) {
              if (!fileName.trim()) {
                setStatus('Give it a file name to save and run it.');
                fileInputRef.current?.focus();
                return;
              }
              if (!(await save())) return;
            }
            setRunning(true);
          }}
          disabled={errors.length > 0}
          title={errors.length ? 'Fix the errors first' : !name || dirty ? 'Saves the scenario, then runs it: runs read scenarios and their scripts from the scenarios folder' : 'Run in a browser'}
        >
          {!name || dirty ? 'Save & Run…' : 'Run…'}
        </button>
        <button onClick={() => setRecordAsk(true)} disabled={!!recording} title="Record clicks and typing in a browser window as steps">
          Record…
        </button>
        <button className={debugOpen ? 'on' : ''} onClick={() => (debugOpen ? closeDebug() : setDebugOpen(true))} title="Run step by step with breakpoints">
          Debug
        </button>
        <div className="seg">
          <button className={view === 'graph' ? 'on' : ''} onClick={() => setView('graph')}>
            Graph
          </button>
          <button className={view === 'vars' ? 'on' : ''} onClick={() => setView('vars')} title="Inputs, variables and built-in values">
            Variables
          </button>
          <button className={view === 'json' ? 'on' : ''} onClick={() => setView('json')}>
            JSON
          </button>
        </div>
        <span className={errors.length ? 'pill bad' : 'pill good'}>
          {errors.length ? `${errors.length} error(s)` : 'valid'}
          {warnings.length ? `, ${warnings.length} warning(s)` : ''}
        </span>
        <span className="status">{status}</span>
        <span className="grow" />
        {name && (
          <button
            className="danger"
            onClick={async () => {
              const pick = await ask('Delete scenario?', `Delete ${name}.scenario.json from the scenarios folder? This can't be undone.`, [['Delete', 'danger']]);
              if (pick !== 0) return;
              try {
                await api.deleteScenario(name);
                onDeleted(tabKey);
              } catch (e) {
                setStatus(`Not deleted: ${(e as Error).message}`);
              }
            }}
          >
            Delete
          </button>
        )}
      </div>
      <div className={`editor-body ${panel ? 'with-panel' : ''}`}>
        <StepPalette catalogue={catalogue} onAdd={(t) => addStep(t)} />
        <main
          className="canvas"
          onDragOver={(e) => {
            if (view === 'graph' && e.dataTransfer.types.includes(STEP_DRAG)) {
              e.preventDefault();
              e.dataTransfer.dropEffect = 'copy';
            }
          }}
          onDrop={(e) => {
            const type = e.dataTransfer.getData(STEP_DRAG);
            if (!type || !rf.current) return;
            e.preventDefault();
            // Centre the node on the pointer (nodes are about 180 x 44).
            const p = rf.current.screenToFlowPosition({ x: e.clientX, y: e.clientY });
            addStep(type, [Math.round(p.x - 90), Math.round(p.y - 22)]);
          }}
        >
          {view === 'graph' ? (
            active && <ReactFlow
              nodes={nodes}
              edges={edges}
              nodeTypes={nodeTypes}
              onNodesChange={onNodesChange}
              onEdgesChange={onEdgesChange}
              onConnect={onConnect}
              onNodeDragStop={onNodeDragStop}
              onInit={(inst) => (rf.current = inst)}
              onPaneClick={() => (setSelected(null), setSelectedEdge(null))}
              deleteKeyCode={['Backspace', 'Delete']}
              fitView
              fitViewOptions={{ padding: 0.15, maxZoom: 1, minZoom: 0.8 }}
              proOptions={{ hideAttribution: true }}
            >
              <Background gap={20} />
              <Controls />
              <MiniMap pannable zoomable nodeColor={(n) => nodeLook((n as StepNodeT).data.step).color} />
            </ReactFlow>
          ) : view === 'vars' ? (
            <VariablesView
              scenario={scenario}
              onChange={(s) => update(() => s)}
              onSelectStep={(id) => {
                setView('graph');
                setSelected(id);
              }}
            />
          ) : (
            <div className="json-view">
              <div className="json-code">
                <CodeEditor value={jsonText} resetKey={jsonKey} file="scenario.json" onChange={setJsonText} />
              </div>
              <div className="row">
                <button className="primary" onClick={applyJson}>
                  Apply JSON
                </button>
                {jsonErr && <span className="error">{jsonErr}</span>}
              </div>
            </div>
          )}
          {recording && <RecordingBar sessionId={recording} onDone={addRecorded} />}
          {pageSession && (
            <div className="page-bar">
              <span>Page browser open for Pick and Test</span>
              <button onClick={closePage}>Close it</button>
            </div>
          )}
          {debugOpen && view === 'graph' && (
            <DebugPanel
              scenario={scenario}
              breakpoints={breakpoints}
              profiles={profiles}
              debug={debug}
              onDebug={setDebug}
              onClose={closeDebug}
            />
          )}
          {issues.length > 0 && !debugOpen && (
            <div className="issues">
              {issues.map((i, n) => (
                <div key={n} className={i.severity} onClick={() => i.step && setSelected(i.step)}>
                  <b>{i.severity}</b> {i.step ? `[${i.step}] ` : ''}
                  {i.message}
                </div>
              ))}
            </div>
          )}
        </main>
        {panel && (
          <aside className="script-panel">
            <FileView
              key={`${panel.root}:${panel.path}:${panel.seq}`}
              tabKey={`${tabKey}:panel`}
              root={panel.root}
              path={panel.path}
              initialText={panel.text}
              active={false}
              desktop={desktop}
              onReport={(_, r) => setPanelState(r)}
              registerSave={(_, fn) => (panelSave.current = fn)}
              onSaved={() => onSaved(tabKey, name ?? '')}
              panel={{
                usedBy: stepsUsing(panel.path),
                onShowInGraph: stepsUsing(panel.path).length ? () => showInGraph(stepsUsing(panel.path)) : undefined,
                onOpenAsTab: () => {
                  onOpenFile(panel.root, panel.path, panelDirty ? (panelState.text ?? undefined) : undefined);
                  setPanel(null);
                },
                onClose: closePanel,
              }}
            />
          </aside>
        )}
        <Resizer side="right" />
        <aside className="side">
          <NamesContext.Provider value={names}>
          {step ? (
            <TargetToolsContext.Provider value={targetTools}>
              <StepInspector
                step={step}
                scenario={scenario}
                catalogue={catalogue}
                onChange={(st) => update((s) => ({ ...s, steps: s.steps.map((x) => (x.id === st.id ? st : x)) }))}
                onRename={(to) => {
                  update((s) => renameStep(s, step.id, to));
                  setSelected(to);
                }}
                onDelete={() => {
                  update((s) => removeStep(s, step.id));
                  setSelected(null);
                }}
                onSetStart={() => update((s) => ({ ...s, start: step.id }))}
                onEditScript={(file) => void openScript(file)}
              />
            </TargetToolsContext.Provider>
          ) : (
            <ScenarioInspector scenario={scenario} onChange={(s) => update(() => s)} onOpenVariables={() => setView('vars')} />
          )}
          </NamesContext.Provider>
        </aside>
      </div>
      {pageAsk && (
        <PageDialog
          url={firstUrl}
          profiles={profiles}
          onClose={() => {
            setPageAsk(false);
            pageWaiter.current?.(null);
            pageWaiter.current = null;
          }}
          onOpened={(id) => {
            setPageAsk(false);
            setPageSession(id);
            pageRef.current = id;
            pageWaiter.current?.(id);
            pageWaiter.current = null;
          }}
        />
      )}
      {recordAsk && (
        <RecordDialog
          profiles={profiles}
          onClose={() => setRecordAsk(false)}
          onStarted={(id) => {
            setRecordAsk(false);
            setRecording(id);
          }}
        />
      )}
      {modal && (
        <Modal title={modal.title} buttons={modal.buttons}>
          {modal.body}
        </Modal>
      )}
      {running && name && <RunDialog name={name} scenario={scenario} onClose={() => setRunning(false)} />}
    </div>
  );
}
