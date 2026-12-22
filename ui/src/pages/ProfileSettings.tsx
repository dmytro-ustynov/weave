import { useEffect, useRef, useState } from 'react';
import Ajv, { type ValidateFunction } from 'ajv/dist/2020';
import { parse, stringify } from 'lossless-json';
import { retentionPatch } from './retention';
import type { RetentionRules } from '../types';
import { api } from '../api';
import type { FingerprintPreset, StorageOptions } from '../types';

type Fields = Record<string, unknown>;
type Props = {
  id: string;
  options: StorageOptions;
  presets: FingerprintPreset[];
  onSaved: () => void;
  onDismiss: () => void;
};

const pretty = (value: unknown) => stringify(value, null, 2) ?? '';
const groups = ['browser', 'fingerprint'];

// The patch groups browser and fingerprint settings by field. A missing
// optional setting is explicitly cleared. Keep arbitrary variables intact.
function changes(before: Fields, after: Fields, root = true): Fields {
  const patch: Fields = {};
  for (const key of new Set([...Object.keys(before), ...Object.keys(after)])) {
    if (root && key === 'data') {
      const diff = retentionPatch(before.data as RetentionRules, after.data as RetentionRules);
      if (Object.keys(diff).length) patch.data = diff;
    } else if (root && groups.includes(key)) {
      const diff = changes((before[key] ?? {}) as Fields, (after[key] ?? {}) as Fields, false);
      if (Object.keys(diff).length) patch[key] = diff;
    } else if (pretty(before[key]) !== pretty(after[key])) {
      patch[key] = after[key] ?? null;
    }
  }
  return patch;
}

const machine = [
  'userAgent', 'platform', 'uaPlatform', 'platformVersion', 'architecture',
  'locale', 'timezone', 'hardwareConcurrency', 'deviceMemory', 'noiseSeed',
  'screen.w', 'screen.h', 'screen.dpr', 'webgl.vendor', 'webgl.renderer',
];
const numeric = new Set(['hardwareConcurrency', 'deviceMemory', 'noiseSeed', 'w', 'h', 'dpr']);

function setting(doc: Fields, path: string) {
  return path.split('.').reduce<unknown>((obj, key) => (obj as Fields)?.[key], doc);
}

function readForm(form: HTMLFormElement): Fields {
  const result: Fields = {};
  const data = new FormData(form);
  const names = data.getAll('check-name').map(String);
  const urls = data.getAll('check-url').map(String);
  const targets = data.getAll('check-target').map(String);
  const checks = new Map<string, unknown>();
  names.forEach((name, i) => {
    if (!name.trim() || checks.has(name)) throw new Error('Give each sign-in check a unique name.');
    const url = urls[i];
    if (!/^https?:\/\//i.test(url)) throw new Error('Use an HTTP or HTTPS address for ' + name);
    const text = targets[i].trim();
    if (!text) throw new Error('Enter the expected element for ' + name);
    checks.set(name, { url, target: text.startsWith('{') || text.startsWith('"') ? parse(text) : text });
  });
  if (checks.size) result.signInChecks = Object.fromEntries(checks);
  for (const [path, raw] of data) {
    if (path.startsWith('check-')) continue;
    if (!raw || typeof raw !== 'string') continue;
    const parts = path.split('.');
    const key = parts.pop()!;
    let obj = result;
    for (const part of parts) obj = (obj[part] ??= {}) as Fields;
    if (['tags', 'variables', 'headless', 'siteIsolation'].includes(key) || numeric.has(key)) {
      try {
        obj[key] = parse(raw);
      } catch {
        throw new Error('Invalid JSON value in ' + path);
      }
    } else obj[key] = raw;
  }
  return result;
}

function CheckFields({ doc }: { doc: Fields }) {
  const [rows, setRows] = useState(() => Object.entries(doc.signInChecks ?? {}).map(([name, check], key) => ({
    key, name, url: check.url as string, target: stringify(check.target) ?? '',
  })));
  const next = useRef(rows.length);
  return <>
    <h3>Sign-in checks</h3>
    <p className="muted">Choose an element that appears only when signed in. All checks run after Close and save.</p>
    {rows.map(row => <div className="form-grid check-fields" key={row.key}>
      <label className="field"><span>Name</span><input name="check-name" defaultValue={row.name} placeholder="Account" /></label>
      <label className="field"><span>Page URL</span><input name="check-url" defaultValue={row.url} placeholder="https://example.org/account" /></label>
      <label className="field"><span>Expected element (CSS or Weave target JSON)</span>
        <input name="check-target" defaultValue={row.target} placeholder="#account-menu" /></label>
      <button type="button" onClick={() => setRows(rows.filter(r => r.key !== row.key))}>Remove check</button>
    </div>)}
    <button type="button" onClick={() => setRows([...rows, { key: next.current++, name: '', url: '', target: '' }])}>Add sign-in check</button>
  </>;
}

function SettingsForm({ doc, options, presets }: Pick<Props, 'options' | 'presets'> & { doc: Fields }) {
  const value = (path: string) => String(setting(doc, path) ?? '');
  const [mode, setMode] = useState(value('storage.mode'));
  const input = (path: string, label: string) => (
    <label className="field" key={path}><span>{label}</span>
      <input name={path} defaultValue={value(path)} readOnly={path === 'id'} />
    </label>
  );
  const toggle = (path: string, label: string, fallback: boolean) => (
    <label className="field"><span>{label}</span>
      <select name={path} defaultValue={value(path)}>
        {!value(path) && <option value="">Default ({fallback ? 'on' : 'off'})</option>}
        <option value="true">On</option><option value="false">Off</option>
      </select>
    </label>
  );
  return <>
    <div className="form-grid">
      {input('id', 'Profile ID')}
      <label className="field"><span>Tags (JSON array)</span><input name="tags" defaultValue={pretty(doc.tags)} placeholder='["shop"]' /></label>
      {input('proxy.url', 'Proxy URL')}
      {input('browser.version', 'Pinned browser version')}
      {input('browser.engine', 'Browser engine')}
      {input('browser.executable', 'Executable (admin)')}
      {toggle('browser.headless', 'Headless', true)}
      {toggle('siteIsolation', 'Site isolation (admin)', false)}
      <label className="field"><span>Login storage (admin)</span>
        <select name="storage.mode" value={mode} onChange={e => setMode(e.target.value)}>
          {!value('storage.mode') && <option value="">Legacy</option>}
          {(options.private || value('storage.mode') === 'private') && <option value="private">Private to this computer</option>}
          {(options.shareable || value('storage.mode') === 'shareable') && <option value="shareable">Shareable folder</option>}
        </select>
      </label>
      {mode === 'private' && (options.os === 'linux' || value('storage.keyring')) &&
        <label className="field"><span>Linux keyring (admin)</span>
          <select name="storage.keyring" defaultValue={value('storage.keyring')}>
            <option value="">Automatic</option>
            {['libsecret', 'kwallet5', 'kwallet6'].map(k => <option key={k}>{k}</option>)}
          </select>
        </label>}
    </div>
    <CheckFields doc={doc} />
    <h3>Fingerprint</h3>
    <p className="muted">Sites may notice changes. Switching presets replaces the machine settings and keeps locale and time zone.</p>
    <div className="form-grid">
      <label className="field"><span>Preset</span>
        <select name="fingerprint.preset" defaultValue={value('fingerprint.preset')}>
          <option value="">Real browser</option>
          {Array.from(new Set([...presets.map(p => p.name), value('fingerprint.preset')])).filter(Boolean).map(p => <option key={p}>{p}</option>)}
        </select>
      </label>
      {machine.map(k => input('fingerprint.' + k, k))}
    </div>
    <label className="field"><span>Variables (JSON object)</span>
      <textarea name="variables" rows={4} defaultValue={pretty(doc.variables)} placeholder="{}" />
    </label>
  </>;
}

export default function ProfileSettings({ id, options, presets, onSaved, onDismiss }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const form = useRef<HTMLFormElement>(null);
  const [editor, setEditor] = useState<{ original: Fields; validate: ValidateFunction }>();
  const [text, setText] = useState('');
  const [json, setJson] = useState(false);
  const [error, setError] = useState('');
  const [pending, setPending] = useState<Fields>();
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    const el = dialog.current!;
    el.showModal();
    let active = true;
    Promise.all([api.profileText(id), api.profileSchema()]).then(([source, schema]) => {
      if (!active) return;
      const original = parse(source) as Fields;
      const validate = new Ajv({ strict: false, validateFormats: false }).compile(schema);
      setEditor({ original, validate });
      setText(pretty(original));
    }).catch(e => setError(e.message));
    return () => { active = false; el.close(); };
  }, [id]);

  const save = async (patch: Fields) => {
    setBusy(true);
    try {
      await api.updateProfile(id, pretty(patch), 'storage' in patch, 'fingerprint' in patch);
      onSaved();
      onDismiss();
    } catch (e) {
      setError((e as Error).message);
      setPending(undefined);
    } finally {
      setBusy(false);
    }
  };

  const review = (switchTab: boolean) => {
    if (!editor) return;
    setError('');
    try {
      const doc = json ? parse(text) as Fields : readForm(form.current!);
      if (!json) {
        const source = parse(text) as Fields;
        if (source.data) doc.data = source.data;
      }
      // Ajv expects native numbers. Only use this copy for schema validation.
      if (!editor.validate(JSON.parse(pretty(doc)))) {
        const issue = editor.validate.errors![0];
        throw new Error((issue.instancePath || 'Profile') + ' ' + issue.message);
      }
      if (doc.id !== id) throw new Error('Profile ID is read-only.');
      if (switchTab) {
        setText(pretty(doc));
        setJson(!json);
        return;
      }
      const patch = changes(editor.original, doc);
      if ('storage' in patch || 'fingerprint' in patch) setPending(patch);
      else void save(patch);
    } catch (e) {
      setError((e as Error).message);
    }
  };

  return (
    <dialog ref={dialog} className="profile-wizard profile-settings" aria-labelledby="settings-title"
      onCancel={e => { e.preventDefault(); if (!busy) onDismiss(); }}>
      <h2 id="settings-title">Settings · {id}</h2>
      <p className="muted">Edit retention rules in Data or the JSON tab. Rules are saved only. Automatic clearing is inactive.</p>
      {editor && <fieldset disabled={busy || !!pending} hidden={!!pending}>
        <div className="settings-tabs">
          <button aria-pressed={!json} disabled={!json} onClick={() => review(true)}>Form</button>
          <button aria-pressed={json} disabled={json} onClick={() => review(true)}>JSON</button>
        </div>
        {json
          ? <textarea className="mono" aria-label="Profile JSON" rows={21} spellCheck={false} value={text} onChange={e => setText(e.target.value)} />
          : <form ref={form} onSubmit={e => e.preventDefault()}>
              <SettingsForm doc={parse(text) as Fields} options={options} presets={presets} />
            </form>}
      </fieldset>}
      {pending && <div role="alert">
        {'storage' in pending && <p>Chrome may lose access to existing logins. You may need to sign in again on every site. Anyone with a Shareable folder may use its signed-in accounts.</p>}
        {'fingerprint' in pending && <p>Sites may notice this fingerprint change. A different preset replaces the machine settings except locale and time zone.</p>}
      </div>}
      {error && <div className="error" role="alert">{error}</div>}
      <footer>
        <button disabled={busy} onClick={() => pending ? setPending(undefined) : onDismiss()}>{pending ? 'Back' : 'Cancel'}</button>
        <button className="primary" disabled={!editor || busy} onClick={() => pending ? save(pending) : review(false)}>
          {busy ? 'Saving…' : pending ? 'Confirm changes' : 'Save changes'}
        </button>
      </footer>
    </dialog>
  );
}
