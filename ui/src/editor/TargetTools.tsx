import { createContext, useContext, useState } from 'react';
import { api } from '../api';
import type { Json, Profile, TargetTest } from '../types';

/** Pick and Test for target fields, provided by the editor. */
export interface TargetTools {
  /** Let the user click an element in the page browser; null if cancelled. */
  pick: () => Promise<Json | null>;
  /** Count what each fallback of a target matches in the page browser. */
  test: (target: Json) => Promise<TargetTest>;
}

export const TargetToolsContext = createContext<TargetTools | null>(null);

/** Params that hold a target. */
export const TARGET_PARAMS = new Set(['target', 'to', 'inputTarget']);

function show(t: Json): string {
  return typeof t === 'string' ? t : JSON.stringify(t);
}

/** The Pick / Test row under a target field. */
export function TargetActions({ value, onPicked }: { value: Json | undefined; onPicked: (t: Json) => void }) {
  const tools = useContext(TargetToolsContext);
  const [busy, setBusy] = useState<'' | 'pick' | 'test'>('');
  const [note, setNote] = useState<{ ok: boolean; text: string; details?: string[] } | null>(null);
  if (!tools) return null;

  const run = async (kind: 'pick' | 'test', f: () => Promise<void>) => {
    setBusy(kind);
    setNote(null);
    try {
      await f();
    } catch (e) {
      setNote({ ok: false, text: (e as Error).message });
    } finally {
      setBusy('');
    }
  };

  const describe = (r: TargetTest) => {
    const details = r.entries.map((e, i) => `${i === r.uses ? '→ ' : '   '}${show(e.target)}: ${e.matches < 0 ? 'invalid' : e.matches}`);
    if (!r.found) return { ok: false, text: 'Nothing matches on this page', details };
    const n = r.counts[r.uses ?? 0];
    const text = n === 1 ? 'Found, 1 match' : `Found, ${n} matches (the step uses the first, or "nth")`;
    return { ok: true, text, details: r.entries.length > 1 ? details : undefined };
  };

  return (
    <div className="target-tools">
      <div className="row">
        <button
          type="button"
          disabled={!!busy}
          title="Click an element in the page browser to get a target for it"
          onClick={() =>
            run('pick', async () => {
              const t = await tools.pick();
              if (t === null) return setNote({ ok: false, text: 'Picking cancelled' });
              onPicked(t);
              setNote(describe(await tools.test(t)));
            })
          }
        >
          {busy === 'pick' ? 'Click an element…' : 'Pick'}
        </button>
        <button
          type="button"
          disabled={!!busy || value === undefined || value === ''}
          title="Count what this target finds in the page browser and outline it there"
          onClick={() => run('test', async () => setNote(describe(await tools.test(value as Json))))}
        >
          {busy === 'test' ? 'Testing…' : 'Test'}
        </button>
      </div>
      {note && (
        <div className={note.ok ? 'target-note ok' : 'target-note bad'}>
          {note.text}
          {note.details && <pre>{note.details.join('\n')}</pre>}
        </div>
      )}
    </div>
  );
}

/** Asks which page to open for picking and testing targets. */
export function PageDialog({ url: initialUrl, profiles, onOpened, onClose }: {
  url: string;
  profiles: Profile[];
  onOpened: (sessionId: string) => void;
  onClose: () => void;
}) {
  const [url, setUrl] = useState(initialUrl);
  const [profile, setProfile] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  const open = async () => {
    setBusy(true);
    setError('');
    let id: string | undefined;
    try {
      id = (await api.openSession({ headed: true, profile: profile || undefined })).id;
      const r = await api.sessionStep(id, { type: 'browser.navigate', params: { url } });
      if (!r.ok) throw new Error(r.error ?? 'could not open the page');
      onOpened(id);
    } catch (e) {
      if (id) await api.closeSession(id).catch(() => undefined);
      setError((e as Error).message);
      setBusy(false);
    }
  };

  return (
    <div className="modal-back" onClick={onClose}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <h3>Open a page for targets</h3>
        <p className="muted">
          A browser window opens at this page. <b>Pick</b> lets you click an element there; <b>Test</b> outlines what a target finds. Log in or
          go to the right page first if you need to. The window stays open for more picks until you close it.
        </p>
        <label className="field">
          <span>page</span>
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
          <button className="primary" onClick={open} disabled={busy || !/^(https?|file):\/\/./.test(url)}>
            {busy ? 'Opening…' : 'Open browser'}
          </button>
          <button onClick={onClose}>Cancel</button>
        </div>
      </div>
    </div>
  );
}
