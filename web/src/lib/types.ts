export type Kind = 'official' | 'third' | 'proxy' | 'domain' | 'manual';
export type Category = 'official' | 'third' | 'proxy' | 'domain';
export type RunMode = 'full' | 'quick';
export type ModeChoice = 'auto' | 'full' | 'quick';
export type SourceState = 'ok' | 'cached' | 'stale' | 'failed' | 'skipped' | 'builtin';

export interface Config {
  domain: string;
  ports: number[];
  all_ports: boolean;
  concurrency: number;
  max_latency_ms: number;
  min_latency_ms: number;
  max_loss: number;
  min_speed_mbps: number;
  regions: string[];
  speed_count: number;
  speed_url: string;
  speed_urls_extra: string[];
  speed_secs: number;
  total: number;
  per_region: number;
  per_seg: number;
  dig_segs: number;
  w_speed: number;
  w_latency: number;
  w_loss: number;
  w_jitter: number;
  w_http: number;
  bind: string;
  domain_count: number;
  proxy_count: number;
  ipv6: boolean;
  proxy: boolean;
  label_style: string;
  proxy_suffix: string;
  label_metrics: boolean;
  confirm_rounds: number;
  https_rounds: number;
  quick_top: number;
  rescan_parts: number;
  dead_recheck_days: number;
  manual: string[];
  fetch_proxy: string;
  listen: string;
  schema: number;
}

export interface Row {
  address: string;
  ip: string;
  port: number;
  explicit_port?: boolean;
  kind: Kind;
  proxy: boolean;
  colo: string;
  cc: string;
  latency_ms: number;
  loss: number;
  speed_mbps: number | null;
  speed_bytes: number;
  speed_secs: number;
  speed_end: string;
  speed_avg: number | null;
  speed_n: number;
  speed_err: string | null;
  speed_at: number;
  speed_source: string;
  sources: string[];
  label: string;
  score: number;
  streak: number;
  stable: boolean;
  unstable_seg: boolean;
  resolved: number;
  resolved_ok: number;
  jitter_ms: number;
  http_ms: number | null;
  extra: boolean;
  note: string;
}

export interface NetInfo {
  id: string;
  name: string;
  ip: string;
  asn: string;
  isp: string;
  location: string;
}

export interface SourceStatus {
  name: string;
  state: SourceState;
  count: number;
  error: string;
  fetched_at: number;
}

export interface Stats {
  candidates: number;
  tcp_ok: number;
  verified: number;
  finalists: number;
  speed_tested: number;
  segs_total: number;
  segs_scanned: number;
  segs_skipped_dead: number;
}

export interface RunResult {
  started: number;
  secs: number;
  mode: RunMode;
  verify_host: string;
  network: NetInfo;
  warnings: string[];
  stats: Stats;
  rows: Row[];
  sources: SourceStatus[];
  colos: ColoStat[];
}

export interface ColoStat {
  colo: string;
  cc: string;
  count: number;
  best_ms: number;
}

export interface RunPoint {
  t: number;
  started?: number;
  mode: RunMode;
  stable: number;
  avg_ms: number;
  best_ms: number;
  avg_speed: number | null;
  secs: number;
}

export interface HistoryItem {
  started: number;
  mode: RunMode;
  stable: number;
  rows: number;
  secs: number;
  available: boolean;
}

export interface NetworkSummary {
  id: string;
  name: string;
  last_run: number;
  last_full: number;
  mode: string;
  stable: number;
  segs: number;
  good: number;
  runs: RunPoint[];
  history: HistoryItem[];
}

export interface Source {
  name: string;
  category: Category;
  url?: string;
  items?: string[];
  label?: string;
  method?: string;
  body?: string;
  ipv6?: boolean;
  ttl_hours: number;
  enabled: boolean;
  since?: number;
}

export interface AppState {
  version: string;
  now: number;
  config: Config;
  defaults: Config;
  sources: Source[];
  running: boolean;
  backlog: AppEvent[];
  result: RunResult | null;
  networks: NetworkSummary[];
  list: string;
  picked: string[];
  data_dir: string;
}

export type AppEvent =
  | { type: 'started'; mode: RunMode }
  | { type: 'log'; level: string; msg: string }
  | { type: 'stage'; id: string; name: string; done: number; total: number; passed: number; finished: boolean }
  | ({ type: 'source' } & SourceStatus)
  | ({ type: 'network' } & NetInfo)
  | { type: 'finished'; ok: boolean; error: string };

export interface UpdateInfo {
  available: boolean;
  current: string;
  latest?: string;
  supported?: boolean;
  dev?: boolean;
}

export interface MapData {
  land: Record<string, string>;
  locations: Record<string, [number, number, string]>;
}

export type Page = 'result' | 'sources' | 'settings' | 'history';
export type ResultTab = 'pick' | 'all';
export type SettingsGroup = 'out' | 'test' | 'score' | 'repeat';
