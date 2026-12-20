import { useEffect, useState } from 'react';
import { api } from '../api';
import type { BrowsersView, FingerprintPreset, Profile } from '../types';

const blank = { id: '', preset: 'mac-chrome', tags: '', locale: '', timezone: '', screen: '', userAgent: '', proxy: '', headed: false, version: '' };

export function ProfilesPage() {
  const [profiles, setProfiles] = useState<Profile[]>([]);
  const [form, setForm] = useState(blank);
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
    api.fingerprints().then(setPresets, () => setPresets([]));
  }, []);

  const create = async () => {
    setError('');
    const [w, h] = form.screen.split('x').map(Number);
    const p: Profile = {
      id: form.id.trim(),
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
      await api.createProfile(p);
      setForm(blank);
      load();
    } catch (e) {
      setError((e as Error).message);
    }
  };

  const set = (k: keyof typeof blank) => (e: { target: { value: string } }) => setForm({ ...form, [k]: e.target.value });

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
            <th>tags</th>
            <th>machine</th>
            <th>locale</th>
            <th>time zone</th>
            <th>screen</th>
            <th>proxy</th>
            <th>browser</th>
            <th>window</th>
          </tr>
        </thead>
        <tbody>
          {profiles.map((p) => (
            <tr key={p.id}>
              <td>
                <b>{p.id}</b>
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
            </tr>
          ))}
        </tbody>
      </table>
      <h3>New profile</h3>
      <div className="form-grid">
        <label className="field"><span>id *</span><input value={form.id} onChange={set('id')} placeholder="kyiv-01" /></label>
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
        <label className="field"><span>tags</span><input value={form.tags} onChange={set('tags')} placeholder="shop, warm" /></label>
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
      </div>
      {error && <div className="error">{error}</div>}
      <button className="primary" disabled={!form.id.trim()} onClick={create}>Create profile</button>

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
