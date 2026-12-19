import { api, eventsUrl } from './api';
import { FIELDS, KIND, rowKey, type FieldDef } from './format';
import type {
  AppEvent,
  AppState,
  Category,
  ColoStat,
  Config,
  MapData,
  ModeChoice,
  Page,
  ResultTab,
  Row,
  RunMode,
  SettingsGroup,
  Source,
  SourceStatus,
  UpdateInfo,
} from './types';

export interface StageRow {
  key: string;
  name: string;
  done: number;
  total: number;
  passed: number;
  finished: boolean;
}

export interface LogLine {
  level: string;
  msg: string;
}

export interface SourceDialogState {
  open: boolean;
  editIdx: number;
  error: string;
  name: string;
  category: Category;
  url: string;
  items: string;
  label: string;
  ttl: string;
  ipv6: boolean;
}

const FIELD_BY_KEY: Record<string, FieldDef> = {};
for (const defs of Object.values(FIELDS)) for (const f of defs) FIELD_BY_KEY[f.key] = f;

const MODE_HINTS: Record<ModeChoice, string> = {
  auto: '首次全量扫描，之后优先复测。',
  quick: '优先复测上次入选的地址和新增候选。',
  full: '重新扫描所有来源，通常需要几分钟。',
};

function draftValue(cfg: Config, def: FieldDef): string | boolean {
  const v = (cfg as unknown as Record<string, unknown>)[def.key];
  if (def.type === 'bool') return Boolean(v);
  if (def.type === 'list') return ((v as (string | number)[]) || []).join(',');
  if (def.type === 'urls') return ((v as string[]) || []).join(', ');
  return String(v ?? '');
}

export class AppStore {
  state = $state<AppState | null>(null);
  ready = $state(false);
  fatal = $state('');
  page = $state<Page>('result');
  viewNet = $state<string | null>(null);
  viewRun = $state<number | null>(null);
  alertError = $state('');

  running = $state(false);
  starting = $state(false);
  progressVisible = $state(false);
  progressTitle = $state('正在测试');
  runNet = $state('');
  stages = $state<StageRow[]>([]);
  logs = $state<LogLine[]>([]);
  logOpen = $state(true);

  tab = $state<ResultTab>('pick');
  pickSort = $state<{ key: string; dir: number }>({ key: '', dir: 1 });
  pickPage = $state(1);
  pickSize = $state(10);
  allSort = $state<{ key: string; dir: number }>({ key: '', dir: 1 });
  allPage = $state(1);
  allSize = $state(10);
  allQuery = $state('');
  allKind = $state('');
  allCc = $state('');
  allStable = $state(true);
  showText = $state(false);

  modeChoice = $state<ModeChoice>('auto');
  requestedMode = $state<ModeChoice>('auto');

  draft = $state<Record<string, string | boolean>>({});
  savedFields = $state<Record<string, string | boolean>>({});
  dirty = $state<Record<string, boolean>>({});

  srcQuery = $state('');
  srcEnabled = $state('');
  srcFamily = $state<'ipv4' | 'ipv6' | ''>('ipv4');
  srcCategory = $state('');
  srcPage = $state(1);
  srcSize = $state(12);
  srcSelected = $state<number[]>([]);
  srcStatus = $state<Record<string, SourceStatus>>({});
  srcSaving = $state(false);

  sourceDialog = $state<SourceDialogState>({
    open: false,
    editIdx: -1,
    error: '',
    name: '',
    category: 'third',
    url: '',
    items: '',
    label: '',
    ttl: '6',
    ipv6: false,
  });
  importDialog = $state({ open: false, error: '' });

  trendNet = $state<string | null>(null);
  trendFocusTick = $state(0);

  settingsGroup = $state<SettingsGroup>('out');
  settingsFocusTick = $state(0);
  focusFieldKey = $state('');

  mapData = $state<MapData | null>(null);
  mapFailed = $state(false);
  mapLoading = false;
  mapOpen = $state(false);
  mapResetTick = $state(0);
  coloQuery = $state('');
  coloSort = $state<'count' | 'latency'>('count');

  toastMsg = $state('');
  toastVisible = $state(false);
  updateBusy = $state(false);
  updateLabel = $state('检查更新');

  private loadSeq = 0;
  private domainSave: Promise<void> = Promise.resolve();
  private regionSave: Promise<void> = Promise.resolve();
  private toastTimer: ReturnType<typeof setTimeout> | undefined;
  private reconnecting = false;

  get modeHint() {
    return MODE_HINTS[this.modeChoice];
  }

  get netInfo(): string {
    const n = this.state?.result?.network;
    if (!n) return '';
    return `${n.name}${n.ip ? ' · 出口 ' + n.ip : ''}${n.location ? ' · ' + n.location : ''}`;
  }

  get resultMeta(): string {
    const r = this.state?.result;
    if (!r) return '';
    return `${this.ago(r.started)} · ${r.mode === 'full' ? '全量扫描' : '日常复测'} · 验证域名 ${r.verify_host}`;
  }

  get enabledSourceCount(): number {
    return (this.state?.sources || []).filter((s) => s.enabled).length;
  }

  get unsaved(): boolean {
    for (const defs of Object.values(FIELDS)) for (const f of defs) if (this.dirty[f.key]) return true;
    return false;
  }

  ago(ts: number): string {
    if (!ts) return '—';
    const s = Math.max(0, (this.state?.now || Date.now() / 1000) - ts);
    if (s < 90) return '刚刚';
    if (s < 3600) return Math.round(s / 60) + ' 分钟前';
    if (s < 86400) return Math.round(s / 3600) + ' 小时前';
    return Math.round(s / 86400) + ' 天前';
  }

  toast(msg: string) {
    this.toastMsg = msg;
    this.toastVisible = true;
    clearTimeout(this.toastTimer);
    this.toastTimer = setTimeout(() => {
      this.toastVisible = false;
    }, 2200);
  }

  clearAlert() {
    this.alertError = '';
  }

  /* ───── 加载与配置表单 ───── */
  private fillConfigForm(cfg: Config) {
    for (const defs of Object.values(FIELDS)) {
      for (const def of defs) {
        if (this.dirty[def.key]) continue;
        const v = draftValue(cfg, def);
        this.draft[def.key] = v;
        this.savedFields[def.key] = v;
      }
    }
    if (!this.dirty.domain) {
      this.draft.domain = cfg.domain;
      this.savedFields.domain = cfg.domain;
    }
    if (!this.dirty.manual) {
      const manual = (cfg.manual || []).join('\n');
      this.draft.manual = manual;
      this.savedFields.manual = manual;
    }
  }

  setDraft(key: string, value: string | boolean) {
    this.draft[key] = value;
    if (value === this.savedFields[key]) delete this.dirty[key];
    else this.dirty[key] = true;
  }

  async load(network?: string | null, run?: number | null) {
    if (network !== undefined) this.viewNet = network;
    if (run !== undefined) this.viewRun = run;
    const seq = ++this.loadSeq;
    const q = new URLSearchParams();
    if (this.viewNet) q.set('network', this.viewNet);
    if (this.viewRun != null) q.set('run', String(this.viewRun));
    const qs = q.toString();
    const st = await api<AppState>('/api/state' + (qs ? '?' + qs : ''));
    if (seq !== this.loadSeq) return;
    const prev = this.state?.result;
    const next = st.result;
    if (prev?.started !== next?.started || prev?.network?.id !== next?.network?.id) {
      this.pickPage = 1;
      this.allPage = 1;
      this.mapResetTick++;
      this.tab = 'pick';
    }
    this.state = st;
    this.alertError = '';
    this.fillConfigForm(st.config);
    if (!st.running) {
      this.srcStatus = Object.fromEntries((st.result?.sources || []).map((s) => [s.name, s]));
    }
    this.setRunning(st.running);
    if (st.result) this.ensureMap();
    this.ready = true;
    this.fatal = '';
  }

  async init() {
    try {
      await this.load(null);
      this.syncProgress();
      this.connect();
    } catch (e) {
      this.fatal = (e as Error).message;
    }
  }

  readForm(): Config {
    if (!this.state) throw new Error('尚未加载配置');
    const c: Config = { ...this.state.config };
    const set = (key: string, value: unknown) => {
      (c as unknown as Record<string, unknown>)[key] = value;
    };
    for (const defs of Object.values(FIELDS)) {
      for (const def of defs) {
        const raw = this.draft[def.key];
        if (def.type === 'bool') {
          set(def.key, !!raw);
        } else if (def.key === 'max_loss') {
          const n = Number(raw);
          if (!(String(raw) !== '' && n >= 0 && n <= 1))
            throw new Error('连接失败率上限要填 0 到 1 之间的数，如 0.25');
          set(def.key, n);
        } else if (def.key === 'ports') {
          const value = String(raw ?? '');
          if (!value.trim()) throw new Error('至少要填一个端口');
          const list = value.split(/[,，\s]+/).filter(Boolean).map(Number);
          if (list.some((p) => !(p > 0 && p < 65536))) throw new Error('端口格式不对');
          set(def.key, list);
        } else if (def.type === 'quota') {
          const n = Number(raw);
          if (!Number.isInteger(n) || n < -1 || n > 2147483647)
            throw new Error('「' + def.label + '」请填 -1 或 0 到 2147483647 之间的整数');
          set(def.key, n);
        } else if (def.type === 'number') {
          const value = String(raw ?? '');
          const n = Number(value);
          if (value === '' || Number.isNaN(n) || n < 0)
            throw new Error('「' + def.label + '」要填不小于 0 的数字');
          set(def.key, n);
        } else if (def.type === 'urls') {
          set(def.key, String(raw ?? '').split(/[,，\s]+/).filter(Boolean));
        } else if (def.type === 'list') {
          const list = String(raw ?? '').split(/[,，\s]+/).filter(Boolean);
          set(def.key, def.key === 'regions' ? list.map((x) => x.toUpperCase()) : list);
        } else {
          set(def.key, String(raw ?? '').trim());
        }
      }
    }
    if (!(c.w_speed + c.w_latency + c.w_loss + c.w_jitter + c.w_http > 0))
      throw new Error('评分权重不能全是 0');
    c.domain = String(this.draft.domain ?? '').trim();
    c.manual = String(this.draft.manual ?? '')
      .split('\n')
      .map((x) => x.trim())
      .filter(Boolean);
    return c;
  }

  async saveConfig(quiet = false) {
    await this.domainSave;
    const c = this.readForm();
    await api('/api/config', c);
    this.dirty = {};
    await this.load();
    if (!quiet) this.toast('已保存');
  }

  queueDomainSave() {
    this.domainSave = this.domainSave.then(() => this.saveDomain());
  }

  async saveDomain() {
    if (!this.state) return;
    const domain = String(this.draft.domain ?? '').trim();
    if (domain === this.state.config.domain) return;
    try {
      const response = await api<{ config: Config }>('/api/config', { ...this.state.config, domain });
      if (String(this.draft.domain ?? '').trim() === domain) {
        this.state.config.domain = response.config.domain;
        delete this.dirty.domain;
        this.savedFields.domain = response.config.domain;
      }
    } catch (e) {
      this.toast((e as Error).message);
    }
  }

  async saveLabelMetrics(checked: boolean) {
    if (!this.state) return;
    try {
      await api('/api/config', { ...this.state.config, label_metrics: checked });
      await this.load();
      this.toast(checked ? '标注已带上延迟和速度' : '标注已恢复为纯地区');
    } catch (e) {
      this.toast((e as Error).message);
    }
  }

  async resetConfig() {
    try {
      await api('/api/config/reset', {});
      const next: Record<string, boolean> = {};
      for (const [k, v] of Object.entries(this.dirty)) {
        if ((k === 'domain' || k === 'manual') && v) next[k] = v;
      }
      this.dirty = next;
      await this.load();
      this.toast('已恢复默认');
    } catch (e) {
      this.toast((e as Error).message);
    }
  }

  queueToggleRegion(code: string) {
    this.regionSave = this.regionSave.then(() => this.toggleRegion(code));
  }

  async toggleRegion(code: string) {
    if (!this.state) return;
    await this.domainSave;
    const set = new Set(this.state.config.regions || []);
    if (set.has(code)) set.delete(code);
    else set.add(code);
    try {
      await api('/api/config', { ...this.state.config, regions: [...set] });
      await this.load();
      this.toast(set.size ? `已指定 ${set.size} 个地区，下次测试生效` : '已取消指定地区');
    } catch (e) {
      this.toast((e as Error).message);
    }
  }

  /* ───── 导航与设置定位 ───── */
  showPage(page: Page) {
    this.page = page;
    this.focusFieldKey = '';
    if (page === 'history') this.trendFocusTick = 0;
    if (page === 'result') this.alertError = '';
    window.scrollTo(0, 0);
  }

  openSettings(group: SettingsGroup, field?: string) {
    this.page = 'settings';
    this.settingsGroup = group;
    this.focusFieldKey = field || '';
    this.settingsFocusTick++;
    window.scrollTo(0, 0);
  }

  setSettingsGroup(group: SettingsGroup, scroll = false) {
    this.settingsGroup = group;
    if (scroll) {
      const el = document.getElementById('t-settings');
      if (el && el.getBoundingClientRect().top < 0) el.scrollIntoView();
    }
  }

  /* ───── 运行与事件 ───── */
  setMode(mode: ModeChoice) {
    this.modeChoice = mode;
  }

  setRunning(on: boolean) {
    if (!on && this.running) {
      this.modeChoice = this.requestedMode;
      this.logOpen = false;
      this.progressTitle = '测试结束';
    }
    if (on && !this.running) {
      this.requestedMode = this.modeChoice;
      this.progressVisible = true;
      this.progressTitle = '正在测试';
      this.logOpen = true;
    }
    this.running = on;
  }

  resetProgress() {
    this.stages = [];
    this.runNet = '';
    this.logs = [];
  }

  showProgress() {
    this.page = 'result';
    window.scrollTo(0, 0);
  }

  async startRun() {
    if (this.starting || this.running) return;
    this.starting = true;
    try {
      this.viewNet = null;
      this.viewRun = null;
      await this.saveConfig(true);
      if (this.running) return;
      this.resetProgress();
      this.srcStatus = {};
      await api('/api/run', { mode: this.modeChoice });
      await this.load();
      this.syncProgress();
    } catch (e) {
      this.alertError = (e as Error).message;
    } finally {
      this.starting = false;
    }
  }

  async cancelRun() {
    try {
      await api('/api/cancel', {});
    } catch (e) {
      this.toast((e as Error).message);
    }
  }

  async onEvent(e: AppEvent) {
    if (e.type === 'started') {
      this.resetProgress();
      this.setRunning(true);
      if (e.mode === 'full' || e.mode === 'quick') this.setMode(e.mode);
    } else if (e.type === 'stage') {
      if (!e.total) return;
      const key = e.id + e.name;
      const i = this.stages.findIndex((s) => s.key === key);
      const row: StageRow = {
        key,
        name: e.name,
        done: e.done,
        total: e.total,
        passed: e.passed,
        finished: e.finished,
      };
      if (i >= 0) this.stages[i] = row;
      else this.stages.push(row);
    } else if (e.type === 'log') {
      if (this.logs.length > 800) this.logs.splice(0, this.logs.length - 800);
      this.logs.push({ level: e.level, msg: e.msg });
    } else if (e.type === 'source') {
      const { type: _type, ...status } = e;
      this.srcStatus = { ...this.srcStatus, [e.name]: status as SourceStatus };
    } else if (e.type === 'network') {
      this.runNet = `当前网络：${e.name}${e.ip ? ' · 出口 ' + e.ip : ''}`;
    } else if (e.type === 'finished') {
      this.setRunning(false);
      this.viewNet = null;
      this.viewRun = null;
      this.progressTitle = e.ok ? '测试完成' : e.error === '已取消' ? '测试已取消' : '测试失败';
      try {
        await this.load();
        if (!e.ok) {
          this.alertError =
            e.error === '已取消'
              ? this.state?.result
                ? '已取消，当前显示上次结果。'
                : '测试已取消'
              : '测试失败：' + e.error;
        } else {
          this.toast('测试完成');
        }
      } catch (err) {
        this.alertError = (err as Error).message;
      }
    }
  }

  syncProgress() {
    if (!this.running) return;
    this.resetProgress();
    for (const event of this.state?.backlog || []) {
      if (event.type !== 'finished') void this.onEvent(event);
    }
  }

  connect() {
    const es = new EventSource(eventsUrl());
    es.onopen = () => {
      if (this.reconnecting) {
        this.load()
          .then(() => this.syncProgress())
          .catch((err) => {
            this.alertError = (err as Error).message;
          });
      }
      this.reconnecting = false;
    };
    es.onmessage = (m) => {
      try {
        void this.onEvent(JSON.parse(m.data) as AppEvent);
      } catch (err) {
        this.alertError = (err as Error).message;
      }
    };
    es.onerror = () => {
      this.reconnecting = true;
      this.alertError = '进度连接已断开，正在重新连接…';
    };
  }

  async checkUpdate() {
    if (this.updateBusy) return;
    if (this.running) {
      this.toast('正在测试，等测试结束后再更新');
      return;
    }
    this.updateBusy = true;
    this.updateLabel = '检查中…';
    try {
      const c = await api<UpdateInfo>('/api/update');
      if (!c.available) {
        this.toast('已经是最新版本（' + c.current + '）');
        return;
      }
      if (!c.supported) {
        alert(
          `有新版本 ${c.latest}，但只发布 Windows x64 的预编译版本，这个系统请用 git pull && cargo build --release 更新。`,
        );
        return;
      }
      if (!confirm(`有新版本 ${c.latest}（当前 ${c.current}${c.dev ? '，本地编译' : ''}）。现在下载并更新？`)) return;
      this.updateLabel = '下载中…';
      const r = await api<{ version: string }>('/api/update', {});
      alert(`已更新到 ${r.version}。请关闭 cfpick 再重新打开，新版本才会生效。`);
    } catch (e) {
      alert('更新失败：' + (e as Error).message);
    } finally {
      this.updateBusy = false;
      this.updateLabel = '检查更新';
    }
  }

  /* ───── 结果视图派生 ───── */
  pickedView(): { rows: Row[]; lines: string[] } {
    const r = this.state?.result;
    if (!r) return { rows: [], lines: [] };
    const all = this.state?.list ? this.state.list.split('\n') : [];
    const by = new Map(r.rows.map((x) => [rowKey(x), x]));
    let rows = (this.state?.picked || []).map((k) => by.get(k)).filter((x): x is Row => !!x);
    let lines = all;
    const { key, dir } = this.pickSort;
    if (key) {
      const order = rows
        .map((_, i) => i)
        .sort((a, b) => {
          const x = (rows[a] as unknown as Record<string, unknown>)[key];
          const y = (rows[b] as unknown as Record<string, unknown>)[key];
          if (x == null) return y == null ? 0 : 1;
          if (y == null) return -1;
          return ((x as number) - (y as number)) * dir;
        });
      lines = order.map((i) => all[i]).filter((v): v is string => v !== undefined);
      rows = order.map((i) => rows[i]);
    }
    return { rows, lines };
  }

  sortPick(key: string) {
    const initial = ['speed_mbps', 'score', 'streak'].includes(key) ? -1 : 1;
    if (this.pickSort.key === key) this.pickSort = { key, dir: -this.pickSort.dir };
    else this.pickSort = { key, dir: initial };
    this.pickPage = 1;
  }

  setPickSort(key: string, dir: number) {
    this.pickSort = { key, dir };
    this.pickPage = 1;
  }

  allView(): Row[] {
    const r = this.state?.result;
    if (!r) return [];
    const q = this.allQuery.trim().toLowerCase();
    const fk = this.allKind;
    const fc = this.allCc;
    const fs = this.allStable;
    let rows = r.rows.filter((x) => {
      if (fs && !x.stable) return false;
      if (fc && x.cc !== fc) return false;
      if (fk === 'domain' && x.kind !== 'domain') return false;
      if (fk === 'proxy' && !x.proxy) return false;
      if (fk === 'ip' && (x.kind === 'domain' || x.proxy)) return false;
      if (
        q &&
        !(x.address + ' ' + x.label + ' ' + x.cc + ' ' + x.colo + ' ' + x.sources.join(' ')).toLowerCase().includes(q)
      )
        return false;
      return true;
    });
    const { key, dir } = this.allSort;
    if (key) {
      rows = [...rows].sort((a, b) => {
        const x = (a as unknown as Record<string, unknown>)[key];
        const y = (b as unknown as Record<string, unknown>)[key];
        if (x == null && y == null) return 0;
        if (x == null) return 1;
        if (y == null) return -1;
        return (typeof x === 'string' ? x.localeCompare(y as string) : (x as number) - (y as number)) * dir;
      });
    }
    return rows;
  }

  sortAll(key: string) {
    const initial = ['speed_mbps', 'score', 'streak'].includes(key) ? -1 : 1;
    if (this.allSort.key === key) this.allSort = { key, dir: -this.allSort.dir };
    else this.allSort = { key, dir: initial };
    this.allPage = 1;
  }

  setAllSort(key: string, dir: number) {
    this.allSort = { key, dir };
    this.allPage = 1;
  }

  resetAllPage() {
    this.allPage = 1;
  }

  /* ───── 地图 ───── */
  async ensureMap() {
    if (this.mapData || this.mapLoading) return;
    this.mapLoading = true;
    try {
      const res = await fetch('/map.json');
      if (!res.ok) throw new Error(String(res.status));
      this.mapData = (await res.json()) as MapData;
      this.mapFailed = false;
    } catch {
      this.mapFailed = true;
    } finally {
      this.mapLoading = false;
    }
  }

  get maxColoCount(): number {
    let max = 1;
    for (const c of this.state?.result?.colos ?? []) {
      if (c.count > max) max = c.count;
    }
    return max;
  }

  coloRows(): ColoStat[] {
    const data = this.state?.result?.colos || [];
    const q = this.coloQuery.trim().toUpperCase();
    const locs = this.mapData?.locations;
    const rows = data.filter((c) =>
      [c.colo, c.cc, locs?.[c.colo]?.[2] ?? ''].join(' ').toUpperCase().includes(q),
    );
    const byCount = this.coloSort === 'count';
    return rows.sort((a, b) =>
      byCount ? b.count - a.count || a.best_ms - b.best_ms : a.best_ms - b.best_ms || b.count - a.count,
    );
  }

  setColoQuery(value: string) {
    this.coloQuery = value;
    this.mapResetTick++;
  }

  /* ───── 来源管理 ───── */
  sourceFilter() {
    const list = this.state?.sources || [];
    const keyword = this.srcQuery.trim().toLowerCase();
    const matches: number[] = [];
    const counts: Record<string, number> = { '': 0 };
    const families: Record<string, number> = { '': list.length, ipv4: 0, ipv6: 0 };
    list.forEach((s, i) => {
      const family = s.ipv6 ? 'ipv6' : 'ipv4';
      families[family]++;
      if (this.srcFamily && this.srcFamily !== family) return;
      if (this.srcEnabled && this.srcEnabled !== String(s.enabled)) return;
      if (keyword && ![s.name, s.url, s.label, ...(s.items || [])].join(' ').toLowerCase().includes(keyword)) return;
      counts['']++;
      counts[s.category] = (counts[s.category] || 0) + 1;
      if (!this.srcCategory || this.srcCategory === s.category) matches.push(i);
    });
    return { list, counts, families, matches };
  }

  filterSources() {
    this.srcPage = 1;
    this.srcSelected = [];
  }

  toggleSourceSelected(index: number, checked: boolean) {
    if (checked) {
      if (!this.srcSelected.includes(index)) this.srcSelected = [...this.srcSelected, index];
    } else {
      this.srcSelected = this.srcSelected.filter((i) => i !== index);
    }
  }

  setPageSourcesSelected(indices: number[], checked: boolean) {
    const next = new Set(this.srcSelected);
    for (const i of indices) {
      if (checked) next.add(i);
      else next.delete(i);
    }
    this.srcSelected = [...next];
  }

  clearSourceSelection() {
    this.srcSelected = [];
  }

  private async saveSources(list: Source[]): Promise<boolean> {
    if (this.srcSaving) return false;
    this.srcSaving = true;
    try {
      await api('/api/sources', list);
      this.srcSelected = [];
      await this.load();
      return true;
    } catch (e) {
      const msg = (e as Error).message;
      if (this.sourceDialog.open) this.sourceDialog.error = msg;
      else this.toast(msg);
      return false;
    } finally {
      this.srcSaving = false;
    }
  }

  async setSourceEnabled(index: number, enabled: boolean): Promise<boolean> {
    if (!this.state) return false;
    const list = this.state.sources.slice();
    list[index] = { ...list[index], enabled };
    return this.saveSources(list);
  }

  async batchEnabled(value: boolean) {
    if (!this.state) return;
    const count = this.srcSelected.length;
    if (!count) return;
    const selected = new Set(this.srcSelected);
    const list = this.state.sources.map((s, i) => (selected.has(i) ? { ...s, enabled: value } : s));
    if (await this.saveSources(list)) this.toast(`已${value ? '启用' : '停用'} ${count} 个来源`);
  }

  openSourceDialog(index: number) {
    const s: Partial<Source> =
      index >= 0 && this.state
        ? this.state.sources[index]
        : { name: '', category: 'third', url: '', items: [], label: '', ttl_hours: 6, ipv6: this.srcFamily === 'ipv6' };
    this.sourceDialog = {
      open: true,
      editIdx: index,
      error: '',
      name: s.name || '',
      category: (s.category || 'third') as Category,
      url: s.url || '',
      items: (s.items || []).join('\n'),
      label: s.label || '',
      ttl: String(s.ttl_hours ?? 6),
      ipv6: !!s.ipv6,
    };
  }

  closeSourceDialog() {
    this.sourceDialog.open = false;
  }

  async saveSourceDialog() {
    if (!this.state) return;
    const d = this.sourceDialog;
    const old = d.editIdx >= 0 ? this.state.sources[d.editIdx] : ({ enabled: true } as Source);
    const s: Source = {
      ...old,
      name: d.name.trim(),
      category: d.category,
      url: d.url.trim(),
      items: d.items
        .split('\n')
        .map((x) => x.trim())
        .filter(Boolean),
      label: d.label.trim(),
      ttl_hours: Number(d.ttl) || 0,
      ipv6: d.ipv6,
    };
    const list = this.state.sources.map((x) => ({ ...x }));
    if (d.editIdx >= 0) list[d.editIdx] = s;
    else list.push(s);
    if (await this.saveSources(list)) {
      this.sourceDialog.open = false;
      this.toast(d.editIdx >= 0 ? '来源已更新' : '已添加来源 ' + s.name);
    }
  }

  async deleteSourceDialog() {
    if (!this.state) return;
    const idx = this.sourceDialog.editIdx;
    if (idx < 0) return;
    if (!confirm('删除来源「' + this.state.sources[idx].name + '」？')) return;
    const list = this.state.sources.slice();
    list.splice(idx, 1);
    if (await this.saveSources(list)) this.sourceDialog.open = false;
  }

  async resetSources() {
    if (!confirm('恢复为内置来源清单？你添加和修改的来源会丢失。')) return;
    try {
      await api('/api/sources/reset', {});
      this.srcSelected = [];
      this.srcPage = 1;
      await this.load();
      this.toast('已恢复');
    } catch (e) {
      this.toast((e as Error).message);
    }
  }

  openImportDialog() {
    this.importDialog = { open: true, error: '' };
  }

  closeImportDialog() {
    this.importDialog.open = false;
  }

  async saveImportDialog() {
    try {
      await this.saveConfig(true);
      this.importDialog.open = false;
      this.toast('已保存手动导入');
    } catch (e) {
      this.importDialog.error = (e as Error).message;
    }
  }

  /* ───── 历史记录 ───── */
  async viewNetwork(id: string, run: number | null = null) {
    this.viewNet = id;
    this.viewRun = run;
    try {
      await this.load();
      this.page = 'result';
      window.scrollTo(0, 0);
    } catch (e) {
      this.viewRun = null;
      this.toast((e as Error).message);
    }
  }

  showTrend(id: string) {
    this.trendNet = id;
    this.trendFocusTick++;
  }
}

export const store = new AppStore();
