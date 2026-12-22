import { useEffect, useState } from 'react';
import { api } from '../api';
import type { Profile, SignInResults } from '../types';

function age(checkedAt: string, now: number) {
  const minutes = Math.floor((now - Date.parse(checkedAt)) / 60000);
  if (minutes < 1) return 'just now';
  if (minutes < 60) return minutes + ' min ago';
  if (minutes < 1440) return Math.floor(minutes / 60) + ' h ago';
  return new Date(checkedAt).toLocaleString();
}

export function SignInChecks({ profile }: { profile: Profile }) {
  const [results, setResults] = useState<SignInResults>({});
  const [running, setRunning] = useState('');
  const [error, setError] = useState('');
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!profile.signInChecks) return;
    let active = true;
    setResults({});
    setError('');
    api.signInResults(profile.id).then(
      data => { if (active) setResults(data); },
      e => { if (active) setError(e.message); },
    );
    const timer = setInterval(() => setNow(Date.now()), 60000);
    return () => { active = false; clearInterval(timer); };
  }, [profile]);

  const check = async (name: string) => {
    setRunning(name);
    setError('');
    try {
      const updated = await api.checkSignIn(profile.id, name);
      setResults(previous => ({ ...previous, ...updated }));
      setNow(Date.now());
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setRunning('');
    }
  };

  return <>
    {Object.keys(profile.signInChecks ?? {}).map(name => {
      const result = Object.hasOwn(results, name) ? results[name] : undefined;
      return <div key={name} className="sign-in-result">
        <b>{name}</b>
        <button disabled={!!running} onClick={() => check(name)}>{running === name ? 'Checking…' : 'Check sign-in'}</button>
        <div role="status" title={result && new Date(result.checkedAt).toLocaleString()}>
          {!result ? 'Not checked' : result.signedIn === null ? 'Check failed' : result.signedIn ? 'Signed in' : 'Sign-in not confirmed'}
          {result && ', checked ' + age(result.checkedAt, now)}
        </div>
      </div>;
    })}
    {error && <div className="error" role="alert">{error}</div>}
  </>;
}
