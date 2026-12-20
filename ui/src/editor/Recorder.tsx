import { useEffect, useState } from 'react';
import { api } from '../api';
import type { Profile, Recorded } from '../types';

/** Asks where to start recording, then opens a visible browser. */
export function RecordDialog({
  profiles,
  onStarted,
  onClose,
}: {
  profiles: Profile[];
  onStarted: (sessionId: string) => void;
  onClose: () => void;
}) {
  const [url, setUrl] = useState('https://');
  const [profile, setProfile] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  const start = async () => {
    setBusy(true);
    setError('');
    let id: string | undefined;
    try {
      id = (await api.openSession({ headed: true, profile: profile || undefined })).id;
      await api.recordStart(id);
      const r = await api.sessionStep(id, { type: 'browser.navigate', params: { url } });
      if (!r.ok) throw new Error(r.error ?? 'could not open the page');
      onStarted(id);
    } catch (e) {
      if (id) await api.closeSession(id).catch(() => undefined);
      setError((e as Error).message);
      setBusy(false);
    }
  };

  return (
    <div className="modal-back" onClick={onClose}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <h3>Record steps</h3>
        <p className="muted">
          A browser window opens. Click and type there as usual; each action becomes a step. Passwords are not recorded: they become an
          input of the scenario.
        </p>
        <label className="field">
          <span>start page</span>
          <input value={url} onChange={(e) => setUrl(e.target.value)} autoFocus />
        </label>
        <label className="field">
          <span>profile</span>
          <select value={profile} onChange={(e) => setProfile(e.target.value)}>
            <option value="">none (fresh browser)</option>
            {profiles.map((p) => (
              <option key={p.id}>{p.id}</option>
            ))}
          </select>
        </label>
        {error && <div className="error">{error}</div>}
        <div className="row">
          <button className="primary" onClick={start} disabled={busy || !/^(https?|file):\/\/./.test(url)}>
            {busy ? 'Opening…' : 'Start recording'}
          </button>
          <button onClick={onClose}>Cancel</button>
        </div>
      </div>
    </div>
  );
}

/** Floating bar shown while recording; polls the step count. */
export function RecordingBar({ sessionId, onDone }: { sessionId: string; onDone: (r: Recorded | null) => void }) {
  const [count, setCount] = useState(0);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    const t = window.setInterval(() => {
      api.recordPeek(sessionId).then((r) => setCount(r.steps.length), () => undefined);
    }, 1000);
    return () => window.clearInterval(t);
  }, [sessionId]);

  const finish = async (keep: boolean) => {
    setBusy(true);
    let rec: Recorded | null = null;
    try {
      rec = await api.recordStop(sessionId);
    } finally {
      await api.closeSession(sessionId).catch(() => undefined);
      onDone(keep ? rec : null);
    }
  };

  return (
    <div className="recording-bar">
      <span className="dot" />
      <span>
        Recording: <b>{count}</b> step{count === 1 ? '' : 's'}
      </span>
      <button className="primary" disabled={busy} onClick={() => finish(true)}>
        Stop and add steps
      </button>
      <button disabled={busy} onClick={() => finish(false)}>
        Discard
      </button>
    </div>
  );
}
