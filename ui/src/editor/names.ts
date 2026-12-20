import { createContext } from 'react';
import type { Json, Scenario, Step } from '../types';

/** A name a template can use, and where it comes from. */
export interface NameInfo {
  name: string;
  kind: 'input' | 'variable' | 'step' | 'builtin';
  help?: string;
  /** Steps that set it. */
  setBy: string[];
  /** Steps that read it in a param, log line or condition. */
  readBy: string[];
}

/** Values every job has. Variables and inputs of the same name win. */
export const BUILTINS: [string, string][] = [
  ['run.job', 'Job number in this run, from 0 (the job-N folder).'],
  ['run.attempt', 'How many jobs this run has started so far, this one included, from 1.'],
  ['run.id', 'Id of the run, e.g. run-1797627560-1.'],
  ['run.profile', 'Profile this job runs under; empty without one.'],
  ['run.scenario', 'Name of the scenario.'],
  ['run.step', 'Id of the step running now.'],
  ['run.startedAt', 'When this job started, e.g. 2026-12-19 11:28:42.'],
  ['run.outDir', "This job's output folder."],
  ['now', 'Current date and time, e.g. 2026-12-19 11:28:42.'],
  ['today', 'Current date, e.g. 2026-12-19.'],
  ['lastError', 'Message of the last error; set when a step fails.'],
  ['pageUrl', 'Address of the page after the last browser.navigate.'],
];

/** Variable a step writes when it has no `into`. */
function defaultInto(step: Step): string | undefined {
  const op = typeof step.params?.op === 'string' ? step.params.op : '';
  switch (step.type) {
    case 'data.fake':
      return 'person';
    case 'otp.totp':
    case 'otp.email':
      return 'otp';
    case 'otp.sms':
    case 'otp.smsNumber':
      return 'sms';
    case 'captcha.solve':
      return 'captcha';
    case 'ext.exec':
      return 'exec';
    case 'ext.script':
      return 'scriptResult';
    case 'net.httpRequest':
      return 'response';
    case 'data.excelRead':
      return 'rows';
    case 'data.sheets':
      return op === 'read' ? 'rows' : undefined;
    case 'data.list':
      return { take: 'item', get: 'item', count: 'count', contains: 'found', remove: 'removed', read: 'list' }[op];
    case 'data.table':
      return { take: 'row', get: 'row', count: 'count', find: 'rows', read: 'rows', update: 'updated', remove: 'removed' }[op];
  }
  return undefined;
}

/** Names a step writes. */
export function stepWrites(step: Step): string[] {
  const p = step.params ?? {};
  const str = (k: string) => (typeof p[k] === 'string' && p[k] ? (p[k] as string) : undefined);
  const out: (string | undefined)[] = [];
  if (step.type === 'data.set') out.push(str('name'));
  else if (step.type === 'flow.loop') out.push(str('counter') ?? 'loop');
  else if (step.type === 'flow.forEach') out.push(str('as') ?? 'item', str('index') ?? 'index');
  else if (step.type === 'flow.retry') out.push(str('counter'));
  else if (step.type === 'browser.navigate') out.push('pageUrl');
  else if (step.type === 'browser.newTab' || step.type === 'browser.switchTab') out.push('tabIndex');
  if (step.type !== 'data.set' && step.type !== 'data.global') out.push(str('into') ?? defaultInto(step));
  else if (step.type === 'data.global') out.push(str('into') ?? (str('op') === 'get' || str('op') === 'incr' ? str('name') : undefined));
  return out.filter((n): n is string => !!n && !n.includes('{{'));
}

const WORDS = new Set(['true', 'false', 'null', 'and', 'or', 'not', 'contains', 'matches', 'in']);

/** Top-level names a step reads: `{{x.y}}` gives x, `{{inputs.x}}` gives x. */
export function stepReads(step: Step): string[] {
  const found = new Set<string>();
  const add = (path: string) => {
    const parts = path.split('.');
    if ((parts[0] === 'inputs' || parts[0] === 'vars') && parts[1]) found.add(parts[1]);
    else if (parts[0] === 'run' && parts[1]) found.add(`run.${parts[1]}`);
    else found.add(parts[0]);
  };
  const scan = (v: Json | undefined, condition = false) => {
    if (typeof v === 'string') {
      for (const m of v.matchAll(/\{\{\s*([A-Za-z_][\w.]*)\??\s*\}\}/g)) add(m[1]);
      if (condition) {
        // Bare names in conditions: count > 3, status == "ok".
        const unquoted = v.replace(/"[^"]*"|'[^']*'|\{\{[^}]*\}\}/g, ' ');
        for (const m of unquoted.matchAll(/(?<![\w.])([A-Za-z_][\w.]*)/g)) if (!WORDS.has(m[1])) add(m[1]);
      }
    } else if (Array.isArray(v)) v.forEach((x) => scan(x));
    else if (v && typeof v === 'object') Object.values(v).forEach((x) => scan(x));
  };
  for (const [k, v] of Object.entries(step.params ?? {})) scan(v as Json, k === 'condition' || k === 'while');
  scan(step.log);
  scan(step.logError);
  return [...found];
}

/** Every name the scenario declares, sets or reads, plus the built-ins. */
export function scenarioNames(scenario: Scenario): NameInfo[] {
  const map = new Map<string, NameInfo>();
  const get = (name: string, kind: NameInfo['kind']) => {
    let n = map.get(name);
    if (!n) map.set(name, (n = { name, kind, setBy: [], readBy: [] }));
    return n;
  };
  for (const [name, spec] of Object.entries(scenario.inputs ?? {})) get(name, 'input').help = spec.description;
  for (const name of Object.keys(scenario.variables ?? {})) get(name, 'variable').help = scenario.variableNotes?.[name];
  for (const [name, help] of BUILTINS) get(name, 'builtin').help = help;
  for (const step of scenario.steps) {
    for (const n of stepWrites(step)) {
      const info = map.get(n) ?? get(n, 'step');
      if (!info.setBy.includes(step.id)) info.setBy.push(step.id);
    }
  }
  for (const step of scenario.steps) {
    for (const n of stepReads(step)) {
      const info = map.get(n) ?? map.get(n.split('.')[0]);
      if (info && !info.readBy.includes(step.id)) info.readBy.push(step.id);
      else if (!info) get(n, 'step').readBy.push(step.id);
    }
  }
  return [...map.values()];
}

/** Names offered by the `{{` picker in step fields. */
export const NamesContext = createContext<NameInfo[]>([]);
