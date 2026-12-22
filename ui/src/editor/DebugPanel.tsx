import { useState } from 'react';
import { api } from '../api';
import type { DebugView, Json, Profile, Scenario } from '../types';
import { logClass } from '../pages/RunView';

function parseValue(t: string): Json {
  try {
    return JSON.parse(t);
  } catch {
    return t;
  }
}

/**
 * Step debugger, docked under the graph. Runs the scenario as it is in the
 * editor (saved or not) in a visible browser, one step at a time.
 */
export function DebugPanel({
  savedName,
  scenario,
  breakpoints,
  profiles,
  debug,
  onDebug,
  onClose,
}: {
  savedName: string | null;
  scenario: Scenario;
  breakpoints: Set<string>;
  profiles: Profile[];
  debug: DebugView | null;
  onDebug: (d: DebugView | null) => void;
  onClose: () => void;
}) {
  const inputs = Object.entries(scenario.inputs ?? {});
  const [values, setValues] = useState<Record<string, string>>(
    Object.fromEntries(
      inputs.map(([k, spec]) => [k, spec.default === undefined ? '' : typeof spec.default === 'string' ? spec.default : JSON.stringify(spec.default)]),
    ),
  );
  const [profile, setProfile] = useState('');
  const [busy, setBusy] = useState('');
  const [error, setError] = useState('');

  const act = async (label: string, fn: () => Promise<DebugView | null>) => {
    setBusy(label);
    setError('');
    try {
      onDebug(await fn());
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy('');
    }
  };

  const control = () => ({ scenarioJson: scenario, breakpoints: [...breakpoints] });

  const start = () =>
    act('Starting', () =>
      api.debugStart({
        scenario: savedName ?? undefined,
        scenarioJson: scenario,
        inputs: Object.fromEntries(Object.entries(values).filter(([, v]) => v !== '').map(([k, v]) => [k, parseValue(v)])),
        profile: profile || undefined,
        headed: true,
      }),
    );

  const stop = async () => {
    if (debug) await api.debugStop(debug.id).catch(() => undefined);
    onDebug(null);
  };

  const missing = inputs.filter(([k, spec]) => spec.required && !values[k]).map(([k]) => k);
  const last = debug?.events[debug.events.length - 1];

  return (
    <div className="debug-panel">
      <div>
        <h4>Debugger</h4>
        {!debug ? (
          <>
            {inputs.map(([k, spec]) => (
              <label key={k} className="field">
                <span>
                  {k}
                  {spec.required ? ' *' : ''}
                </span>
                <input value={values[k] ?? ''} onChange={(e) => setValues({ ...values, [k]: e.target.value })} />
              </label>
            ))}
            <label className="field">
              <span>profile</span>
              <select value={profile} onChange={(e) => setProfile(e.target.value)}>
                <option value="">none (fresh browser)</option>
                {profiles.map((p) => (
                  <option key={p.id}>{p.id}</option>
                ))}
              </select>
            </label>
            <div className="controls">
              <button className="primary" onClick={start} disabled={!!busy || missing.length > 0} title={missing.length ? `Fill in: ${missing.join(', ')}` : 'Open a browser paused at the start step'}>
                {busy || 'Start'}
              </button>
              <button onClick={onClose}>Close</button>
            </div>
          </>
        ) : (
          <>
            <div className="controls">
              <button className="primary" disabled={!!busy || debug.state === 'finished'} onClick={() => act('Stepping', () => api.debugCommand(debug.id, 'step', control()))} title="Run the highlighted step">
                Step
              </button>
              <button disabled={!!busy || debug.state === 'finished'} onClick={() => act('Running', () => api.debugCommand(debug.id, 'continue', control()))} title="Run to the next breakpoint">
                Continue
              </button>
              <button disabled={!!busy} onClick={() => act('Restarting', () => api.debugCommand(debug.id, 'goto', { ...control(), step: scenario.start }))} title="Go back to the start step; the browser and variables stay">
                Restart
              </button>
              <button className="danger" onClick={stop}>
                Stop
              </button>
            </div>
            <div>
              {busy ? (
                <b>{busy}…</b>
              ) : debug.state === 'paused' ? (
                <>
                  Paused before <b>{debug.current}</b>
                </>
              ) : (
                <>
                  Finished: <b className={debug.status === 'ok' ? 'good' : 'error'}>{debug.status}</b>
                  {debug.message ? ` (${debug.message})` : ''}
                </>
              )}
            </div>
            {last && !last.ok && <div className="error">{last.error}</div>}
            <p className="muted">Click the dot on a step to set a breakpoint. Edits apply on the next Step or Continue.</p>
          </>
        )}
        {error && <div className="error">{error}</div>}
      </div>
      <div>
        <h4>Steps run</h4>
        {(debug?.events ?? []).map((e, i) => (
          <div key={i}>
            <div className={e.ok ? 'ev' : 'ev bad'} title={e.error}>
              <span>{e.ok ? '✓' : '✗'}</span>
              <span>{e.step}</span>
              <span className="muted">{e.type}</span>
              <span className="ms">{e.ms} ms</span>
            </div>
            {e.log && <div className={`ev-log ${logClass(e)}`}>📝 {e.log}</div>}
          </div>
        ))}
        {!debug?.events.length && <div className="muted">Nothing yet.</div>}
      </div>
      <div>
        <h4>Variables</h4>
        <pre className="mono">{debug ? JSON.stringify(debug.variables, null, 2) : '{}'}</pre>
      </div>
    </div>
  );
}
