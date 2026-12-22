import type { CleanSpec, CleanReport, ProfileReport, SignInResults, StorageOptions, ApiKeyInfo, ApiScope, AppInfo, Json, PickResult, TargetTest, FileEntry, FileRoot, ScenarioOverview, UiState, BrowserInstall, BrowsersView, Schedule, ScheduleInfo, DebugView, FingerprintPreset, Issue, JobPreview, Profile, Recorded, RunRecord, SystemInfo, Scenario, ScenarioSummary, Step, StepType } from './types';

/** Base URL of the Weave API. Same origin when served by `weave serve` or the desktop app. */
const BASE = '/api/v1';

export class ApiError extends Error {
  constructor(message: string, public status: number, public issues?: Issue[]) {
    super(message);
  }
}

const KEY_STORE = 'weave.apiKey';

/** The API key this browser signs in with, when `weave serve` asks for one. */
export const getApiKey = () => localStorage.getItem(KEY_STORE) ?? '';
export const setApiKey = (key: string) => (key ? localStorage.setItem(KEY_STORE, key) : localStorage.removeItem(KEY_STORE));

/** Fired when the server refuses this browser's key (or the lack of one). */
export const AUTH_EVENT = 'weave-auth-needed';

function authHeaders(): Record<string, string> {
  const k = getApiKey();
  return k ? { authorization: `Bearer ${k}` } : {};
}

/** Adds the key to a URL that the browser loads by itself (pictures, live events, downloads). */
export const withKey = (url: string) => {
  const k = getApiKey();
  return k ? `${url}${url.includes('?') ? '&' : '?'}key=${encodeURIComponent(k)}` : url;
};

/** fetch with the key; a 401 asks the app to show the sign-in screen. */
async function authFetch(url: string, init: RequestInit = {}) {
  const res = await fetch(url, { ...init, headers: { ...authHeaders(), ...(init.headers as Record<string, string>) } });
  if (res.status === 401) window.dispatchEvent(new Event(AUTH_EVENT));
  return res;
}

async function call<T>(method: string, path: string, body?: unknown): Promise<T> {
  const res = await authFetch(BASE + path, {
    method,
    headers: body === undefined ? {} : { 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (res.status === 204) return undefined as T;
  const data = await res.json().catch(() => ({}));
  if (!res.ok) throw new ApiError(data.error ?? res.statusText, res.status, data.issues);
  return data as T;
}

/** Latest small screenshot of a running job; `t` busts the cache. */
export const previewUrl = (run: string, job: number, t: number) => withKey(`${BASE}/runs/${run}/jobs/${job}/preview?t=${t}`);

/** Live run and step events from the server. */
export const eventsUrl = (q: string) => withKey(`${BASE}/events?${q}`);

/** Address of a file in one of the browsable folders. */
export const fileUrl = (root: FileRoot, path: string) => withKey(`${BASE}/files/${path.split('/').map(encodeURIComponent).join('/')}?root=${root}`);

export const api = {
  stepTypes: () => call<StepType[]>('GET', '/steps'),
  listScenarios: () => call<ScenarioSummary[]>('GET', '/scenarios'),
  getScenario: (name: string) => call<Scenario>('GET', `/scenarios/${encodeURIComponent(name)}`),
  saveScenario: (name: string, s: Scenario) =>
    call<{ saved: string; warnings: Issue[] }>('PUT', `/scenarios/${encodeURIComponent(name)}`, s),
  deleteScenario: (name: string) => call<void>('DELETE', `/scenarios/${encodeURIComponent(name)}`),
  validate: (s: Scenario) => call<{ valid: boolean; issues: Issue[] }>('POST', '/validate', s),
  startRun: (body: Record<string, unknown>) => call<RunRecord>('POST', '/runs', body),
  getRun: (id: string) => call<RunRecord>('GET', `/runs/${id}`),
  listRuns: (scenario?: string) => call<RunRecord[]>('GET', scenario ? `/runs?scenario=${encodeURIComponent(scenario)}` : '/runs'),
  cancelRun: (id: string) => call<RunRecord>('POST', `/runs/${id}/cancel`),
  pauseRun: (id: string) => call<RunRecord>('POST', `/runs/${id}/pause`),
  resumeRun: (id: string) => call<RunRecord>('POST', `/runs/${id}/resume`),
  stopRun: (id: string) => call<RunRecord>('POST', `/runs/${id}/stop`),
  updateRun: (id: string, body: { threads?: number; priority?: number }) => call<RunRecord>('PATCH', `/runs/${id}`, body),
  runPreviews: (id: string) => call<JobPreview[]>('GET', `/runs/${id}/previews`),
  system: () => call<SystemInfo>('GET', '/system'),
  setMaxBrowsers: (maxBrowsers: number | null) => call<SystemInfo>('PUT', '/system', { maxBrowsers }),
  cleanProfile: (id: string, spec: CleanSpec) => call<CleanReport>('POST', '/profiles/' + encodeURIComponent(id) + '/clean', spec),
  inspectProfile: (id: string) => call<ProfileReport>('GET', '/profiles/' + encodeURIComponent(id) + '/inspect'),
  openLogin: (id: string) => call<{ id: string }>('POST', '/profiles/' + encodeURIComponent(id) + '/signin'),
  signInResults: (id: string) => call<SignInResults>('GET', '/profiles/' + encodeURIComponent(id) + '/check-signin'),
  checkSignIn: (id: string, name?: string) =>
    call<SignInResults>('POST', '/profiles/' + encodeURIComponent(id) + '/check-signin', { name }),
  profileSchema: () => call<object>('GET', '/schema/profile'),
  // Keep the raw JSON until the editor can parse 64-bit fingerprint seeds losslessly.
  profileText: async (id: string) => {
    const res = await authFetch(BASE + '/profiles/' + encodeURIComponent(id));
    if (!res.ok) throw new Error((await res.json()).error ?? res.statusText);
    return res.text();
  },
  updateProfile: async (id: string, body: string, confirmStorage: boolean, confirmFingerprint: boolean) => {
    const params = new URLSearchParams({ confirmStorage: String(confirmStorage), confirmFingerprint: String(confirmFingerprint) });
    const res = await authFetch(BASE + '/profiles/' + encodeURIComponent(id) + '?' + params, {
      method: 'PATCH', headers: { 'content-type': 'application/json' }, body,
    });
    if (!res.ok) throw new Error((await res.json()).error ?? res.statusText);
    return res.json() as Promise<Profile>;
  },
  profileStorage: () => call<StorageOptions>('GET', '/profile-storage'),
  setSiteIsolation: (id: string, siteIsolation: boolean) =>
    call<Profile>('PUT', `/profiles/${encodeURIComponent(id)}/site-isolation`, { siteIsolation }),
  listProfiles: () => call<Profile[]>('GET', '/profiles'),
  browsers: () => call<BrowsersView>('GET', '/browsers'),
  installBrowser: (version: string) => call<BrowserInstall>('POST', '/browsers', { version }),
  removeBrowser: (version: string) => call<void>('DELETE', `/browsers/${encodeURIComponent(version)}`),
  createProfile: (p: Profile) => call<Profile>('POST', '/profiles', p),
  listSchedules: () => call<ScheduleInfo[]>('GET', '/schedules'),
  saveSchedule: (name: string, s: Schedule) => call<{ saved: string; nextRuns: string[] }>('PUT', `/schedules/${encodeURIComponent(name)}`, s),
  deleteSchedule: (name: string) => call<void>('DELETE', `/schedules/${encodeURIComponent(name)}`),
  runSchedule: (name: string) => call<RunRecord>('POST', `/schedules/${encodeURIComponent(name)}/run`),
  listKeys: () => call<ApiKeyInfo[]>('GET', '/keys'),
  createKey: (name: string, scopes: ApiScope[]) => call<{ key: string; info: ApiKeyInfo }>('POST', '/keys', { name, scopes }),
  revokeKey: (id: string) => call<void>('DELETE', `/keys/${encodeURIComponent(id)}`),
  /** Is this browser let in? 401 means a key is needed (or the stored one is wrong). */
  health: async () => (await fetch(`${BASE}/health`, { headers: authHeaders() })).status,
  listSecrets: () => call<string[]>('GET', '/secrets'),
  setSecret: (name: string, value: string) => call<void>('PUT', `/secrets/${encodeURIComponent(name)}`, { value }),
  deleteSecret: (name: string) => call<void>('DELETE', `/secrets/${encodeURIComponent(name)}`),
  fingerprints: () => call<FingerprintPreset[]>('GET', '/fingerprints'),

  openSession: (body: { profile?: string; headed?: boolean; url?: string }) => call<{ id: string }>('POST', '/sessions', body),
  closeSessionOnExit: (id: string) =>
    authFetch(BASE + '/sessions/' + id, { method: 'DELETE', keepalive: true }).catch(() => undefined),
  closeSession: (id: string) => call<void>('DELETE', `/sessions/${id}`),
  sessionStep: (id: string, step: Partial<Step>) => call<{ ok: boolean; error?: string }>('POST', `/sessions/${id}/steps`, step),
  recordStart: (id: string) => call<Recorded>('POST', `/sessions/${id}/record`),
  recordPeek: (id: string) => call<Recorded>('GET', `/sessions/${id}/record`),
  recordStop: (id: string) => call<Recorded>('DELETE', `/sessions/${id}/record`),
  pickStart: (id: string) => call<PickResult>('POST', `/sessions/${id}/pick`),
  pickPoll: (id: string) => call<PickResult>('GET', `/sessions/${id}/pick`),
  pickStop: (id: string) => call<void>('DELETE', `/sessions/${id}/pick`),
  testTarget: (id: string, target: Json) => call<TargetTest>('POST', `/sessions/${id}/test-target`, { target }),

  debugStart: (body: { scenario?: string; scenarioJson: Scenario; inputs: Record<string, unknown>; profile?: string; headed?: boolean }) =>
    call<DebugView>('POST', '/debug', body),
  debugCommand: (id: string, command: 'step' | 'continue' | 'goto', body: { scenarioJson?: Scenario; breakpoints?: string[]; step?: string }) =>
    call<DebugView>('POST', `/debug/${id}/${command}`, body),
  debugStop: (id: string) => call<void>('DELETE', `/debug/${id}`),

  appInfo: () => call<AppInfo>('GET', '/app/info'),
  settings: () => call<{ allowedFolders: string[]; allowHostFiles: boolean }>('GET', '/app/settings'),
  saveSettings: (allowedFolders: string[]) => call<void>('PUT', '/app/settings', { allowedFolders }),
  uiState: () => call<UiState | null>('GET', '/app/state'),
  saveUiState: (s: UiState) => call<void>('PUT', '/app/state', s),
  uiReady: () => call<void>('POST', '/app/ready'),
  quit: () => call<void>('POST', '/app/quit'),
  reveal: (root: FileRoot = 'scenarios', path?: string) => call<void>('POST', '/app/reveal', { root, path }),
  overview: (name: string) => call<ScenarioOverview>('GET', `/overview/${name.split('/').map(encodeURIComponent).join('/')}`),
  listFiles: (root: FileRoot, dir = '') => call<FileEntry[]>('GET', `/files?root=${root}&dir=${encodeURIComponent(dir)}`),
  /** Reads a file from one of the browsable folders as text. */
  readFile: async (root: FileRoot, path: string) => {
    const res = await authFetch(fileUrl(root, path));
    if (!res.ok) {
      const data = await res.json().catch(() => ({}));
      throw new ApiError(data.error ?? res.statusText, res.status);
    }
    return res.text();
  },
  /** Writes one file into the scenarios or data folder (relative path, e.g. `news/site/init.js`). */
  putFile: async (path: string, body: Blob | string, overwrite: boolean, root: FileRoot = 'scenarios') => {
    const res = await authFetch(`${fileUrl(root, path)}&overwrite=${overwrite}`, { method: 'PUT', body });
    if (!res.ok) {
      const data = await res.json().catch(() => ({}));
      throw new ApiError(data.error ?? res.statusText, res.status);
    }
  },
};
