import { MarkerType, type Edge, type Node } from '@xyflow/react';
import { EDGE_FIELDS, type EdgeField, type Json, type Scenario, type Step, type StepType } from '../types';

export interface StepNodeData extends Record<string, unknown> {
  step: Step;
  isStart: boolean;
  handles: EdgeField[];
  errors: string[];
  warnings: string[];
  /** Step debugger: `current` = paused here; ok/error = last result. */
  debug?: 'current' | 'ok' | 'error';
  breakpoint: boolean;
  onToggleBreakpoint?: (id: string) => void;
}

/** What the debugger knows, for drawing it on the graph. */
export interface DebugMarks {
  current?: string;
  results: Record<string, boolean>;
  breakpoints: Set<string>;
  onToggleBreakpoint: (id: string) => void;
}

export type StepNodeT = Node<StepNodeData, 'step'>;

/**
 * Arrow look per edge type, after ZennoPoster: green for the normal (success)
 * path, red dashed for failures, other branches told apart by colour and dash.
 */
export const EDGE_STYLE: Record<EdgeField, { color: string; label: string; dash?: string }> = {
  next: { color: '#43a047', label: '' },
  then: { color: '#43a047', label: 'then' },
  else: { color: '#fb8c00', label: 'else' },
  onError: { color: '#e53935', label: 'on error', dash: '6 4' },
  onExhausted: { color: '#8e24aa', label: 'exhausted', dash: '9 3 2 3' },
  body: { color: '#00838f', label: 'body' },
};
export const RETRY_EDGE = { color: '#1e88e5', dash: '2 4' };
export const CASE_EDGE = { color: '#6d4c41', dash: '5 3' };

/** `flow.switch` cases as [value, step id] pairs. */
export function switchCases(step: Step): [string, string][] {
  const cases = step.params?.cases;
  if (step.type !== 'flow.switch' || !cases || typeof cases !== 'object' || Array.isArray(cases)) return [];
  return Object.entries(cases).filter((e): e is [string, string] => typeof e[1] === 'string');
}

/** Steps a step can jump to besides its edges: retry `goto` and switch cases. */
function jumpTargets(step: Step): string[] {
  const out = switchCases(step).map(([, to]) => to);
  const goto = step.params?.goto;
  if (typeof goto === 'string') out.push(goto);
  return out;
}

/** Point switch cases at `to` instead of `from`; `to` undefined drops them. */
function retargetCases(step: Step, from: string, to?: string): Step {
  if (!switchCases(step).some(([, t]) => t === from)) return step;
  const cases: { [k: string]: string } = {};
  for (const [v, t] of switchCases(step)) {
    if (t !== from) cases[v] = t;
    else if (to) cases[v] = to;
  }
  return { ...step, params: { ...step.params, cases } };
}

export type NodeShape =
  | 'round' // plain action
  | 'pill' // waiting
  | 'square' // code
  | 'document' // reads/saves the page
  | 'parallelogram' // data in/out
  | 'send' // network request
  | 'octagon' // captcha / one-time codes
  | 'diamond' // condition
  | 'hexagon' // retry loop
  | 'subroutine' // call another scenario
  | 'circle'; // end

/** Fill colour and shape for a step, in the spirit of ZennoPoster's palette. */
export function nodeLook(step: Pick<Step, 'type' | 'params'>): { color: string; shape: NodeShape } {
  switch (step.type) {
    case 'flow.end':
      return { color: step.params?.status === 'error' ? '#e53935' : '#43a047', shape: 'circle' };
    case 'flow.if':
      return { color: '#f9a825', shape: 'diamond' };
    case 'flow.retry':
      return { color: '#ef6c00', shape: 'hexagon' };
    case 'flow.loop':
    case 'flow.forEach':
      return { color: '#00838f', shape: 'hexagon' };
    case 'flow.switch':
      return { color: '#6d4c41', shape: 'diamond' };
    case 'flow.wait':
      return { color: '#90a4ae', shape: 'pill' };
    case 'flow.call':
      return { color: '#3949ab', shape: 'subroutine' };
  }
  return FAMILY_LOOK[step.type.split('.')[0]] ?? { color: '#90a4ae', shape: 'round' };
}

export const FAMILY_LOOK: Record<string, { color: string; shape: NodeShape }> = {
  browser: { color: '#1e88e5', shape: 'round' },
  input: { color: '#7e57c2', shape: 'round' },
  page: { color: '#00897b', shape: 'document' },
  net: { color: '#0097a7', shape: 'send' },
  data: { color: '#8d6e63', shape: 'parallelogram' },
  ext: { color: '#546e7a', shape: 'square' },
  captcha: { color: '#d81b60', shape: 'octagon' },
  otp: { color: '#5e35b1', shape: 'octagon' },
  flow: { color: '#78909c', shape: 'round' },
};

/** Which outgoing handles a step type shows. */
export function handlesFor(type: string, catalogue: StepType[]): EdgeField[] {
  const def = catalogue.find((d) => d.type === type);
  if (def?.terminal) return [];
  const branches = (def?.branches ?? []) as EdgeField[];
  const main: EdgeField[] = branches.includes('then') ? ['then', 'else'] : ['next'];
  const extra = branches.filter((b) => b !== 'then' && b !== 'else');
  return [...main, ...extra, 'onError'];
}

/** Positions for steps without a saved layout: one row per distance from start. */
export function autoLayout(s: Scenario): Record<string, [number, number]> {
  const out: Record<string, [number, number]> = {};
  const depth = new Map<string, number>();
  const byId = new Map(s.steps.map((st) => [st.id, st]));
  const queue: string[] = [];
  if (byId.has(s.start)) {
    depth.set(s.start, 0);
    queue.push(s.start);
  }
  while (queue.length) {
    const id = queue.shift()!;
    const step = byId.get(id)!;
    const targets = EDGE_FIELDS.map((f) => step[f]).filter((t): t is string => !!t);
    targets.push(...jumpTargets(step));
    for (const t of targets) {
      if (byId.has(t) && !depth.has(t)) {
        depth.set(t, depth.get(id)! + 1);
        queue.push(t);
      }
    }
  }
  let maxDepth = Math.max(0, ...depth.values());
  const rows = new Map<number, number>();
  for (const st of s.steps) {
    let d = depth.get(st.id);
    if (d === undefined) d = ++maxDepth;
    const col = rows.get(d) ?? 0;
    rows.set(d, col + 1);
    out[st.id] = [col * 260, d * 120];
  }
  return out;
}

export function buildNodes(
  s: Scenario,
  catalogue: StepType[],
  issues: { step?: string; severity: string; message: string }[],
  prev: StepNodeT[],
  selected: string | null,
  marks?: DebugMarks,
): StepNodeT[] {
  const prevById = new Map(prev.map((n) => [n.id, n]));
  const auto = s.steps.some((st) => !s.layout?.[st.id]) ? autoLayout(s) : {};
  return s.steps.map((step) => {
    const old = prevById.get(step.id);
    const pos = s.layout?.[step.id] ?? auto[step.id] ?? [0, 0];
    return {
      ...(old ?? {}),
      id: step.id,
      type: 'step',
      selected: step.id === selected,
      position: old?.dragging ? old.position : { x: pos[0], y: pos[1] },
      data: {
        step,
        isStart: step.id === s.start,
        handles: handlesFor(step.type, catalogue),
        errors: issues.filter((i) => i.step === step.id && i.severity === 'error').map((i) => i.message),
        warnings: issues.filter((i) => i.step === step.id && i.severity === 'warning').map((i) => i.message),
        debug:
          marks?.current === step.id
            ? 'current'
            : marks && step.id in marks.results
              ? marks.results[step.id]
                ? 'ok'
                : 'error'
              : undefined,
        breakpoint: !!marks?.breakpoints.has(step.id),
        onToggleBreakpoint: marks?.onToggleBreakpoint,
      },
    };
  });
}

export function buildEdges(s: Scenario, selected: string | null): Edge[] {
  const ids = new Set(s.steps.map((st) => st.id));
  const edges: Edge[] = [];
  for (const step of s.steps) {
    for (const f of EDGE_FIELDS) {
      const target = step[f];
      if (!target || !ids.has(target)) continue;
      const st = EDGE_STYLE[f];
      const id = `${step.id}:${f}`;
      edges.push({
        id,
        source: step.id,
        sourceHandle: f,
        target,
        label: st.label || undefined,
        selected: id === selected,
        style: { stroke: st.color, strokeWidth: id === selected ? 3 : 1.75, strokeDasharray: st.dash },
        labelStyle: { fill: st.color, fontSize: 11, fontWeight: 600 },
        markerEnd: { type: MarkerType.ArrowClosed, color: st.color },
      });
    }
    const goto = step.params?.goto;
    if (step.type === 'flow.retry' && typeof goto === 'string' && ids.has(goto)) {
      edges.push({
        id: `${step.id}:goto`,
        source: step.id,
        sourceHandle: 'next',
        target: goto,
        label: 'retry',
        deletable: false,
        selectable: false,
        animated: true,
        style: { stroke: RETRY_EDGE.color, strokeWidth: 1.75, strokeDasharray: RETRY_EDGE.dash },
        labelStyle: { fill: RETRY_EDGE.color, fontSize: 11 },
        markerEnd: { type: MarkerType.ArrowClosed, color: RETRY_EDGE.color },
      });
    }
    for (const [value, target] of switchCases(step)) {
      if (!ids.has(target)) continue;
      edges.push({
        id: `${step.id}:case:${value}`,
        source: step.id,
        sourceHandle: 'next',
        target,
        label: `= ${value}`,
        deletable: false,
        selectable: false,
        style: { stroke: CASE_EDGE.color, strokeWidth: 1.75, strokeDasharray: CASE_EDGE.dash },
        labelStyle: { fill: CASE_EDGE.color, fontSize: 11, fontWeight: 600 },
        markerEnd: { type: MarkerType.ArrowClosed, color: CASE_EDGE.color },
      });
    }
  }
  return edges;
}

/** A fresh, unused step id like `click_2`. */
export function newStepId(s: Scenario, type: string): string {
  const base = type.split('.').pop()!.replace(/[^a-zA-Z0-9]/g, '').toLowerCase() || 'step';
  const taken = new Set(s.steps.map((st) => st.id));
  for (let i = 1; ; i++) {
    const id = `${base}_${i}`;
    if (!taken.has(id)) return id;
  }
}

/** Remove a step and every edge that points at it. */
export function removeStep(s: Scenario, id: string): Scenario {
  const steps = s.steps
    .filter((st) => st.id !== id)
    .map((st) => {
      const copy = retargetCases({ ...st }, id);
      for (const f of EDGE_FIELDS) if (copy[f] === id) delete copy[f];
      return copy;
    });
  const layout = { ...(s.layout ?? {}) };
  delete layout[id];
  return { ...s, steps, layout, start: s.start === id ? (steps[0]?.id ?? '') : s.start };
}

/** Rename a step id everywhere it is referenced. */
export function renameStep(s: Scenario, from: string, to: string): Scenario {
  const steps = s.steps.map((st) => {
    const copy = retargetCases({ ...st, id: st.id === from ? to : st.id }, from, to);
    for (const f of EDGE_FIELDS) if (copy[f] === from) copy[f] = to;
    if (copy.params?.goto === from) copy.params = { ...copy.params, goto: to };
    return copy;
  });
  const layout = { ...(s.layout ?? {}) };
  if (layout[from]) {
    layout[to] = layout[from];
    delete layout[from];
  }
  const onError = s.onError?.goto === from ? { ...s.onError, goto: to } : s.onError;
  return { ...s, steps, layout, onError, start: s.start === from ? to : s.start };
}

/** Params a new step starts with, where blanks would not run. */
export const STARTER_PARAMS: Record<string, { [k: string]: Json }> = {
  'flow.loop': { times: 3, counter: 'loop' },
  'flow.forEach': { items: '{{rows}}', as: 'item' },
  'flow.switch': { value: '{{status}}', cases: {} },
  'data.list': { op: 'take', path: 'accounts.txt', into: 'item' },
  'data.table': { op: 'take', path: 'accounts.csv', into: 'row' },
  'data.global': { op: 'incr', name: 'done' },
  'data.parse': { input: '{{response}}', json: '$.items[*]', all: true, into: 'items' },
  'data.text': { op: 'spin', input: '{Hi|Hello} there', into: 'text' },
  'data.fake': { locale: 'en', into: 'person' },
  'data.excelRead': { path: 'data.xlsx', into: 'rows' },
  'data.excelWrite': { path: 'out/result.xlsx', rows: '{{rows}}', append: true },
  'data.sql': { url: 'sqlite:data.db', query: 'SELECT 1', into: 'rows' },
  'data.sheets': { op: 'read', spreadsheet: '', range: 'Sheet1!A:Z', credentials: 'service-account.json', header: true, into: 'rows' },
};

export const LINEAR_BREAKERS = ['flow.if', 'flow.end', 'flow.retry', 'flow.switch'];

/**
 * Insert a chain of steps (e.g. from the recorder) after `anchorId`, or before
 * the scenario's ok-end when nothing is selected. Ids are made unique, the
 * chain is linked in, and the steps below are moved down to make room.
 */
export function insertChain(
  s: Scenario,
  incoming: Step[],
  anchorId: string | null,
  layout: Record<string, [number, number]>,
): { scenario: Scenario; first?: string } {
  if (!incoming.length) return { scenario: s };
  let work: Scenario = { ...s, steps: [...s.steps] };
  const chain: Step[] = [];
  for (const st of incoming) {
    const id = newStepId({ ...work, steps: [...work.steps, ...chain] }, st.type);
    chain.push({ ...st, id });
  }
  for (let i = 0; i < chain.length - 1; i++) chain[i].next = chain[i + 1].id;

  let anchor = anchorId ? work.steps.find((st) => st.id === anchorId) : undefined;
  if (anchor && LINEAR_BREAKERS.includes(anchor.type)) anchor = undefined;
  if (!anchor) {
    // The step that leads into an end step, e.g. "... -> done".
    const ends = new Set(work.steps.filter((st) => st.type === 'flow.end').map((st) => st.id));
    anchor = work.steps.find((st) => st.next && ends.has(st.next) && !LINEAR_BREAKERS.includes(st.type));
  }
  const lay = { ...layout };
  if (anchor) {
    const after = anchor.next;
    if (after) chain[chain.length - 1].next = after;
    work.steps = work.steps.map((st) => (st.id === anchor!.id ? { ...st, next: chain[0].id } : st));
    const [ax, ay] = lay[anchor.id] ?? [0, 0];
    const shift = 120 * chain.length;
    for (const k of Object.keys(lay)) if (lay[k][1] > ay) lay[k] = [lay[k][0], lay[k][1] + shift];
    chain.forEach((st, i) => (lay[st.id] = [ax, ay + 120 * (i + 1)]));
  } else {
    const maxY = Math.max(0, ...Object.values(lay).map((p) => p[1]));
    chain.forEach((st, i) => (lay[st.id] = [0, maxY + 120 * (i + 1)]));
    if (!work.steps.length) work.start = chain[0].id;
  }
  work = { ...work, steps: [...work.steps, ...chain], layout: lay };
  return { scenario: work, first: chain[0].id };
}
