import { useEffect, useRef, useState } from 'react';
import { api, eventsUrl } from '../api';
import type { RunRecord, SystemInfo } from '../types';
import { RunTime, RunView } from './RunView';

/** Label for a run in the list: live counters while it runs. */
export function runPill(r: RunRecord): { text: string; cls: string } {
  if (r.state === 'running') {
    const s = r.stats;
    const done = s ? s.ok + s.failed : r.jobsDone;
    const total = r.untilOk ? `${s?.ok ?? 0}/${r.untilOk} ok` : `${done}/${r.jobsTotal}`;
    const tag = r.paused ? 'paused' : r.stopping ? 'stopping' : `${s?.running ?? 0} running`;
    return { text: `${total} · ${tag}`, cls: r.paused ? 'warn' : '' };
  }
  if (r.summary) return { text: `${r.summary.ok}/${r.summary.jobs} ok`, cls: r.summary.failed ? 'bad' : 'good' };
  return { text: r.state, cls: r.state === 'cancelled' ? 'bad' : '' };
}

/** Free memory, CPU and the browser limit shared by every run. */
function SystemBar() {
  const [sys, setSys] = useState<SystemInfo | null>(null);
  const [limit, setLimit] = useState('');
  useEffect(() => {
    const load = () =>
      api.system().then((s) => {
        setSys(s);
        setLimit((cur) => (document.activeElement?.id === 'max-browsers' ? cur : s.maxBrowsers ? String(s.maxBrowsers) : ''));
      }, () => {});
    load();
    const t = window.setInterval(load, 2000);
    return () => window.clearInterval(t);
  }, []);
  if (!sys) return null;
  const save = () => {
    const n = Number(limit);
    api.setMaxBrowsers(limit.trim() && n > 0 ? n : null).then(setSys, () => {});
  };
  return (
    <div className="system-bar">
      {sys.load && (
        <>
          <span title="Free memory">RAM {(sys.load.freeMemMb / 1024).toFixed(1)} / {(sys.load.totalMemMb / 1024).toFixed(1)} GB free</span>
          <span title="CPU use">CPU {sys.load.cpuPercent.toFixed(0)}%</span>
        </>
      )}
      <label title="Most browsers open at once across all runs; empty for no limit">
        browsers {sys.browsersInUse} /
        <input
          id="max-browsers"
          type="number"
          min={1}
          placeholder="∞"
          value={limit}
          onChange={(e) => setLimit(e.target.value)}
          onBlur={save}
          onKeyDown={(e) => e.key === 'Enter' && save()}
        />
      </label>
    </div>
  );
}

export function RunsPage() {
  const [runs, setRuns] = useState<RunRecord[]>([]);
  const [open, setOpen] = useState<RunRecord | null>(null);
  const openId = useRef<string | null>(null);
  openId.current = open?.id ?? null;

  useEffect(() => {
    const load = () => api.listRuns().then(setRuns, () => {});
    load();
    // Live updates; a slow poll covers a dropped connection.
    const es = new EventSource(eventsUrl('steps=false'));
    es.addEventListener('run', (m) => {
      const run = JSON.parse((m as MessageEvent).data).run as RunRecord;
      setRuns((rs) => {
        const i = rs.findIndex((r) => r.id === run.id);
        if (i < 0) return [run, ...rs];
        const copy = rs.slice();
        copy[i] = run;
        return copy;
      });
      if (openId.current === run.id) {
        // Finished: fetch the per-job results; running: take the counters.
        if (run.state === 'running') setOpen((o) => (o && o.id === run.id ? { ...o, ...run } : o));
        else api.getRun(run.id).then(setOpen, () => {});
      }
    });
    const t = window.setInterval(load, 10000);
    return () => {
      es.close();
      window.clearInterval(t);
    };
  }, []);

  return (
    <div className="page split">
      <div className="list">
        <h2>Runs</h2>
        <SystemBar />
        {runs.length === 0 && <p className="muted">No runs yet.</p>}
        {runs.map((r) => {
          const pill = runPill(r);
          return (
            <button key={r.id} className={`list-item ${open?.id === r.id ? 'on' : ''}`} onClick={() => api.getRun(r.id).then(setOpen)}>
              <b>{r.scenario}</b>
              {r.schedule && <span className="muted" title="Started by a schedule">⏱ {r.schedule}</span>}
              <span className={`pill ${pill.cls}`}>{pill.text}</span>
              <RunTime r={r} />
            </button>
          );
        })}
      </div>
      <div className="detail">{open ? <RunView run={open} onChange={setOpen} /> : <p className="muted">Select a run.</p>}</div>
    </div>
  );
}
