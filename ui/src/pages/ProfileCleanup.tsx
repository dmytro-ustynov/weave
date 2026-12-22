import { useEffect, useRef, useState } from 'react';
import { api } from '../api';
import type { CleanCategory, CleanReport, Profile } from '../types';

const labels: Record<CleanCategory, string> = {
  cache: 'HTTP cache', history: 'History', cookies: 'Cookies', storage: 'Site storage',
  logins: 'Saved logins', autofill: 'Form suggestions and local addresses', permissions: 'Site permissions',
};
const keys = Object.keys(labels) as CleanCategory[];
const describe = (values: CleanCategory[]) => values.map(key => labels[key]).join(', ') || 'None';
const hosts = (value: string) => value.split(',').map(host => host.trim()).filter(Boolean);

interface Props {
  profile: Profile;
  site: string;
  onClose: (ran: boolean) => void;
}

export function ProfileCleanup({ profile, site, onClose }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [categories, select] = useState<CleanCategory[]>([]);
  const [only, setOnly] = useState(!!site);
  const [sites, setSites] = useState(site);
  const [except, setExcept] = useState('');
  const [override, setOverride] = useState(false);
  const [acknowledged, setAcknowledged] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [report, setReport] = useState<CleanReport>();
  const keep = profile.data?.keepSites ?? [];
  const done = !!report && !report.preview;

  useEffect(() => {
    const el = dialog.current!;
    el.showModal();
    return () => el.close();
  }, []);

  const submit = async () => {
    setBusy(true);
    setError('');
    try {
      // Repeat the original request. The server verifies the reviewed scope
      // under the profile lock, including any saved host protections.
      const result = await api.cleanProfile(profile.id, {
        categories,
        previewToken: report?.previewToken,
        sites: only ? hosts(sites) : [],
        exceptSites: hosts(except),
        overrideKeepSites: override,
        confirm: !!report,
        confirmOverride: !!report && acknowledged,
      });
      if (result.preview && !result.previewToken) throw new Error('This server cannot verify cleanup previews. Update Weave before clearing data.');
      setReport(result);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return <dialog ref={dialog} className="profile-wizard cleanup" aria-labelledby="cleanup-title"
    onCancel={e => { e.preventDefault(); if (!busy) onClose(done); }}>
    <h2 id="cleanup-title">{done ? 'Cleanup results' : report ? 'Review cleanup' : 'Clean data'} · {profile.id}</h2>
    {!report ? <fieldset disabled={busy}>
      <button className="link" onClick={() => select(keys)}>Select all categories</button>
      <div className="cleanup-options">
        {keys.map(key => <label key={key} className="check">
          <input type="checkbox" checked={categories.includes(key)}
            onChange={e => select(e.target.checked ? [...categories, key] : categories.filter(c => c !== key))} />
          {labels[key]}
        </label>)}
      </div>
      <p className="muted">Cache and history require write access. The other categories require profileAdmin.</p>
      <label className="field"><span>Sites</span>
        <select value={only ? 'only' : 'all'} onChange={e => setOnly(e.target.value === 'only')}>
          <option value="all">All sites except protected hosts</option>
          <option value="only">Only the hosts below and their subdomains</option>
        </select>
      </label>
      {only && <label className="field"><span>Hosts to clean, separated by commas</span>
        <input value={sites} onChange={e => setSites(e.target.value)} /></label>}
      <label className="field"><span>Extra hosts to protect this time, separated by commas</span>
        <input value={except} onChange={e => setExcept(e.target.value)} /></label>
      {!!keep.length && <>
        <p>Saved protections include {keep.join(', ')} and their subdomains.</p>
        <label className="check"><input type="checkbox" checked={override}
          onChange={e => setOverride(e.target.checked)} />Override saved protections this time (profileAdmin)</label>
      </>}
    </fieldset> : <>
      <p><b>{done ? 'Applied' : 'To clear'}</b> · {describe(done ? report.applied : report.categories)}</p>
      <p><b>Scope</b> · {report.sites.length ? report.sites.join(', ') + ' and their subdomains' : 'All sites'}</p>
      <p><b>Protected</b> · {report.protectedSites.length ? report.protectedSites.join(', ') + ' and their subdomains' : 'None'}</p>
      {!!report.skipped.length && <p><b>Skipped or incomplete</b> · {describe(report.skipped)}</p>}
      {report.warnings.map(w => <p role="status" key={w}>{w}</p>)}
      {!done && !!report.categories.length && <>
        <p>This cannot be undone. Clearing cookies or site storage may sign you out.</p>
        {override && <label className="check"><input type="checkbox" checked={acknowledged}
          onChange={e => setAcknowledged(e.target.checked)} />I also confirm clearing data for saved protected hosts, except any extra exclusions.</label>}
      </>}
    </>}
    {error && <p className="error" role="alert">{error}</p>}
    <footer>
      <button disabled={busy} onClick={() => onClose(done)}>{done ? 'Done' : 'Cancel'}</button>
      {report?.preview && <button disabled={busy} onClick={() => { setReport(undefined); setAcknowledged(false); setError(''); }}>Back</button>}
      {!report && <button className="primary" disabled={busy || !categories.length || (only && !hosts(sites).length) || (!!except.trim() && !hosts(except).length)}
        onClick={submit}>Preview cleanup</button>}
      {report?.preview && <button className="danger" disabled={busy || !report.categories.length || (override && !acknowledged)}
        onClick={submit}>{busy ? 'Clearing…' : 'Confirm and clear'}</button>}
    </footer>
  </dialog>;
}
