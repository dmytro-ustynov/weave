import { useEffect, useRef, useState } from 'react';
import { ProfileCleanup } from './ProfileCleanup';
import { api } from '../api';
import { protects, retentionCategories, retentionPatch } from './retention';
import type { Profile, ProfileReport, RetentionRules, SiteData } from '../types';

const categories = {
  cookies: 'Cookies', storage: 'Site storage', cache: 'Cache',
  history: 'History', logins: 'Saved logins and autofill', settings: 'Permissions and settings',
};

function bytes(size: number) {
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
  let i = 0;
  while (size >= 1024 && i < units.length - 1) { size /= 1024; i++; }
  return size.toLocaleString(undefined, { maximumFractionDigits: 1 }) + ' ' + units[i];
}

const when = (time: string) => new Date(time).toLocaleString();

function Cookies({ site }: { site: SiteData }) {
  if (!site.cookies.length) return <>0</>;
  return <details>
    <summary>{site.cookies.length}</summary>
    {site.earliestExpiry && <div className="muted">Expires from {when(site.earliestExpiry)}
      {site.latestExpiry && site.latestExpiry !== site.earliestExpiry && ' to ' + when(site.latestExpiry)}</div>}
    <ul>
      {site.cookies.map((cookie, i) => <li key={i}>
        <code>{cookie.name || '(unnamed)'}</code>
        {cookie.secure && ' · Secure'}{cookie.httpOnly && ' · HttpOnly'}
        {' · '}{cookie.expiresAt ? when(cookie.expiresAt) : 'Session'}
      </li>)}
    </ul>
  </details>;
}

type EditorProps = { profile: Profile; onSaved: (profile: Profile) => void };

function Report({ data, profile, onSaved, refresh }: EditorProps & { data: ProfileReport; refresh: () => void }) {
  const [cleanup, setCleanup] = useState<string>();
  const [rules, setRules] = useState<RetentionRules>(profile.data ?? {});
  const [hostname, setHostname] = useState('');
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState('');
  const sitesToKeep = rules.keepSites ?? [];
  const patch = retentionPatch(profile.data, rules);
  const changed = Object.keys(patch).length > 0;
  const change = (next: RetentionRules) => {
    setRules(next);
    setMessage('');
  };
  const addSite = (host: string) => {
    const name = host.trim().toLowerCase().replace(/\.$/, '');
    if (!name) return;
    if (!sitesToKeep.includes(name)) change({ ...rules, keepSites: [...sitesToKeep, name] });
    setHostname('');
  };
  const save = async () => {
    setSaving(true);
    setMessage('');
    try {
      const updated = await api.updateProfile(profile.id, JSON.stringify({ data: patch }), false, false);
      setRules(updated.data ?? {});
      onSaved(updated);
      setMessage('Rules saved. Automatic clearing is inactive.');
    } catch (e) {
      setMessage((e as Error).message);
    } finally {
      setSaving(false);
    }
  };
  const [filter, setFilter] = useState('');
  const sites = Object.entries(data.sites).sort(([a, x], [b, y]) => y.visits - x.visits || a.localeCompare(b));
  const visible = sites.filter(([domain]) => domain.includes(filter.trim().toLowerCase()));
  const shared = data.categoryBytes.storage - sites.reduce((sum, [, site]) => sum + site.storageBytes, 0);
  return <>
    {data.warnings.map(warning => <p key={warning} role="alert">{warning}</p>)}
    <p>{bytes(data.totalBytes)} across six categories · {data.cookieCount} cookies · {data.visits} web visits</p>
    <dl className="category-sizes">
      {(Object.keys(categories) as (keyof typeof categories)[]).map(key =>
        <div key={key}>
          <dt>{categories[key]}</dt>
          <dd title={data.categoryBytes[key].toLocaleString() + ' bytes'}>{bytes(data.categoryBytes[key])}</dd>
          {key === 'logins' && <small>{data.savedLogins ?? 'Unknown'} logins · {data.autofill ?? 'Unknown'} autofill entries</small>}
        </div>)}
    </dl>
    <fieldset className="retention" disabled={saving}>
      <legend>After-run rules · inactive</legend>
      <p>Weave saves these preferences only. Nothing is cleared after a run.</p>
      <div className="retention-options">
        {retentionCategories.map(key => <label className="field" key={key}>
          <span>{categories[key]}</span>
          <select value={rules.afterRun?.[key] ?? 'keep'} onChange={e =>
            change({ ...rules, afterRun: { ...rules.afterRun, [key]: e.target.value } })}>
            <option value="keep">Keep</option>
            <option value="clear">Clear after run</option>
          </select>
        </label>)}
      </div>
      <p>Keep a hostname and its subdomains. Select a whole domain below or enter a specific host.</p>
      <form onSubmit={e => { e.preventDefault(); addSite(hostname); }}>
        <input aria-label="Hostname to keep" placeholder="accounts.example.org" value={hostname} onChange={e => setHostname(e.target.value)} />
        <button disabled={!hostname.trim()}>Add host</button>
      </form>
      <div className="retention-hosts">
        {sitesToKeep.map(site => <button key={site} aria-label={'Remove ' + site}
          onClick={() => change({ ...rules, keepSites: sitesToKeep.filter(s => s !== site) })}>{site} ×</button>)}
      </div>
      <p className="muted">Cache and history require write access. Cookies, site storage and protected hosts require profileAdmin.</p>
      <button className="primary" disabled={!changed || !!hostname.trim()} onClick={save}>{saving ? 'Saving…' : 'Save rules'}</button>
      <span role="status">{message || (hostname.trim() ? ' Add the host or clear the input before saving.' : changed ? ' Unsaved changes' : '')}</span>
    </fieldset>
    <button disabled={changed || saving || !!hostname.trim()} onClick={() => setCleanup('')}>Clean profile data…</button>
    {(changed || !!hostname.trim()) && <span className="muted"> Save your rules before cleaning.</span>}
    {cleanup !== undefined && <ProfileCleanup profile={profile} site={cleanup} onClose={ran => {
      setCleanup(undefined);
      if (ran) refresh();
    }} />}
    <h3>Sites ({sites.length})</h3>
    <p className="muted">Subdomains are grouped together. Storage per site includes identifiable folders only.
      {' '}{bytes(shared)} of shared or unidentified storage is included in the category total.</p>
    <input type="search" aria-label="Filter domains" placeholder="Filter domains" value={filter} onChange={e => setFilter(e.target.value)} />
    <table className="grid">
      <thead><tr><th>Domain</th><th>Cookies</th><th>Storage</th><th>Visits</th><th>Last visit</th><th>Sign-in checks</th></tr></thead>
      <tbody>
        {visible.map(([domain, site]) => <tr key={domain}>
          <td>{domain}<br />
            <button disabled={saving || protects(domain, sitesToKeep)} onClick={() => addSite(domain)}>
              {protects(domain, sitesToKeep) ? 'In keep list' : 'Keep domain'}
            </button>
            <button disabled={changed || saving || !!hostname.trim()} onClick={() => setCleanup(domain)}>Clean site…</button>
          </td>
          <td><Cookies site={site} /></td>
          <td>{bytes(site.storageBytes)}</td>
          <td>{site.visits}</td>
          <td>{site.lastVisit ? when(site.lastVisit) : '—'}</td>
          <td>{!Object.keys(site.checks).length && '—'}
            {Object.entries(site.checks).map(([name, result]) => <div key={name}>
              <b>{name}</b> · {!result ? 'Not checked' : result.signedIn === null ? 'Check failed' : result.signedIn ? 'Signed in' : 'Sign-in not confirmed'}
              {result && <div className="muted">{when(result.checkedAt)}</div>}
            </div>)}
          </td>
        </tr>)}
        {!visible.length && <tr><td colSpan={6}>{sites.length ? 'No matching domains.' : 'No sites found.'}</td></tr>}
      </tbody>
    </table>
  </>;
}

export function ProfileData({ profile, onSaved, onDismiss }: EditorProps & { onDismiss: () => void }) {
  const { id } = profile;
  const dialog = useRef<HTMLDialogElement>(null);
  const [data, setData] = useState<ProfileReport>();
  const [error, setError] = useState('');
  // Reuse a pending request across Strict Mode effect replays. A second
  // simultaneous inspection would conflict with this profile's own lock.
  const pending = useRef<Promise<ProfileReport> | null>(null);
  useEffect(() => {
    const el = dialog.current!;
    el.showModal();
    pending.current ??= api.inspectProfile(id);
    pending.current.then(setData, e => setError(e.message));
    return () => el.close();
  }, [id]);

  const refresh = () => {
    setData(undefined);
    api.inspectProfile(id).then(setData, e => setError(e.message));
    api.listProfiles().then(rows => {
      const updated = rows.find(row => row.id === id);
      if (updated) onSaved(updated);
    }, e => setError(e.message));
  };

  return <dialog className="profile-wizard profile-data" ref={dialog} aria-labelledby="data-heading" onCancel={onDismiss}>
    <header>
      <h2 id="data-heading">Data · {id}</h2>
      <button onClick={onDismiss}>Close</button>
    </header>
    {error ? <div className="error" role="alert">{error}</div>
      : data ? <Report data={data} profile={profile} onSaved={onSaved} refresh={refresh} /> : <p role="status">Inspecting profile data…</p>}
  </dialog>;
}
