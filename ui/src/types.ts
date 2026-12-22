export type Json = null | boolean | number | string | Json[] | { [k: string]: Json };

export const EDGE_FIELDS = ['next', 'then', 'else', 'onError', 'onExhausted', 'body'] as const;
export type EdgeField = (typeof EDGE_FIELDS)[number];

export interface Step {
  id: string;
  type: string;
  params?: { [k: string]: Json };
  next?: string;
  then?: string;
  else?: string;
  onError?: string;
  onExhausted?: string;
  /** First step of a loop's body (flow.loop, flow.forEach); the body's last step points back to the loop. */
  body?: string;
  /** Run-log line after the step succeeds; `{{name}}` must be present, `{{name?}}` is optional. */
  log?: string;
  /** Run-log line when the step fails; `{{lastError}}` holds the error. */
  logError?: string;
  note?: string;
  timeoutMs?: number;
}

export interface InputSpec {
  type: 'string' | 'number' | 'boolean' | 'secret' | 'list' | 'object';
  required?: boolean;
  default?: Json;
  description?: string;
}

export interface Scenario {
  $schema?: string;
  formatVersion: number;
  name: string;
  description?: string;
  inputs?: Record<string, InputSpec>;
  variables?: Record<string, Json>;
  /** What each variable is for. */
  variableNotes?: Record<string, string>;
  profile?: { use: string; fallback?: string };
  start: string;
  steps: Step[];
  onError?: { screenshot?: boolean; goto?: string };
  /** Files the scenario saves results to, e.g. `{{inputs.csvPath}}`. */
  outputs?: string[];
  layout?: Record<string, [number, number]>;
}

export interface StepParam {
  name: string;
  required: boolean;
  help: string;
}

export interface StepType {
  type: string;
  /** What the step does, in plain words. */
  summary?: string;
  requiredParams: string[];
  /** Every param the step reads, required ones first in the editor. */
  params?: StepParam[];
  branches: string[];
  terminal: boolean;
}

export interface Issue {
  severity: 'error' | 'warning';
  step?: string;
  message: string;
}

export interface ScenarioSummary {
  name: string;
  title?: string;
  description?: string;
  steps?: number;
  inputs?: string[];
  error?: string;
}

export interface StepEvent {
  step: string;
  type: string;
  ok: boolean;
  error?: string;
  ms: number;
  /** The step's rendered `log` or `logError` line. */
  log?: string;
}

export interface JobResult {
  index: number;
  profile?: string;
  status: 'ok' | 'error';
  message?: string;
  ms: number;
  out_dir: string;
  report?: { status: string; message?: string; variables: Record<string, Json>; events: StepEvent[] };
}

export interface RunRecord {
  id: string;
  scenario: string;
  state: 'running' | 'finished' | 'cancelled';
  startedAt: number;
  jobsTotal: number;
  jobsDone: number;
  summary?: { jobs: number; ok: number; failed: number; ms: number };
  results?: JobResult[];
  outDir: string;
  schedule?: string;
  threads?: number;
  priority?: number;
  paused?: boolean;
  stopping?: boolean;
  stats?: TaskStats;
  untilOk?: number;
  maxAttempts?: number;
  limits?: { minFreeMemMb?: number; maxCpuPercent?: number };
  finishedAt?: number;
}

export interface TaskStats {
  started: number;
  running: number;
  ok: number;
  failed: number;
}

export interface SystemInfo {
  load?: { freeMemMb: number; totalMemMb: number; cpuPercent: number };
  maxBrowsers?: number | null;
  browsersInUse: number;
}

export interface JobPreview {
  job: number;
  step?: string;
  atMs?: number;
}

export interface Schedule {
  enabled?: boolean;
  cron?: string;
  everyMinutes?: number;
  run: { scenario?: string; inputs?: Record<string, Json>; profiles?: string[]; tag?: string; concurrency?: number; headed?: boolean; webhook?: string | { url: string; onlyFailed?: boolean; headers?: Record<string, string>; signingSecret?: string } };
  jobsCsv?: string;
  skipIfRunning?: boolean;
  description?: string;
}

export interface ScheduleInfo {
  name: string;
  schedule?: Schedule;
  error?: string;
  nextRun?: string;
  lastRun?: string;
  lastRunId?: string;
  lastError?: string;
  runs: number;
}

export interface InstalledBrowser {
  version: string;
  platform: string;
  executable: string;
  dir: string;
}

export interface BrowserInstall {
  requested: string;
  version?: string;
  doneBytes: number;
  totalBytes?: number;
  finished: boolean;
  error?: string;
}

export interface BrowsersView {
  dir: string;
  platform: string;
  installed: InstalledBrowser[];
  installs: BrowserInstall[];
}

export interface StorageOptions {
  os: string;
  private: boolean;
  shareable: boolean;
  warning: string | null;
}

export type SignInResults = Record<string, { signedIn: boolean | null; checkedAt: string }>;

export type RetentionCategory = 'cookies' | 'storage' | 'cache' | 'history';
export interface RetentionRules {
  keepSites?: string[];
  afterRun?: Partial<Record<RetentionCategory, 'keep' | 'clear'>>;
}

export interface Profile {
  data?: RetentionRules;
  signInChecks?: Record<string, { url: string; target: Json }>;
  storage?: { mode: 'private' | 'shareable'; keyring?: string };
  siteIsolation?: boolean;
  id: string;
  tags?: string[];
  browser?: { engine?: string; executable?: string; version?: string; headless?: boolean };
  fingerprint?: {
    preset?: string;
    userAgent?: string;
    platform?: string;
    uaPlatform?: string;
    platformVersion?: string;
    architecture?: string;
    hardwareConcurrency?: number;
    deviceMemory?: number;
    webgl?: { vendor: string; renderer: string };
    screen?: { w: number; h: number; dpr?: number };
    locale?: string;
    timezone?: string;
    noiseSeed?: number;
  };
  proxy?: { url: string };
  variables?: Record<string, Json>;
}

export interface FingerprintPreset {
  name: string;
  description: string;
  userAgent: string;
  platform: string;
  uaPlatform: string;
}

/** Steps made from a recording. */
/** What POST /sessions/{id}/test-target answers. */
export interface TargetTest {
  /** Matches per entry of the target's `any` list; -1 = invalid selector. */
  counts: number[];
  entries: { target: Json; matches: number }[];
  /** The entry a step would use. */
  uses: number | null;
  found: boolean;
}

export interface PickResult {
  status: 'picking' | 'picked' | 'cancelled';
  target?: Json;
  counts?: number[] | null;
}

export interface Recorded {
  steps: Step[];
  inputs: Record<string, InputSpec>;
  actions: number;
  recording?: boolean;
}

/** State of a step-debugger session. */
export interface DebugView {
  id: string;
  scenario: string;
  state: 'paused' | 'finished';
  current?: string;
  status: 'ok' | 'error';
  message?: string;
  events: StepEvent[];
  variables: Record<string, Json>;
}

export interface AppInfo {
  desktop: boolean;
  scenariosDir: string;
  dataDir: string | null;
  outDir: string;
  version: string;
  build: string;
}

/** One open editor tab as remembered between launches. */
export interface TabState {
  key: string;
  /** A scenario on the graph board, or any other file in a text or table view. */
  kind?: 'scenario' | 'file';
  /** For file tabs: which folder and the path inside it. */
  root?: FileRoot;
  path?: string;
  /** For file tabs: unsaved text. */
  draftText?: string;
  /** For scenario tabs: the script open next to the graph, with unsaved text. */
  panel?: { root: FileRoot; path: string; text?: string };
  /** Saved scenario name, or null for a scenario never saved. */
  name: string | null;
  fileName: string;
  dirty: boolean;
  /** Unsaved content; only kept while the tab is dirty. */
  draft?: Scenario;
}

export interface UiState {
  tabs: TabState[];
  active: string | null;
  page: string;
  lastScenario?: string | null;
}

export type FileRoot = 'scenarios' | 'data' | 'out';

export interface FileEntry {
  name: string;
  path: string;
  dir: boolean;
  size: number;
  modified: number | null;
}

export interface ScenarioOverview {
  name: string;
  title: string;
  description?: string;
  steps: number;
  folder: string;
  scripts: { file: string; path?: string; exists: boolean; shared: boolean; steps: string[] }[];
  calls: { scenario: string; exists: boolean; steps: string[] }[];
  inputs: { name: string; kind: string; required: boolean; default?: Json }[];
  outputs: { template: string; path?: string; root?: FileRoot; rel?: string; exists: boolean; size: number; rows?: number; note?: string }[];
  files: FileEntry[];
  runs: { id: string; scenario: string; state: string; startedAt: number; summary?: { jobs: number; ok: number; failed: number; ms: number }; schedule?: string }[];
  schedules: { name: string; enabled: boolean; when: string }[];
}

export type ApiScope = 'read' | 'run' | 'write' | 'profileAdmin' | 'admin';

/** An API key as listed; the key itself is shown only when it is made. */
export interface ApiKeyInfo {
  id: string;
  name: string;
  scopes: ApiScope[];
  /** Unix seconds. */
  created: number;
  lastUsed?: number | null;
}

export interface ProfileReport {
  id: string;
  categoryBytes: Record<'cookies' | 'storage' | 'cache' | 'history' | 'logins' | 'settings', number>;
  totalBytes: number;
  visits: number;
  cookieCount: number;
  savedLogins: number | null;
  autofill: number | null;
  sites: Record<string, SiteData>;
  warnings: string[];
}

export interface SiteData {
  cookieCount: number;
  cookies: { name: string; secure: boolean; httpOnly: boolean; expiresAt: string | null }[];
  earliestExpiry: string | null;
  latestExpiry: string | null;
  storageBytes: number;
  visits: number;
  lastVisit: string | null;
  checks: Record<string, SignInResults[string] | null>;
}

export type CleanCategory = RetentionCategory | 'logins' | 'autofill' | 'permissions';
export interface CleanSpec {
  previewToken?: string;
  categories: CleanCategory[];
  sites: string[];
  exceptSites: string[];
  overrideKeepSites: boolean;
  confirm: boolean;
  confirmOverride: boolean;
}
export interface CleanReport {
  previewToken?: string;
  preview: boolean;
  categories: CleanCategory[];
  applied: CleanCategory[];
  skipped: CleanCategory[];
  sites: string[];
  protectedSites: string[];
  overrideKeepSites: boolean;
  warnings: string[];
}
