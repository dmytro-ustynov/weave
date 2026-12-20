import { useEffect, useState } from 'react';
import { api } from './api';
import type { AppInfo, FileRoot } from './types';

let cached: Promise<AppInfo> | null = null;

/** Folders and mode of the running engine (fetched once). */
export function useAppInfo(): AppInfo | null {
  const [info, setInfo] = useState<AppInfo | null>(null);
  useEffect(() => {
    cached ??= api.appInfo();
    cached.then(setInfo, () => setInfo(null));
  }, []);
  return info;
}

/** Which browsable folder an absolute path is in, and the path inside it. */
export function locate(info: AppInfo | null, abs: string): { root: FileRoot; path: string } | null {
  if (!info) return null;
  const norm = (p: string) => p.replace(/\\/g, '/').replace(/\/+$/, '');
  const target = norm(abs);
  for (const [root, dir] of [['out', info.outDir], ['data', info.dataDir], ['scenarios', info.scenariosDir]] as const) {
    if (!dir) continue;
    const base = norm(dir);
    if (target === base) return { root, path: '' };
    if (target.startsWith(base + '/')) return { root, path: target.slice(base.length + 1) };
  }
  return null;
}
