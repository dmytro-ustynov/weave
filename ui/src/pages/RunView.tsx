import { useContext, useEffect, useState } from 'react';
import { ago, exact, span, useTick } from '../ago';
import { api, previewUrl } from '../api';
import { locate, useAppInfo } from '../appInfo';
import { formatSize } from '../FileView';
import { OpenFileContext } from '../openFile';
import type { FileEntry, Json, JobPreview, RunRecord } from '../types';

/** String values anywhere in `v` that look like absolute file paths. */
function pathsIn(v: Json, out: Set<string> = new Set()): Set<string> {
  if (typeof v === 'string') {
    if (/^(\/|[A-Za-z]:\\)/.test(v) && v.length < 1024 && !v.includes('\n')) out.add(v);
  } else if (Array.isArray(v)) v.forEach((x) => pathsIn(x, out));
  else if (v && typeof v === 'object') Object.values(v).forEach((x) => pathsIn(x, out));
  return out;
}

/** The files a job wrote, and files its variables point at, as links that open in a tab. */
function JobFiles({ outDir, variables }: { outDir: string; variables: Json }) {
  const info = useAppInfo();
  const open = useContext(OpenFileContext);
  const [files, setFiles] = useState<FileEntry[] | null>(null);
  const here = locate(info, outDir);
  useEffect(() => {
    if (!here) return;
    api.listFiles(here.root, here.path).then(setFiles, () => setFiles([]));
  }, [here?.root, here?.path]); // eslint-disable-line react-hooks/exhaustive-deps
  const mentioned = [...pathsIn(variables)].map((p) => ({ abs: p, at: locate(info, p) })).filter((m) => m.at && m.at.path && !m.abs.startsWith(outDir + '/'));
  return (
    <div className="job-files">
      <h4>Files</h4>
      {(files ?? []).filter((f) => !f.dir).length === 0 && mentioned.length === 0 && <div className="muted small">No files.</div>}
      <div className="chips">
        {(files ?? [])
          .filter((f) => !f.dir)
          .map((f) => (
            <button key={f.path} className="chip" onClick={() => here && open(here.root, f.path)} title={f.path}>
              {f.name} <small>{formatSize(f.size)}</small>
            </button>
          ))}
        {mentioned.map((m) => (
          <button key={m.abs} className="chip" onClick={() => open(m.at!.root, m.at!.path)} title={m.abs}>
            {m.abs.split('/').pop()} <small>{m.at!.root}</small>
          </button>
        ))}
      </div>
      <div className="muted mono small">{outDir}</div>
    </div>
  );
}

/** Colour of a step's log line: red on failure, amber for `warn:` lines. */
export function logClass(e: { ok: boolean; log?: string }): string {
  if (!e.ok) return 'log-error';
  return e.log?.trimStart().toLowerCase().startsWith('warn:') ? 'log-warn' : 'log-info';
}

/** Pause, resume, stop and resize a running run. */
function TaskControls({ run, onChange }: { run: RunRecord; onChange?: (r: RunRecord) => void }) {
  const [busy, setBusy] = useState(false);
  const act = (f: () => Promise<RunRecord>) => {
    setBusy(true);
    f()
      .then((r) => onChange?.({ ...run, ...r }))
      .catch(() => {})
      .finally(() => setBusy(false));
  };
  const threads = run.threads ?? 1;
  const s = run.stats;
  return (
    <div className="task-controls">
      {s && (
        <span className="task-stats">
          <b>{s.running}</b> running · <b className="ok">{s.ok}</b> ok · <b className="bad">{s.failed}</b> failed · {s.started} started
          {run.untilOk ? ` · target ${run.untilOk} ok` : ''}
          {run.maxAttempts ? ` · at most ${run.maxAttempts}` : ''}
        </span>
      )}
      <span className="threads" title="Browsers at once">
        threads
        <button disabled={busy || threads <= 1} onClick={() => act(() => api.updateRun(run.id, { threads: threads - 1 }))}>
          −
        </button>
        <b>{threads}</b>
        <button disabled={busy} onClick={() => act(() => api.updateRun(run.id, { threads: threads + 1 }))}>
          +
        </button>
      </span>
      <label className="priority" title="Higher runs get free browsers first when browsers are limited">
        priority
        <input
          type="number"
          defaultValue={run.priority ?? 0}
          onBlur={(e) => act(() => api.updateRun(run.id, { priority: Number(e.target.value) || 0 }))}
        />
      </label>
      {run.paused ? (
        <button disabled={busy} onClick={() => act(() => api.resumeRun(run.id))}>
          ▶ Resume
        </button>
      ) : (
        <button disabled={busy || run.stopping} onClick={() => act(() => api.pauseRun(run.id))} title="Start no new jobs; running ones finish">
          ❚❚ Pause
        </button>
      )}
      <button disabled={busy || run.stopping} onClick={() => act(() => api.stopRun(run.id))} title="Start no new jobs and finish when the running ones are done">
        ■ Stop
      </button>
      <button className="danger" disabled={busy} onClick={() => act(() => api.cancelRun(run.id))} title="Close every browser of this run now">
        Cancel now
      </button>
    </div>
  );
}

/** Small live screenshots of the run's browsers, refreshed every second. */
function Previews({ run }: { run: RunRecord }) {
  const [jobs, setJobs] = useState<JobPreview[]>([]);
  useEffect(() => {
    let alive = true;
    const load = () =>
      api.runPreviews(run.id).then(
        (p) => {
          if (alive) setJobs(p);
        },
        () => {},
      );
    load();
    const t = window.setInterval(load, 1000);
    return () => {
      alive = false;
      window.clearInterval(t);
    };
  }, [run.id]);
  if (!jobs.length) return null;
  return (
    <div className="previews">
      {jobs.map((j) => (
        <figure key={j.job}>
          {j.atMs ? <img src={previewUrl(run.id, j.job, j.atMs)} alt={`job ${j.job}`} /> : <div className="preview-wait">starting…</div>}
          <figcaption>
            job {j.job}
            {j.step && <span className="muted"> · {j.step}</span>}
          </figcaption>
        </figure>
      ))}
    </div>
  );
}

/** "finished 20 sec ago" (or "started …" while it runs); the exact times on hover. */
export function RunTime({ r }: { r: RunRecord }) {
  useTick();
  const end = r.finishedAt ?? (r.summary ? r.startedAt + r.summary.ms / 1000 : undefined);
  const title = `Started ${exact(r.startedAt)}` + (end ? `\nFinished ${exact(end)} (took ${span(end - r.startedAt)})` : '');
  return (
    <span className="muted run-time" title={title}>
      {r.state === 'running' || !end ? `started ${ago(r.startedAt)}` : `${r.state === 'finished' ? 'finished' : r.state} ${ago(end)}`}
    </span>
  );
}

export function RunView({ run, onChange }: { run: RunRecord; onChange?: (r: RunRecord) => void }) {
  const running = run.state === 'running';
  return (
    <div className="run-view">
      <div className="run-head">
        <b>{run.scenario}</b>
        <span className={`pill ${run.state === 'running' ? '' : run.summary?.failed ? 'bad' : 'good'}`}>
          {running ? (run.paused ? 'paused' : run.stopping ? 'stopping' : 'running') : run.state}
          {run.summary && ` · ${run.summary.ok} ok, ${run.summary.failed} failed · ${(run.summary.ms / 1000).toFixed(1)} s`}
        </span>
        <RunTime r={run} />
        <span className="muted mono">{run.outDir}</span>
      </div>
      {running && run.stats && <TaskControls run={run} onChange={onChange} />}
      {running && <Previews run={run} />}
      {(run.results ?? []).map((r) => (
        <details key={r.index} className={`job ${r.status}`} open={(run.results ?? []).length === 1}>
          <summary>
            job {r.index}
            {r.profile && <span className="badge">{r.profile}</span>}
            <span className={`pill ${r.status === 'ok' ? 'good' : 'bad'}`}>{r.status}</span>
            <span>{r.message}</span>
            <span className="muted">{r.ms} ms</span>
          </summary>
          {r.report && (
            <div className="job-body">
              <table>
                <thead>
                  <tr>
                    <th>step</th>
                    <th>type</th>
                    <th>ms</th>
                    <th>result</th>
                  </tr>
                </thead>
                <tbody>
                  {r.report.events.map((e, i) => [
                    <tr key={i} className={e.ok ? '' : 'bad'}>
                      <td>{e.step}</td>
                      <td className="mono">{e.type}</td>
                      <td>{e.ms}</td>
                      <td>{e.ok ? 'ok' : e.error}</td>
                    </tr>,
                    e.log && (
                      <tr key={`${i}-log`} className={`log-row ${logClass(e)}`}>
                        <td />
                        <td colSpan={3} className="mono">
                          📝 {e.log}
                        </td>
                      </tr>
                    ),
                  ])}
                </tbody>
              </table>
              <h4>Variables</h4>
              <pre className="mono">{JSON.stringify(r.report.variables, null, 2)}</pre>
              <JobFiles outDir={r.out_dir} variables={r.report.variables as Json} />
            </div>
          )}
        </details>
      ))}
    </div>
  );
}
