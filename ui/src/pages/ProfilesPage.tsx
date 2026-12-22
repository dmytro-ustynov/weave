import { lazy, Suspense, useEffect, useState } from 'react';
import { api } from '../api';
import type { BrowsersView, FingerprintPreset, Profile, StorageOptions } from '../types';

import { ProfileData } from './ProfileData';
import { SignInChecks } from './SignInChecks';
import { ProfileWizard, StorageBadge } from './ProfileWizard';

const ProfileSettings = lazy(() => import('./ProfileSettings'));

export function ProfilesPage() {
  const [profiles, setProfiles] = useState<Profile[]>([]);
  const [options, setOptions] = useState<StorageOptions | null>(null);
  const [editing, setEditing] = useState(false);
  const [inspect, setInspect] = useState('');
  const inspected = profiles.find(p => p.id === inspect);
  const [settings, setSettings] = useState('');
  const [login, setLogin] = useState('');
  const [creating, setCreating] = useState(false);
  const [error, setError] = useState('');
  const [presets, setPresets] = useState<FingerprintPreset[]>([]);
  const [browsers, setBrowsers] = useState<BrowsersView | null>(null);
  const [wanted, setWanted] = useState('stable');

  const loadBrowsers = () => api.browsers().then(setBrowsers, () => setBrowsers(null));
  const downloading = browsers?.installs.some((i) => !i.finished) ?? false;
  useEffect(() => {
    loadBrowsers();
  }, []);
  // Poll while a download runs.
  useEffect(() => {
    if (!downloading) return;
    const t = setInterval(loadBrowsers, 1000);
    return () => clearInterval(t);
  }, [downloading]);

  const install = async () => {
    setError('');
    try {
      await api.installBrowser(wanted.trim());
      loadBrowsers();
    } catch (e) {
      setError((e as Error).message);
    }
  };
  const remove = async (v: string) => {
    if (profiles.some((p) => p.browser?.version === v || (p.browser?.version && v.startsWith(p.browser.version + '.')))) {
      setError(`Version ${v} is pinned by a profile; change that profile first.`);
      return;
    }
    try {
      await api.removeBrowser(v);
      loadBrowsers();
    } catch (e) {
      setError((e as Error).message);
    }
  };

  const load = () => api.listProfiles().then(setProfiles, (e) => setError(e.message));
  useEffect(() => {
    load();
    api.profileStorage().then(setOptions, (e) => setError(e.message));
    api.fingerprints().then(setPresets, () => setPresets([]));
  }, []);

  const changeIsolation = async (id: string, enabled: boolean) => {
    setEditing(true);
    setError('');
    try {
      const updated = await api.setSiteIsolation(id, enabled);
      setProfiles((rows) => rows.map((p) => p.id === id ? updated : p));
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setEditing(false);
    }
  };

  return (
    <div className="page">
      <h2>Profiles</h2>
      <p className="muted">
        Each profile keeps its own cookies and storage between runs, plus its fingerprint and proxy. A fingerprint preset picks a
        believable machine (screen, CPU, GPU, platform) once, and the profile keeps it.
      </p>
      <table className="grid">
        <thead>
          <tr>
            <th>id</th>
            <th>sign-in</th>
            <th>tags</th>
            <th>machine</th>
            <th>locale</th>
            <th>time zone</th>
            <th>screen</th>
            <th>proxy</th>
            <th>browser</th>
            <th>window</th>
            <th>login storage</th>
            <th>site isolation</th>
          </tr>
        </thead>
        <tbody>
          {profiles.map((p) => (
            <tr key={p.id}>
              <td>
                <b>{p.id}</b>
                <button className="link" disabled={editing || !options} onClick={() => setSettings(p.id)}>Settings</button>
                <button className="link" disabled={editing} onClick={() => setInspect(p.id)}>Data</button>
              </td>
              <td>
                <button disabled={!options} onClick={() => setLogin(p.id)}>Sign in</button>
                <SignInChecks profile={p} />
              </td>
              <td>{(p.tags ?? []).join(', ')}</td>
              <td title={p.fingerprint?.webgl?.renderer}>
                {p.fingerprint?.uaPlatform ?? '—'}
                {p.fingerprint?.hardwareConcurrency ? `, ${p.fingerprint.hardwareConcurrency} cores` : ''}
              </td>
              <td>{p.fingerprint?.locale ?? '—'}</td>
              <td>{p.fingerprint?.timezone ?? '—'}</td>
              <td>{p.fingerprint?.screen ? `${p.fingerprint.screen.w}×${p.fingerprint.screen.h}` : '—'}</td>
              <td className="mono">{p.proxy ? p.proxy.url.replace(/\/\/[^@]*@/, '//•••@') : '—'}</td>
              <td className="mono">{p.browser?.version ?? 'installed Chrome'}</td>
              <td>{p.browser?.headless === false ? 'shown' : 'headless'}</td>
              <td><StorageBadge storage={p.storage} os={options?.os} /></td>
              <td>
                <input type="checkbox" aria-label={`Site isolation for ${p.id}`} checked={p.siteIsolation ?? false}
                  disabled={editing} onChange={(e) => changeIsolation(p.id, e.target.checked)} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <p className="muted">Site isolation protects signed-in accounts. Turn it off only for trusted sites that need cross-site frame access. Changes require an idle profile and admin access.</p>
      {error && <div className="error">{error}</div>}
      <button className="primary" disabled={!options} onClick={() => setCreating(true)}>New profile</button>
      {inspected && <ProfileData profile={inspected} onDismiss={() => setInspect('')}
        onSaved={updated => setProfiles(rows => rows.map(p => p.id === updated.id ? updated : p))} />}
      {settings && options && (
        <Suspense fallback={<p>Loading settings…</p>}>
          <ProfileSettings id={settings} options={options} presets={presets}
            onSaved={load} onDismiss={() => setSettings('')} />
        </Suspense>
      )}
      {login && options && (
        <ProfileWizard existing={login} options={options} presets={presets} browsers={browsers}
          onCreated={load} onDismiss={() => { setLogin(''); load(); }} />
      )}
      {creating && options && (
        <ProfileWizard options={options} presets={presets} browsers={browsers}
          onCreated={load} onDismiss={() => setCreating(false)} />
      )}

      <h3>Pinned browsers</h3>
      <p className="muted">
        Fixed Chrome versions (Chrome for Testing) that profiles can use instead of your installed, auto-updating Chrome. Sites see
        them as regular Chrome. Old versions stand out and miss security fixes, so move profiles to a newer build every month or two.
        {browsers && <> Stored in <span className="mono">{browsers.dir}</span>.</>}
      </p>
      <table className="grid">
        <thead>
          <tr>
            <th>version</th>
            <th>used by</th>
            <th></th>
          </tr>
        </thead>
        <tbody>
          {browsers?.installed.map((b) => (
            <tr key={b.version}>
              <td className="mono">{b.version}</td>
              <td>
                {profiles
                  .filter((p) => p.browser?.version === b.version || b.version.startsWith((p.browser?.version ?? '-') + '.'))
                  .map((p) => p.id)
                  .join(', ') || '—'}
              </td>
              <td>
                <button onClick={() => remove(b.version)}>Remove</button>
              </td>
            </tr>
          ))}
          {browsers?.installs
            .filter((i) => !i.finished || i.error)
            .map((i) => (
              <tr key={i.requested}>
                <td className="mono">{i.version ?? i.requested}</td>
                <td colSpan={2}>
                  {i.error ? (
                    <span className="error small">{i.error}</span>
                  ) : (
                    <>
                      downloading {Math.round(i.doneBytes / 1048576)}
                      {i.totalBytes ? ` / ${Math.round(i.totalBytes / 1048576)}` : ''} MB
                    </>
                  )}
                </td>
              </tr>
            ))}
          {browsers && browsers.installed.length === 0 && !downloading && (
            <tr>
              <td colSpan={3} className="muted">No pinned browsers yet.</td>
            </tr>
          )}
        </tbody>
      </table>
      <div className="form-grid">
        <label className="field">
          <span>version</span>
          <input className="mono" value={wanted} onChange={(e) => setWanted(e.target.value)} placeholder="stable, beta, 131 or 131.0.6778.204" />
        </label>
      </div>
      <button onClick={install} disabled={!wanted.trim() || downloading}>
        Download
      </button>
    </div>
  );
}
