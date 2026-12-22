import { useEffect, useState, type ReactNode } from 'react';
import { AUTH_EVENT, api, getApiKey, setApiKey } from './api';
import { Brand } from './Logo';

/**
 * Shows the app once the server lets this browser in. When `weave serve`
 * runs with API keys or a token, asks for one and keeps it in this browser.
 */
export function SignInGate({ children }: { children: ReactNode }) {
  const [state, setState] = useState<'checking' | 'in' | 'out'>('checking');
  const [key, setKey] = useState('');
  const [error, setError] = useState('');

  const check = async () => {
    const status = await api.health().catch(() => 0);
    // 0 = server not reachable: let the app show its own offline notice.
    setState(status === 401 ? 'out' : 'in');
    return status;
  };

  useEffect(() => {
    void check();
    const needed = () => setState('out');
    window.addEventListener(AUTH_EVENT, needed);
    return () => window.removeEventListener(AUTH_EVENT, needed);
  }, []);

  const submit = async () => {
    setError('');
    setApiKey(key.trim());
    if ((await check()) === 401) {
      setApiKey('');
      setError('Weave did not accept this key.');
    } else {
      setKey('');
    }
  };

  if (state === 'checking') return null;
  if (state === 'in') return <>{children}</>;
  return (
    <div className="signin">
      <form
        className="signin-box"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        <Brand />
        <p>This Weave server needs an API key.</p>
        <label className="field">
          <span>API key or token</span>
          <input type="password" autoFocus value={key} onChange={(e) => setKey(e.target.value)} placeholder="wv_…" />
        </label>
        {error && <div className="error">{error}</div>}
        {getApiKey() === '' && !error && (
          <p className="muted small">
            Make one on the computer running Weave with <code>weave key create my-browser --scopes admin</code>.
          </p>
        )}
        <button type="submit" disabled={!key.trim()}>
          Sign in
        </button>
      </form>
    </div>
  );
}
