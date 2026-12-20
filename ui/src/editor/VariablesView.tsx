import { useEffect, useMemo, useState } from 'react';
import type { InputSpec, Json, Scenario } from '../types';
import { BUILTINS, scenarioNames, type NameInfo } from './names';

const TYPES: InputSpec['type'][] = ['string', 'number', 'boolean', 'secret', 'list', 'object'];

/** Strings as-is, everything else as JSON. */
const show = (v: Json | undefined) => (v === undefined ? '' : typeof v === 'string' ? v : JSON.stringify(v));

/** Numbers, booleans, lists and objects typed as JSON; the rest is text. */
function parse(text: string): Json {
  const t = text.trim();
  if (/^[[{]/.test(t) || /^-?\d+(\.\d+)?$/.test(t) || t === 'true' || t === 'false' || t === 'null') {
    try {
      return JSON.parse(t);
    } catch {
      /* text */
    }
  }
  return text;
}

const validName = (n: string) => /^[A-Za-z_][\w]*$/.test(n);

/** A text cell that commits on blur or Enter. */
function Cell({ value, onCommit, placeholder, mono }: { value: string; onCommit: (v: string) => void; placeholder?: string; mono?: boolean }) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  return (
    <input
      className={mono ? 'mono' : ''}
      value={text}
      placeholder={placeholder}
      onChange={(e) => setText(e.target.value)}
      onBlur={() => text !== value && onCommit(text)}
      onKeyDown={(e) => e.key === 'Enter' && (e.target as HTMLInputElement).blur()}
    />
  );
}

function StepLinks({ ids, onSelect }: { ids: string[]; onSelect: (id: string) => void }) {
  if (!ids.length) return <span className="muted">—</span>;
  return (
    <>
      {ids.map((id, i) => (
        <span key={id}>
          {i > 0 && ', '}
          <button className="link mono" onClick={() => onSelect(id)} title="Show this step">
            {id}
          </button>
        </span>
      ))}
    </>
  );
}

/** Put `key` under a new name in an object, keeping the order. */
function renameKey<T>(obj: Record<string, T>, from: string, to: string): Record<string, T> {
  return Object.fromEntries(Object.entries(obj).map(([k, v]) => [k === from ? to : k, v]));
}

/**
 * The scenario's inputs, variables and built-in values in one place, with
 * the steps that set and read each name.
 */
export function VariablesView({ scenario, onChange, onSelectStep }: { scenario: Scenario; onChange: (s: Scenario) => void; onSelectStep: (id: string) => void }) {
  const names = useMemo(() => scenarioNames(scenario), [scenario]);
  const byName = new Map(names.map((n) => [n.name, n]));
  const [err, setErr] = useState('');
  const inputs = scenario.inputs ?? {};
  const vars = scenario.variables ?? {};
  const notes = scenario.variableNotes ?? {};
  const taken = (n: string) => n in inputs || n in vars;
  const usage = (n: string) => byName.get(n) ?? { setBy: [], readBy: [] };

  const setInputs = (next: Record<string, InputSpec>) => onChange({ ...scenario, inputs: Object.keys(next).length ? next : undefined });
  const setVars = (next: Record<string, Json>, nextNotes = notes) =>
    onChange({
      ...scenario,
      variables: Object.keys(next).length ? next : undefined,
      variableNotes: Object.keys(nextNotes).length ? nextNotes : undefined,
    });

  const rename = (kind: 'input' | 'variable', from: string, to: string) => {
    to = to.trim();
    if (to === from) return;
    if (!validName(to)) return setErr(`"${to}" is not a valid name: use letters, digits and _, not starting with a digit.`);
    if (taken(to)) return setErr(`"${to}" is already used.`);
    setErr(`Renamed ${from} to ${to}. Steps that use {{${kind === 'input' ? 'inputs.' : ''}${from}}} still need changing.`);
    if (kind === 'input') setInputs(renameKey(inputs, from, to));
    else {
      const n = { ...notes };
      if (from in n) {
        n[to] = n[from];
        delete n[from];
      }
      setVars(renameKey(vars, from, to), n);
    }
  };
  const fresh = (base: string) => {
    let i = 1;
    while (taken(`${base}${i}`)) i++;
    return `${base}${i}`;
  };

  // Names steps set or read that are not declared above.
  const fromSteps = names.filter((n) => n.kind === 'step');
  const unknown = fromSteps.filter((n) => !n.setBy.length);

  return (
    <div className="vars-view">
      <p className="muted intro">
        Use any name below in a step field as <code>{'{{name}}'}</code> (inputs as <code>{'{{inputs.name}}'}</code>). Typing{' '}
        <code>{'{{'}</code> in a field lists them.
      </p>
      {err && <p className="note">{err}</p>}

      <section>
        <div className="vars-head">
          <h3>Inputs</h3>
          <span className="muted">Values given when a run starts: in the run dialog, a CSV row, the CLI, the API or MCP.</span>
          <button onClick={() => setInputs({ ...inputs, [fresh('input')]: { type: 'string' } })}>+ Add input</button>
        </div>
        {Object.keys(inputs).length === 0 ? (
          <p className="muted">No inputs.</p>
        ) : (
          <table className="vars-table">
            <thead>
              <tr>
                <th>name</th>
                <th>type</th>
                <th title="The run cannot start without it">required</th>
                <th>default</th>
                <th>description</th>
                <th>read by</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {Object.entries(inputs).map(([name, spec]) => (
                <tr key={name}>
                  <td>
                    <Cell mono value={name} onCommit={(v) => rename('input', name, v)} />
                  </td>
                  <td>
                    <select value={spec.type} onChange={(e) => setInputs({ ...inputs, [name]: { ...spec, type: e.target.value as InputSpec['type'] } })}>
                      {TYPES.map((t) => (
                        <option key={t}>{t}</option>
                      ))}
                    </select>
                  </td>
                  <td className="center">
                    <input type="checkbox" checked={!!spec.required} onChange={(e) => setInputs({ ...inputs, [name]: { ...spec, required: e.target.checked || undefined } })} />
                  </td>
                  <td>
                    <Cell
                      mono
                      value={show(spec.default)}
                      placeholder={spec.type === 'secret' ? 'secret name' : '—'}
                      onCommit={(v) => {
                        const next = { ...spec };
                        if (v === '') delete next.default;
                        else next.default = spec.type === 'string' || spec.type === 'secret' ? v : parse(v);
                        setInputs({ ...inputs, [name]: next });
                      }}
                    />
                  </td>
                  <td>
                    <Cell value={spec.description ?? ''} placeholder="what it is for" onCommit={(v) => setInputs({ ...inputs, [name]: { ...spec, description: v || undefined } })} />
                  </td>
                  <td>
                    <StepLinks ids={usage(name).readBy} onSelect={onSelectStep} />
                  </td>
                  <td>
                    <button
                      className="link danger"
                      onClick={() => {
                        const next = { ...inputs };
                        delete next[name];
                        setInputs(next);
                      }}
                    >
                      remove
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>

      <section>
        <div className="vars-head">
          <h3>Variables</h3>
          <span className="muted">Values steps change while a job runs. Each job starts with these values.</span>
          <button onClick={() => setVars({ ...vars, [fresh('var')]: '' })}>+ Add variable</button>
        </div>
        {Object.keys(vars).length === 0 ? (
          <p className="muted">No declared variables.</p>
        ) : (
          <table className="vars-table">
            <thead>
              <tr>
                <th>name</th>
                <th title="Text, a number, true/false, a [list] or an {object}">starting value</th>
                <th>description</th>
                <th>set by</th>
                <th>read by</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {Object.entries(vars).map(([name, value]) => (
                <tr key={name}>
                  <td>
                    <Cell mono value={name} onCommit={(v) => rename('variable', name, v)} />
                  </td>
                  <td>
                    <Cell mono value={show(value)} placeholder='"" (empty)' onCommit={(v) => setVars({ ...vars, [name]: parse(v) })} />
                  </td>
                  <td>
                    <Cell value={notes[name] ?? ''} placeholder="what it is for" onCommit={(v) => setVars(vars, v ? { ...notes, [name]: v } : Object.fromEntries(Object.entries(notes).filter(([k]) => k !== name)))} />
                  </td>
                  <td>
                    <StepLinks ids={usage(name).setBy} onSelect={onSelectStep} />
                  </td>
                  <td>
                    <StepLinks ids={usage(name).readBy} onSelect={onSelectStep} />
                  </td>
                  <td>
                    <button
                      className="link danger"
                      onClick={() => {
                        const next = { ...vars };
                        delete next[name];
                        const n = { ...notes };
                        delete n[name];
                        setVars(next, n);
                      }}
                    >
                      remove
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>

      {fromSteps.length > 0 && (
        <section>
          <div className="vars-head">
            <h3>Set by steps</h3>
            <span className="muted">Names steps create without a declaration. Declare one to give it a starting value and a description.</span>
          </div>
          <table className="vars-table">
            <thead>
              <tr>
                <th>name</th>
                <th>set by</th>
                <th>read by</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {fromSteps.map((n: NameInfo) => (
                <tr key={n.name} className={n.setBy.length ? '' : 'warn'}>
                  <td className="mono">{n.name}</td>
                  <td>
                    {n.setBy.length ? (
                      <StepLinks ids={n.setBy} onSelect={onSelectStep} />
                    ) : (
                      <span className="warn-text" title="No step sets it. A script step may, or it is a typo.">
                        nothing sets it
                      </span>
                    )}
                  </td>
                  <td>
                    <StepLinks ids={n.readBy} onSelect={onSelectStep} />
                  </td>
                  <td>
                    {validName(n.name) && (
                      <button className="link" onClick={() => setVars({ ...vars, [n.name]: '' })}>
                        declare
                      </button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          {unknown.length > 0 && (
            <p className="muted">
              {unknown.length} name{unknown.length > 1 ? 's are' : ' is'} read but never set by a step. A script step may set {unknown.length > 1 ? 'them' : 'it'}; otherwise
              check for a typo.
            </p>
          )}
        </section>
      )}

      <section>
        <div className="vars-head">
          <h3>Built-in</h3>
          <span className="muted">Always there, read-only. A variable or input with the same name wins.</span>
        </div>
        <table className="vars-table">
          <tbody>
            {BUILTINS.map(([name, help]) => (
              <tr key={name}>
                <td className="mono">{`{{${name}}}`}</td>
                <td>{help}</td>
                <td>
                  <StepLinks ids={usage(name).readBy} onSelect={onSelectStep} />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>
    </div>
  );
}
