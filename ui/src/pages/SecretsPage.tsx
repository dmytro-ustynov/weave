import { useEffect, useState } from 'react';
import { api } from '../api';

/** Names of stored secrets; values can be set or replaced but never read back. */
export function SecretsPage() {
  const [names, setNames] = useState<string[]>([]);
  const [name, setName] = useState('');
  const [value, setValue] = useState('');
  const [error, setError] = useState('');
  const [status, setStatus] = useState('');

  const load = () => api.listSecrets().then(setNames, (e) => setError(e.message));
  useEffect(() => {
    load();
  }, []);

  const save = async () => {
    setError('');
    try {
      await api.setSecret(name.trim(), value);
      setStatus(`Saved ${name.trim()}.`);
      setName('');
      setValue('');
      load();
    } catch (e) {
      setError((e as Error).message);
    }
  };

  const remove = async (n: string) => {
    if (!window.confirm(`Delete the secret ${n}?`)) return;
    await api.deleteSecret(n).catch((e) => setError(e.message));
    load();
  };

  return (
    <div className="page">
      <h2>Secrets</h2>
      <p className="muted">
        Passwords, API keys and proxy credentials. Scenarios and profiles refer to them as <code>{'{{secret:name}}'}</code>, so the
        files stay safe to share. Values are stored only on this computer and are hidden in run reports.
      </p>
      <table className="grid">
        <thead>
          <tr>
            <th>name</th>
            <th>use it as</th>
            <th />
          </tr>
        </thead>
        <tbody>
          {names.map((n) => (
            <tr key={n}>
              <td>
                <b>{n}</b>
              </td>
              <td className="mono">{`{{secret:${n}}}`}</td>
              <td>
                <button className="danger" onClick={() => remove(n)}>
                  Delete
                </button>
              </td>
            </tr>
          ))}
          {names.length === 0 && (
            <tr>
              <td colSpan={3} className="muted">
                No secrets yet.
              </td>
            </tr>
          )}
        </tbody>
      </table>
      <h3>Add or replace</h3>
      <div className="form-grid">
        <label className="field">
          <span>name *</span>
          <input value={name} onChange={(e) => setName(e.target.value.replace(/[^a-zA-Z0-9._-]/g, '-'))} placeholder="proxy-pass" />
        </label>
        <label className="field">
          <span>value *</span>
          <input type="password" autoComplete="new-password" value={value} onChange={(e) => setValue(e.target.value)} />
        </label>
      </div>
      {error && <div className="error">{error}</div>}
      {status && <div className="muted">{status}</div>}
      <button className="primary" disabled={!name.trim() || !value} onClick={save}>
        Save secret
      </button>
    </div>
  );
}
