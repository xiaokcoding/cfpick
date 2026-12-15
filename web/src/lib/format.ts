import type { Config, Kind, Row } from './types';

export const CAT: Record<string, string> = {
  official: '官方段',
  third: '第三方优选',
  proxy: '反代IP',
  domain: '优选域名',
};

export const KIND: Record<string, string> = {
  official: '官方段',
  third: '第三方',
  proxy: '反代',
  domain: '域名',
  manual: '手动',
};

export const STATE_LABEL: Record<string, string> = {
  ok: '成功',
  cached: '用缓存',
  stale: '失败，用旧结果',
  failed: '失败',
  skipped: '未启用',
  builtin: '内置',
};

export function ago(ts: number, now?: number): string {
  if (!ts) return '—';
  const s = Math.max(0, (now || Date.now() / 1000) - ts);
  if (s < 90) return '刚刚';
  if (s < 3600) return Math.round(s / 60) + ' 分钟前';
  if (s < 86400) return Math.round(s / 3600) + ' 小时前';
  return Math.round(s / 86400) + ' 天前';
}

export function latCls(v: number): string {
  return v < 100 ? 'ok' : v < 200 ? 'mid' : 'bad';
}

export function addrOf(x: Row): string {
  return (x.kind !== 'domain' && x.ip.includes(':') ? '[' + x.address + ']' : x.address) + ':' + x.port;
}

export function formatSpeed(v: number): string {
  return v.toFixed(v < 1 ? 2 : 1);
}

export function rowKey(x: Row): string {
  return x.address + '|' + x.port;
}

export interface FieldDef {
  key: keyof Config;
  label: string;
  type: 'number' | 'quota' | 'bool' | 'select' | 'text' | 'list' | 'urls';
  hint?: string;
  opts?: Record<string, string>;
  step?: number;
}

export const FIELDS: Record<'g-out' | 'g-test' | 'g-score' | 'g-repeat', FieldDef[]> = {
  'g-out': [
    { key: 'total', label: '输出总条数', type: 'number' },
    { key: 'per_region', label: '每个地区最多几个 IP', type: 'quota', hint: '-1 不限，0 不选 IP，正整数限制每个地区的 IP 数量' },
    { key: 'per_seg', label: '同一个 /24 段最多几个 IP', type: 'quota', hint: '-1 不限，0 不选 IP，正整数限制每个网段的 IP 数量' },
    { key: 'domain_count', label: '优选域名名额', type: 'quota', hint: '-1 按评分不限数量，0 不选域名，正整数优先保留指定数量' },
    { key: 'proxy_count', label: '反代 IP 名额', type: 'quota', hint: '-1 按评分不限数量，0 不选反代，正整数优先保留指定数量' },
    {
      key: 'label_style',
      label: 'IP 标注样式',
      type: 'select',
      opts: { cc: '国家/地区代码（HK）', colo: '机房代码（HKG）' },
    },
    { key: 'proxy_suffix', label: '反代 IP 标注后缀', type: 'text', hint: '如 HK-反代' },
    {
      key: 'label_metrics',
      label: '标注带延迟 / 速度',
      type: 'bool',
      hint: '列表每行标注后面附带实测延迟和速度，如 #HK 45ms 12.3MB/s；没测速的只带延迟',
    },
  ],
  'g-test': [
    {
      key: 'ports',
      label: '端口',
      type: 'list',
      hint: '用逗号分隔，首个端口用于初筛（默认 443）。决赛默认比较 6 个 HTTPS 端口和 7 个未加密的 HTTP 端口。',
    },
    { key: 'regions', label: '指定地区', type: 'list', hint: '如 HK,JP,SJC；留空不限' },
    { key: 'max_latency_ms', label: '延迟上限（毫秒）', type: 'number' },
    { key: 'min_latency_ms', label: '延迟下限（毫秒）', type: 'number', hint: '低于它的当作被代理劫持的假延迟丢弃；0 表示不限' },
    { key: 'max_loss', label: '连接失败率上限（0~1）', type: 'number', step: 0.05 },
    { key: 'min_speed_mbps', label: '速度下限（MB/s）', type: 'number', hint: '默认 5，设为 0 仍需测速成功；与测速数量同时为 0 可关闭测速', step: 0.5 },
    { key: 'speed_count', label: '全量首批测速 IP 数量', type: 'number', hint: '名额不足时继续补测，日常模式优先使用有效缓存' },
    { key: 'speed_secs', label: '单个地址测速时长（秒）', type: 'number', step: 0.5 },
    { key: 'concurrency', label: '并发数', type: 'number' },
    { key: 'confirm_rounds', label: '决赛复测轮数', type: 'number', hint: '每一轮都达标才进最终列表' },
    { key: 'https_rounds', label: 'HTTPS 复测次数', type: 'number', hint: '决赛地址各再请求几次，任何一次失败就不入选；0 关闭' },
    {
      key: 'all_ports',
      label: '每个端口都测、取最优',
      type: 'bool',
      hint: '仅在「端口」栏填入多个端口时生效。关闭时每个决赛地址最多加测一个端口。来源已指定的端口保持不变',
    },
    { key: 'speed_url', label: '测速地址', type: 'text' },
    { key: 'speed_urls_extra', label: '备用测速地址', type: 'urls', hint: '逗号或空格分隔。主地址被限流或不可用时自动改用' },
    { key: 'dig_segs', label: '好段深挖', type: 'number', hint: '把延迟最低的 N 个 /24 段整段扫一遍，多挖些 IP；0 关闭' },
    {
      key: 'bind',
      label: '强制直连',
      type: 'text',
      hint: '填本机物理网卡的 IP（Linux 也可填网卡名如 eth0），探测绕开 TUN 代理；留空不绑定',
    },
    { key: 'fetch_proxy', label: '抓取来源用的代理', type: 'text', hint: '如 http://127.0.0.1:7890；留空直连。只影响抓来源，不影响测试' },
    { key: 'ipv6', label: 'IPv6', type: 'bool', hint: '打开后才测 IPv6 候选' },
    { key: 'proxy', label: '反代 IP', type: 'bool', hint: '通过验证才进结果，标注里会注明' },
  ],
  'g-score': [
    { key: 'w_speed', label: '速度', type: 'number' },
    { key: 'w_latency', label: '延迟', type: 'number' },
    { key: 'w_loss', label: '连接失败率', type: 'number' },
    { key: 'w_jitter', label: '抖动', type: 'number' },
    { key: 'w_http', label: 'HTTP 响应头耗时', type: 'number' },
  ],
  'g-repeat': [
    { key: 'quick_top', label: '复测上次优胜者的数量', type: 'number' },
    { key: 'rescan_parts', label: '后台补扫', type: 'number', hint: '每次复测顺带重扫全量的 1/N' },
    { key: 'dead_recheck_days', label: '不可用段隔几天复查', type: 'number' },
  ],
};

export const GROUP_META: Record<string, { title: string; desc: string; icon: string; fieldGroup: 'g-out' | 'g-test' | 'g-score' | 'g-repeat' }> = {
  out: { title: '输出规则', desc: '控制最终写入输出的条数与各类地址的名额。', icon: 'target', fieldGroup: 'g-out' },
  test: { title: '测试选项', desc: '配置验证域名、测试端口、筛选门槛与探测方式。', icon: 'gauge', fieldGroup: 'g-test' },
  score: {
    title: '评分权重',
    desc: '五项按权重加权评分，数字越大越看重，填 0 表示不看这一项。开启测速后，只有测速成功且达到速度下限的地址才能入选。',
    icon: 'chart',
    fieldGroup: 'g-score',
  },
  repeat: { title: '重复运行', desc: '日常复测会复用最近 24 小时内的测速记录，并顺带重扫一部分官方段。', icon: 'refresh', fieldGroup: 'g-repeat' },
};

export function latencyScale(values: number[]): { color: string; from: number; to: number }[] {
  if (!values.length) return [];
  const min = Math.round(Math.min(...values));
  const max = Math.round(Math.max(...values));
  if (min === max) return [{ color: 'fast', from: min, to: max }];
  const mid = min + Math.ceil((max - min) / 3);
  const slow = min + Math.ceil(((max - min) * 2) / 3);
  return [
    { color: 'fast', from: min, to: mid - 1 },
    { color: 'good', from: mid, to: slow - 1 },
    { color: 'slow', from: slow, to: max - 1 },
    { color: 'high', from: max, to: max },
  ].filter(({ from, to }) => from <= to);
}

export function latencyColor(scale: { color: string; from: number; to: number }[], ms: number): string {
  return scale.find(({ to }) => Math.round(ms) <= to)?.color ?? 'fast';
}
