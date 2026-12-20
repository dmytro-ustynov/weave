import { useEffect, useState } from 'react';
import { api } from '../api';
import type { Json, Profile, RunRecord, Scenario } from '../types';
import { RunView } from './RunView';
import { csvObjects } from '../csv';

function parseValue(t: string): Json {
  try {
    return JSON.parse(t);
  } catch {
    return t;
  }
}

export function RunDialog({ name, scenario, onClose }: { name: string; scenario: Scenario; onClose: () => void }) {
  const inputs = Object.entries(scenario.inputs ?? {});
  const [values, setValues] = useState<Record<string, string>>(
    Object.fromEntries(inputs.map(([k, spec]) => [k, spec.default === undefined ? '' : typeof spec.default === 'string' ? spec.default : JSON.stringify(spec.default)])),
  );
  const [profiles, setProfiles] = useState<Profile[]>([]);
  const [chosen, setChosen] = useState<string[]>([]);
  const [csv, setCsv] = useState('');
  const [repeat, setRepeat] = useState(1);
  const [concurrency, setConcurrency] = useState(4);
  const [headed, setHeaded] = useState(true);
  const [untilOk, setUntilOk] = useState('');
  const [maxAttempts, setMaxAttempts] = useState('');
  const [priority, setPriority] = useState('');
  const [minFreeMem, setMinFreeMem] = useState('');
  const [maxCpu, setMaxCpu] = useState('');
  const [run, setRun] = useState<RunRecord | null>(null);
  const [error, setError] = useState('');

  useEffect(() => {
    api.listProfiles().then(setProfiles, () => setProfiles([]));
  }, []);

  useEffect(() => {
    if (!run || run.state !== 'running') return;
    const t = window.setTimeout(() => api.getRun(run.id).then(setRun), 700);
    return () => window.clearTimeout(t);
  }, [run]);

  const start = async () => {
    setError('');
    const shared = Object.fromEntries(Object.entries(values).filter(([, v]) => v !== '').map(([k, v]) => [k, parseValue(v)]));
    const rows = csv.trim() ? csvObjects(csv) : Array.from({ length: repeat }, () => ({}));
    try {
      const num = (v: string) => (v.trim() && Number(v) > 0 ? Number(v) : undefined);
      setRun(
        await api.startRun({
          scenario: name,
          inputs: shared,
          jobs: rows,
          profiles: chosen,
          concurrency,
          headed,
          untilOk: num(untilOk),
          maxAttempts: num(maxAttempts),
          priority: priority.trim() ? Number(priority) || 0 : undefined,
          minFreeMemMb: num(minFreeMem),
          maxCpuPercent: num(maxCpu),
        }),
      );
    } catch (e) {
      setError((e as Error).message);
    }
  };

  return (
    <div className="modal-back" onClick={onClose}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <h2>Run {scenario.name}</h2>
        {!run ? (
          <>
            {inputs.length > 0 && <h4>Inputs</h4>}
            {inputs.map(([k, spec]) => (
              <label className="field" key={k}>
                <span>
                  {k}
                  {spec.required && <b className="req">*</b>} <i className="muted">{spec.type}</i>
                </span>
                <input
                  type={spec.type === 'secret' ? 'password' : 'text'}
                  value={values[k] ?? ''}
                  onChange={(e) => setValues({ ...values, [k]: e.target.value })}
                  placeholder={spec.description ?? ''}
                />
              </label>
            ))}
            <h4>Jobs</h4>
            <label className="field">
              <span>CSV, one job per row (header = input names). Leave empty to repeat.</span>
              <textarea rows={4} className="mono" value={csv} onChange={(e) => setCsv(e.target.value)} placeholder={'email\na@x.test\nb@x.test'} />
            </label>
            <div className="row">
              <label className="field inline">
                <span>repeat</span>
                <input type="number" min={1} value={repeat} disabled={!!csv.trim()} onChange={(e) => setRepeat(Math.max(1, Number(e.target.value)))} />
              </label>
              <label className="field inline">
                <span>parallel</span>
                <input type="number" min={1} value={concurrency} onChange={(e) => setConcurrency(Math.max(1, Number(e.target.value)))} />
              </label>
              <label className="check">
                <input type="checkbox" checked={headed} onChange={(e) => setHeaded(e.target.checked)} /> show browser
              </label>
            </div>
            <details className="task-options">
              <summary>Task options</summary>
              <div className="row">
                <label className="field inline" title="Keep starting jobs, cycling through the rows, until this many succeed">
                  <span>until ok</span>
                  <input type="number" min={1} value={untilOk} placeholder="each row once" onChange={(e) => setUntilOk(e.target.value)} />
                </label>
                <label className="field inline" title="Most jobs started in total">
                  <span>max attempts</span>
                  <input type="number" min={1} value={maxAttempts} onChange={(e) => setMaxAttempts(e.target.value)} />
                </label>
                <label className="field inline" title="Higher runs get free browsers first when browsers are limited">
                  <span>priority</span>
                  <input type="number" value={priority} placeholder="0" onChange={(e) => setPriority(e.target.value)} />
                </label>
              </div>
              <div className="row">
                <label className="field inline" title="Start a job only with this much free memory">
                  <span>min free RAM, MB</span>
                  <input type="number" min={1} value={minFreeMem} onChange={(e) => setMinFreeMem(e.target.value)} />
                </label>
                <label className="field inline" title="Start a job only while CPU use is below this">
                  <span>max CPU, %</span>
                  <input type="number" min={1} max={100} value={maxCpu} onChange={(e) => setMaxCpu(e.target.value)} />
                </label>
              </div>
            </details>
            {profiles.length > 0 && (
              <>
                <h4>Profiles (optional)</h4>
                <div className="chips">
                  {profiles.map((p) => (
                    <label key={p.id} className="check">
                      <input
                        type="checkbox"
                        checked={chosen.includes(p.id)}
                        onChange={(e) => setChosen(e.target.checked ? [...chosen, p.id] : chosen.filter((x) => x !== p.id))}
                      />
                      {p.id}
                    </label>
                  ))}
                </div>
              </>
            )}
            {error && <div className="error">{error}</div>}
            <div className="row end">
              <button onClick={onClose}>Cancel</button>
              <button className="primary" onClick={start}>
                Start
              </button>
            </div>
          </>
        ) : (
          <>
            <RunView run={run} onChange={setRun} />
            <div className="row end">
              {run.state === 'running' && <button onClick={() => api.cancelRun(run.id).then(setRun)}>Stop</button>}
              <button onClick={() => setRun(null)} disabled={run.state === 'running'}>
                Run again
              </button>
              <button className="primary" onClick={onClose}>
                Close
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
