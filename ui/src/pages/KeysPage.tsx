import { useEffect, useState } from 'react';
import { api, withKey } from '../api';
import { ago } from '../ago';
import type { ApiKeyInfo, ApiScope } from '../types';

const SCOPES: { scope: ApiScope; help: string }[] = [
  { scope: 'read', help: 'see scenarios, runs, profiles, schedules and files' },
  { scope: 'run', help: 'start, pause and cancel runs; open browser sessions' },
  { scope: 'write', help: 'save and delete scenarios, schedules, profiles and files' },
  { scope: 'profileAdmin', help: 'manage protected sites, cookie and storage rules, and cleanup of sensitive profile data' },
  { scope: 'admin', help: 'everything, including keys, secrets and settings' },
];

/** API keys for programs and AI agents that use `weave serve` (REST and MCP). */
export function KeysPage() {
  const [keys, setKeys] = useState<ApiKeyInfo[]>([]);
  const [name, setName] = useState('');
  const [scopes, setScopes] = useState<ApiScope[]>(['read', 'run']);
  const [made, setMade] = useState<{ key: string; info: ApiKeyInfo } | null>(null);
  const [error, setError] = useState('');

  const load = () => api.listKeys().then(setKeys, (e) => setError(e.message));
  useEffect(() => {
    load();
  }, []);

  const create = async () => {
    setError('');
    try {
      setMade(await api.createKey(name.trim(), scopes));
      setName('');
      load();
    } catch (e) {
      setError((e as Error).message);
    }
  };

  const revoke = async (k: ApiKeyInfo) => {
    if (!window.confirm(`Revoke the key "${k.name}"? Programs using it stop working at once.`)) return;
    await api.revokeKey(k.id).catch((e) => setError(e.message));
    load();
  };

  const mcpUrl = `${location.origin}/mcp`;
  return (
    <div className="page">
      <h2>API keys</h2>
      <p className="muted">
        Keys let scripts and AI agents (Claude Desktop, Claude Code, other MCP clients) use Weave through <code>weave serve</code>: the REST API
        at <code>/api/v1</code> and MCP at <code>/mcp</code>. Each key only reaches what its scopes allow. Once any key exists, every call
        needs one.
      </p>
      {error && <div className="error">{error}</div>}
      {made && (
        <div className="key-made">
          <b>Key for {made.info.name}</b>. Copy it now: Weave keeps only a fingerprint of it and can't show it again.
          <div className="key-row">
            <code className="mono">{made.key}</code>
            <button onClick={() => navigator.clipboard?.writeText(made.key)}>Copy</button>
            <button onClick={() => setMade(null)}>Done</button>
          </div>
          <p className="small">
            MCP address: <code>{mcpUrl}</code>. Send the key as <code>Authorization: Bearer …</code>, or, for clients that only take a URL,
            as <code>{`${mcpUrl}?key=…`}</code>.
          </p>
        </div>
      )}
      <table className="grid">
        <thead>
          <tr>
            <th>name</th>
            <th>scopes</th>
            <th>made</th>
            <th>last used</th>
            <th />
          </tr>
        </thead>
        <tbody>
          {keys.map((k) => (
            <tr key={k.id}>
              <td>
                <b>{k.name}</b> <span className="muted mono small">{k.id}</span>
              </td>
              <td>{k.scopes.join(', ')}</td>
              <td title={new Date(k.created * 1000).toLocaleString()}>{ago(k.created)}</td>
              <td>{k.lastUsed ? ago(k.lastUsed) : <span className="muted">never</span>}</td>
              <td>
                <button className="danger" onClick={() => revoke(k)}>
                  Revoke
                </button>
              </td>
            </tr>
          ))}
          {keys.length === 0 && (
            <tr>
              <td colSpan={5} className="muted">
                No keys yet. Without keys, <code>weave serve</code> only answers this computer.
              </td>
            </tr>
          )}
        </tbody>
      </table>
      <h3>New key</h3>
      <label className="field" style={{ maxWidth: 320 }}>
        <span>name *</span>
        <input value={name} onChange={(e) => setName(e.target.value)} placeholder="claude-desktop" />
      </label>
      <div className="scope-list">
        {SCOPES.map(({ scope, help }) => (
          <label key={scope} className="check">
            <input
              type="checkbox"
              checked={scopes.includes(scope)}
              onChange={(e) => setScopes((s) => (e.target.checked ? [...s, scope] : s.filter((x) => x !== scope)))}
            />
            <b>{scope}</b> <span className="muted">{help}</span>
          </label>
        ))}
      </div>
      <button onClick={create} disabled={!name.trim() || scopes.length === 0}>
        Create key
      </button>
      <p className="muted small">
        For an agent that builds and runs scenarios, pick read, run and write. Keep admin for yourself. The full API is described at{' '}
        <a href={withKey('/api/v1/openapi.json')} target="_blank" rel="noreferrer">
          /api/v1/openapi.json
        </a>
        .
      </p>
    </div>
  );
}
