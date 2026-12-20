import { useEffect, useState } from 'react';
import { api } from '../api';
import type { Json, Profile, Schedule, ScheduleInfo, ScenarioSummary } from '../types';

const when = (s?: Schedule) => (s?.cron ? `cron ${s.cron}` : s?.everyMinutes ? `every ${s.everyMinutes} min` : '—');
const time = (t?: string) => (t ? new Date(t).toLocaleString() : '—');

const blank = { name: '', scenario: '', mode: 'every', cron: '0 9 * * 1-5', every: '60', inputs: '{}', tag: '', concurrency: '2', csv: '', webhook: '', onlyFailed: 'no' };

/** Timed runs: one JSON file per schedule in the schedules folder. */
export function SchedulesPage({ scenarios }: { scenarios: ScenarioSummary[] }) {
  const [list, setList] = useState<ScheduleInfo[]>([]);
  const [profiles, setProfiles] = useState<Profile[]>([]);
  const [form, setForm] = useState({ ...blank, scenario: scenarios[0]?.name ?? '' });
  const [error, setError] = useState('');
  const [status, setStatus] = useState('');

  const load = () => api.listSchedules().then(setList, (e) => setError(e.message));
  useEffect(() => {
    load();
    api.listProfiles().then(setProfiles, () => setProfiles([]));
    const t = window.setInterval(load, 5000);
    return () => window.clearInterval(t);
  }, []);

  const tags = Array.from(new Set(profiles.flatMap((p) => p.tags ?? [])));

  const save = async () => {
    setError('');
    let inputs: Record<string, Json>;
    try {
      inputs = JSON.parse(form.inputs || '{}');
    } catch {
      setError('Inputs must be JSON, e.g. {"url": "https://…"}');
      return;
    }
    const s: Schedule = {
      enabled: true,
      ...(form.mode === 'cron' ? { cron: form.cron.trim() } : { everyMinutes: Number(form.every) }),
      run: {
        scenario: form.scenario,
        inputs,
        tag: form.tag || undefined,
        concurrency: Number(form.concurrency) || undefined,
        webhook: form.webhook.trim()
          ? form.onlyFailed === 'yes'
            ? { url: form.webhook.trim(), onlyFailed: true }
            : form.webhook.trim()
          : undefined,
      },
      jobsCsv: form.csv.trim() || undefined,
    };
    try {
      const r = await api.saveSchedule(form.name.trim(), s);
      setStatus(`Saved. Next runs: ${r.nextRuns.map((t) => new Date(t).toLocaleString()).join(', ')}`);
      setForm({ ...blank, scenario: form.scenario });
      load();
    } catch (e) {
      setError((e as Error).message);
    }
  };

  const toggle = async (i: ScheduleInfo) => {
    if (!i.schedule) return;
    await api.saveSchedule(i.name, { ...i.schedule, enabled: !(i.schedule.enabled ?? true) }).catch((e) => setError(e.message));
    load();
  };

  const runNow = async (name: string) => {
    try {
      const r = await api.runSchedule(name);
      setStatus(`Started ${r.id}; see Runs.`);
      load();
    } catch (e) {
      setError((e as Error).message);
    }
  };

  const remove = async (name: string) => {
    if (!window.confirm(`Delete the schedule ${name}?`)) return;
    await api.deleteSchedule(name).catch((e) => setError(e.message));
    load();
  };

  const set = (k: keyof typeof blank) => (e: { target: { value: string } }) => setForm({ ...form, [k]: e.target.value });

  return (
    <div className="page">
      <h2>Schedules</h2>
      <p className="muted">
        Runs that start by themselves while the app (or <code>weave serve</code>) is running. Each schedule is a small JSON file you can
        share or keep in git. Times are this computer's local time.
      </p>
      <table className="grid">
        <thead>
          <tr>
            <th>name</th>
            <th>scenario</th>
            <th>when</th>
            <th>next run</th>
            <th>last run</th>
            <th>runs</th>
            <th />
          </tr>
        </thead>
        <tbody>
          {list.map((i) => (
            <tr key={i.name} className={i.schedule?.enabled === false ? 'muted' : ''}>
              <td>
                <b>{i.name}</b>
                {i.error && <div className="error small">{i.error}</div>}
                {i.lastError && <div className="error small">{i.lastError}</div>}
              </td>
              <td>{i.schedule?.run.scenario ?? '—'}</td>
              <td className="mono">{when(i.schedule)}</td>
              <td>{i.schedule?.enabled === false ? 'paused' : time(i.nextRun)}</td>
              <td>{time(i.lastRun)}</td>
              <td>{i.runs}</td>
              <td className="row">
                <button onClick={() => runNow(i.name)} disabled={!i.schedule}>
                  Run now
                </button>
                <button onClick={() => toggle(i)} disabled={!i.schedule}>
                  {i.schedule?.enabled === false ? 'Resume' : 'Pause'}
                </button>
                <button className="danger" onClick={() => remove(i.name)}>
                  Delete
                </button>
              </td>
            </tr>
          ))}
          {list.length === 0 && (
            <tr>
              <td colSpan={7} className="muted">
                No schedules yet.
              </td>
            </tr>
          )}
        </tbody>
      </table>
      <h3>New schedule</h3>
      <div className="form-grid">
        <label className="field">
          <span>name *</span>
          <input value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value.replace(/[^a-zA-Z0-9._-]/g, '-') })} placeholder="morning-check" />
        </label>
        <label className="field">
          <span>scenario *</span>
          <select value={form.scenario} onChange={set('scenario')}>
            {scenarios.map((s) => (
              <option key={s.name} value={s.name}>
                {s.title ?? s.name}
              </option>
            ))}
          </select>
        </label>
        <label className="field">
          <span>repeat</span>
          <select value={form.mode} onChange={set('mode')}>
            <option value="every">every N minutes</option>
            <option value="cron">cron expression</option>
          </select>
        </label>
        {form.mode === 'every' ? (
          <label className="field">
            <span>minutes</span>
            <input type="number" min={1} value={form.every} onChange={set('every')} />
          </label>
        ) : (
          <label className="field">
            <span>cron (min hour day month weekday)</span>
            <input className="mono" value={form.cron} onChange={set('cron')} placeholder="0 9 * * 1-5" />
          </label>
        )}
        <label className="field">
          <span>profiles with tag</span>
          <select value={form.tag} onChange={set('tag')}>
            <option value="">none (fresh browsers)</option>
            {tags.map((t) => (
              <option key={t}>{t}</option>
            ))}
          </select>
        </label>
        <label className="field">
          <span>browsers at once</span>
          <input type="number" min={1} value={form.concurrency} onChange={set('concurrency')} />
        </label>
        <label className="field wide">
          <span>inputs (JSON)</span>
          <input className="mono" value={form.inputs} onChange={set('inputs')} />
        </label>
        <label className="field wide">
          <span>jobs CSV (optional; one job per row, read at every start)</span>
          <input value={form.csv} onChange={set('csv')} placeholder="/path/to/accounts.csv" />
        </label>
        <label className="field wide">
          <span>webhook (optional; gets the result as JSON when the run ends)</span>
          <input className="mono" value={form.webhook} onChange={set('webhook')} placeholder="https://hooks.example.com/weave" />
        </label>
        <label className="field">
          <span>call webhook</span>
          <select value={form.onlyFailed} onChange={set('onlyFailed')}>
            <option value="no">after every run</option>
            <option value="yes">only when a job failed</option>
          </select>
        </label>
      </div>
      {error && <div className="error">{error}</div>}
      {status && <div className="muted">{status}</div>}
      <button className="primary" disabled={!form.name.trim() || !form.scenario} onClick={save}>
        Save schedule
      </button>
    </div>
  );
}
