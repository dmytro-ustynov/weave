import { useEffect, useRef, useState } from 'react';
import { api, ApiError } from '../api';
import type { BrowsersView, FingerprintPreset, Profile, StorageOptions } from '../types';

const blank = { storage: '', siteIsolation: true, id: '', preset: 'mac-chrome', tags: '', locale: '', timezone: '', screen: '', userAgent: '', proxy: '', headed: false, version: '' };

const shareable = 'Anyone with this folder may use its signed-in accounts. Keep it like a password.';

function privateHint(os?: string) {
  switch (os) {
    case 'macos': return 'Chrome uses your macOS Keychain. You may see a Keychain prompt on first launch.';
    case 'linux': return 'Chrome uses your Linux desktop keyring. Keep it running and unlocked for future runs.';
    case 'windows': return 'Chrome uses your Windows account to protect logins. Shareable folders are unavailable on Windows.';
    default: return 'Chrome uses the local account’s credential storage.';
  }
}

export function StorageBadge({ storage, os }: { storage: Profile['storage']; os?: string }) {
  if (!storage) return <span className="badge" title="Created before storage settings. Existing browser settings apply.">Legacy</span>;
  const local = storage.mode === 'private';
  return (
    <span className="badge login-mode" title={local ? privateHint(os) : shareable}>
      {local ? 'Private to this computer' : 'Shareable folder'}
    </span>
  );
}

interface Props {
  existing?: string;
  options: StorageOptions;
  presets: FingerprintPreset[];
  browsers: BrowsersView | null;
  onCreated: () => void;
  onDismiss: () => void;
}

const steps = ['Basics', 'Machine and proxy', 'Where to keep logins', 'Sign in now?'];

export function ProfileWizard({ existing, options, presets, browsers, onCreated, onDismiss }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [step, setStep] = useState(existing ? 3 : 0);
  const [form, setForm] = useState({ ...blank, id: existing ?? '' });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [session, setSession] = useState('');

  useEffect(() => {
    const el = dialog.current!;
    el.showModal();
    return () => el.close();
  }, []);

  // A reload or navigation can otherwise leave this profile locked.
  useEffect(() => {
    if (!session) return;
    const release = () => void api.closeSessionOnExit(session);
    window.addEventListener('pagehide', release);
    return () => window.removeEventListener('pagehide', release);
  }, [session]);

  const mode = form.storage || (options.private ? 'private' : 'shareable');
  const create = async () => {
    setBusy(true);
    setError('');
    const [w, h] = form.screen.split('x').map(Number);
    const p: Profile = {
      id: form.id.trim(),
      storage: { mode: mode === 'private' ? 'private' : 'shareable' },
      siteIsolation: form.siteIsolation,
      tags: form.tags.split(',').map((t) => t.trim()).filter(Boolean),
      browser: { headless: !form.headed, version: form.version || undefined },
      fingerprint: {
        preset: form.preset || undefined,
        locale: form.locale || undefined,
        timezone: form.timezone || undefined,
        userAgent: form.userAgent || undefined,
        screen: w && h ? { w, h, dpr: 1 } : undefined,
      },
      proxy: form.proxy ? { url: form.proxy } : undefined,
    };
    try {
      const created = await api.createProfile(p);
      setForm({ ...blank, id: created.id });
      setStep(3);
      onCreated();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const set = (k: keyof typeof blank) => (e: { target: { value: string } }) => setForm({ ...form, [k]: e.target.value });

  const signIn = async () => {
    setBusy(true);
    setError('');
    try {
      const { id } = await api.openLogin(form.id);
      if (dialog.current) setSession(id);
      else await api.closeSession(id);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const finish = async () => {
    setBusy(true);
    setError('');
    try {
      await api.closeSession(session);
      onDismiss();
    } catch (e) {
      if (e instanceof ApiError && e.status === 404) onDismiss();
      else setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <dialog ref={dialog} className="profile-wizard" aria-labelledby="wizard-title"
      onCancel={(event) => {
        event.preventDefault();
        if (!busy && !session) onDismiss();
      }}>
      <div className="muted">{existing ?? `New profile · Step ${step + 1} of ${steps.length}`}</div>
      <h2 id="wizard-title" aria-live="polite">{session ? 'Done signing in?' : steps[step]}</h2>
      {step === 0 && <>
        <label className="field"><span>id *</span><input value={form.id} onChange={set('id')} placeholder="kyiv-01" /></label>
        <label className="field"><span>tags</span><input value={form.tags} onChange={set('tags')} placeholder="shop, warm" /></label>
      </>}
      {step === 1 && <div className="form-grid">
        <label className="field">
          <span>fingerprint</span>
          <select value={form.preset} onChange={set('preset')}>
            <option value="">real browser (no preset)</option>
            {presets.map((p) => (
              <option key={p.name} value={p.name} title={p.description}>
                {p.name}: {p.description}
              </option>
            ))}
          </select>
        </label>
        <label className="field"><span>locale</span><input value={form.locale} onChange={set('locale')} placeholder="uk-UA or auto-from-proxy" /></label>
        <label className="field"><span>time zone</span><input value={form.timezone} onChange={set('timezone')} placeholder="Europe/Kyiv or auto-from-proxy" /></label>
        <label className="field"><span>screen</span><input value={form.screen} onChange={set('screen')} placeholder={form.preset ? 'from preset' : '1440x900'} /></label>
        <label className="field">
          <span>browser</span>
          <select value={form.version} onChange={set('version')}>
            <option value="">installed Chrome (updates itself)</option>
            {browsers?.installed.map((b) => (
              <option key={b.version} value={b.version}>
                pinned {b.version}
              </option>
            ))}
          </select>
        </label>
        <label className="field"><span>proxy</span><input value={form.proxy} onChange={set('proxy')} placeholder="socks5://user:{{secret:proxy-pass}}@host:1080" /></label>
        <label className="field wide"><span>user agent</span><input value={form.userAgent} onChange={set('userAgent')} placeholder={form.preset ? 'from preset' : "leave empty to use the real browser's"} /></label>
        <label className="check"><input type="checkbox" checked={form.headed} onChange={(e) => setForm({ ...form, headed: e.target.checked })} /> show window by default</label>
        <label className="check"><input type="checkbox" checked={form.siteIsolation}
          onChange={(e) => setForm({ ...form, siteIsolation: e.target.checked })} /> site isolation</label>
      </div>}
      {step === 2 && <>
        <p>Choose how Chrome stores logins for <b>{form.id.trim()}</b> on the computer running Weave.</p>
        {options.warning && <p role="alert">{options.warning}</p>}
        {options.private && (
          <label className="storage-choice">
            <input type="radio" name="storage" value="private" checked={mode === 'private'} onChange={set('storage')} disabled={busy} />
            <span><b>Private to this computer</b><br />{privateHint(options.os)} Copying the folder alone may leave you signed out.</span>
          </label>
        )}
        {options.shareable && (
          <label className="storage-choice">
            <input type="radio" name="storage" value="shareable" checked={mode === 'shareable'} onChange={set('storage')} disabled={busy} />
            <span><b>Shareable folder</b><br />{shareable}</span>
          </label>
        )}
      </>}
      {step === 3 && (session
        ? <p role="status">Sign in to your sites in the Chrome window for <b>{form.id}</b>. Choose Close and save here to run all configured checks and release the profile.</p>
        : <p>{!existing && <>Created <b>{form.id}</b>. </>}Open a Chrome window on the computer running Weave to sign in manually. Other clients with run access can interact with this live session.</p>)}
      {error && <div role="alert" className="error">{error}</div>}
      <footer>
        {!session && <button disabled={busy} onClick={onDismiss}>{step === 3 && !existing ? 'Skip' : 'Cancel'}</button>}
        {step > 0 && step < 3 && <button disabled={busy} onClick={() => { setError(''); setStep(step - 1); }}>Back</button>}
        {step < 2 && <button className="primary" disabled={!form.id.trim()} onClick={() => setStep(step + 1)}>Next</button>}
        {step === 2 && <button className="primary" disabled={busy} onClick={create}>{busy ? 'Creating…' : 'Create profile'}</button>}
        {step === 3 && <button className="primary" disabled={busy} onClick={session ? finish : signIn}>
          {session ? (busy ? 'Closing and checking…' : 'Close and save') : (busy ? 'Opening…' : existing ? 'Open browser to sign in' : 'Sign in now')}
        </button>}
      </footer>
    </dialog>
  );
}
