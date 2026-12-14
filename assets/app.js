const $ = (s) => document.querySelector(s),
  $$ = (s) => [...document.querySelectorAll(s)];
const esc = (s) =>
  String(s ?? '').replace(
    /[&<>"']/g,
    (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c],
  );
let S = null,
  sortK = '',
  sortDir = 1,
  pickK = '',
  pickDir = 1,
  srcStatus = {},
  viewNet = null,
  editIdx = -1;
const dirty = new Set();
const CAT = { official: '官方段', third: '第三方优选', proxy: '反代IP', domain: '优选域名' };
const KIND = { official: '官方段', third: '第三方', proxy: '反代', domain: '域名', manual: '手动' };
const STATE = {
  ok: '成功',
  cached: '用缓存',
  stale: '失败，用旧结果',
  failed: '失败',
  skipped: '未启用',
  builtin: '内置',
};

// 键盘操作即时响应，指针操作保留按压和弹层反馈。
document.addEventListener('keydown', () => document.documentElement.toggleAttribute('data-keyboard', true), true);
document.addEventListener('pointerdown', () => document.documentElement.removeAttribute('data-keyboard'), true);

function toast(m) {
  const t = $('#toast');
  t.textContent = m;
  t.classList.add('on');
  clearTimeout(toast.h);
  toast.h = setTimeout(() => t.classList.remove('on'), 2200);
}
const TOKEN = new URLSearchParams(location.search).get('token') || sessionStorage.getItem('cfpick-token') || '';
if (TOKEN) {
  sessionStorage.setItem('cfpick-token', TOKEN);
  history.replaceState(null, '', location.pathname);
}
async function api(path, body) {
  const h = {};
  if (body !== undefined) h['content-type'] = 'application/json';
  if (TOKEN) h.authorization = 'Bearer ' + TOKEN;
  const r = await fetch(
    path,
    body === undefined ? { headers: h } : { method: 'POST', headers: h, body: JSON.stringify(body) },
  );
  const j = await r.json().catch(() => ({ error: '服务没有响应' }));
  if (!r.ok || j.error) throw new Error(j.error || 'HTTP ' + r.status);
  return j;
}
function ago(ts) {
  if (!ts) return '—';
  const s = Math.max(0, (S?.now || Date.now() / 1000) - ts);
  if (s < 90) return '刚刚';
  if (s < 3600) return Math.round(s / 60) + ' 分钟前';
  if (s < 86400) return Math.round(s / 3600) + ' 小时前';
  return Math.round(s / 86400) + ' 天前';
}

/* ───── 参数表单 ───── */
const FIELDS = {
  'g-out': [
    ['total', '输出总条数', 'number'],
    ['per_region', '每个地区最多几个 IP', 'quota', '-1 不限，0 不选 IP，正整数限制每个地区的 IP 数量'],
    ['per_seg', '同一个 /24 段最多几个 IP', 'quota', '-1 不限，0 不选 IP，正整数限制每个网段的 IP 数量'],
    ['domain_count', '优选域名名额', 'quota', '-1 按评分不限数量，0 不选域名，正整数优先保留指定数量'],
    ['proxy_count', '反代 IP 名额', 'quota', '-1 按评分不限数量，0 不选反代，正整数优先保留指定数量'],
    ['label_style', 'IP 标注样式', 'select', null, { cc: '国家/地区代码（HK）', colo: '机房代码（HKG）' }],
    ['proxy_suffix', '反代 IP 标注后缀', 'text', '如 HK-反代'],
    [
      'label_metrics',
      '标注带延迟 / 速度',
      'bool',
      '列表每行标注后面附带实测延迟和速度，如 #HK 45ms 12.3MB/s；没测速的只带延迟',
    ],
  ],
  'g-test': [
    [
      'ports',
      '端口',
      'list',
      '用逗号分隔，首个端口用于初筛（默认 443）。决赛默认比较 6 个 HTTPS 端口和 7 个未加密的 HTTP 端口。',
    ],
    ['regions', '指定地区', 'list', '如 HK,JP,SJC；留空不限'],
    ['max_latency_ms', '延迟上限（毫秒）', 'number'],
    ['min_latency_ms', '延迟下限（毫秒）', 'number', '低于它的当作被代理劫持的假延迟丢弃；0 表示不限'],
    ['max_loss', '连接失败率上限（0~1）', 'number', null, null, 0.05],
    ['min_speed_mbps', '速度下限（MB/s）', 'number', '默认 5，设为 0 仍需测速成功；与测速数量同时为 0 可关闭测速', null, 0.5],
    ['speed_count', '全量首批测速 IP 数量', 'number', '名额不足时继续补测，日常模式优先使用有效缓存'],
    ['speed_secs', '单个地址测速时长（秒）', 'number', null, null, 0.5],
    ['concurrency', '并发数', 'number'],
    ['confirm_rounds', '决赛复测轮数', 'number', '每一轮都达标才进最终列表'],
    ['https_rounds', 'HTTPS 复测次数', 'number', '决赛地址各再请求几次，任何一次失败就不入选；0 关闭'],
    ['all_ports', '每个端口都测、取最优', 'bool', '仅在「端口」栏填入多个端口时生效。关闭时每个决赛地址最多加测一个端口。来源已指定的端口保持不变'],
    ['speed_url', '测速地址', 'text'],
    ['speed_urls_extra', '备用测速地址', 'urls', '逗号或空格分隔。主地址被限流或不可用时自动改用'],
    ['dig_segs', '好段深挖', 'number', '把延迟最低的 N 个 /24 段整段扫一遍，多挖些 IP；0 关闭'],
    ['bind', '强制直连', 'text', '填本机物理网卡的 IP（Linux 也可填网卡名如 eth0），探测绕开 TUN 代理；留空不绑定'],
    ['fetch_proxy', '抓取来源用的代理', 'text', '如 http://127.0.0.1:7890；留空直连。只影响抓来源，不影响测试'],
    ['ipv6', 'IPv6', 'bool', '打开后才测 IPv6 候选'],
    ['proxy', '反代 IP', 'bool', '通过验证才进结果，标注里会注明'],
  ],
  'g-score': [
    ['w_speed', '速度', 'number', null, null, 1],
    ['w_latency', '延迟', 'number', null, null, 1],
    ['w_loss', '连接失败率', 'number', null, null, 1],
    ['w_jitter', '抖动', 'number', null, null, 1],
    ['w_http', 'HTTP 响应头耗时', 'number', null, null, 1],
  ],
  'g-repeat': [
    ['quick_top', '复测上次优胜者的数量', 'number'],
    ['rescan_parts', '后台补扫', 'number', '每次复测顺带重扫全量的 1/N'],
    ['dead_recheck_days', '不可用段隔几天复查', 'number'],
  ],
};
function buildForm() {
  for (const [gid, fs] of Object.entries(FIELDS)) {
    $('#' + gid).innerHTML = fs
      .map(([k, label, type, hint, opts, step]) => {
        const id = 'c-' + k,
          small = hint ? `<small id="${id}-hint">${esc(hint)}</small>` : '';
        if (type === 'bool')
          return `<div class="f chk"><label><input type="checkbox" id="${id}">${esc(label)}</label>${small}</div>`;
        if (type === 'select')
          return `<div class="f"><label for="${id}">${esc(label)}</label><select id="${id}">${Object.entries(opts)
            .map(([v, t]) => `<option value="${v}">${esc(t)}</option>`)
            .join('')}</select>${small}</div>`;
        const attrs = type === 'number' || type === 'quota'
          ? `type="number" min="${type === 'quota' ? -1 : 0}" step="${step || 1}"`
          : 'spellcheck="false"';
        return `<div class="f"><label for="${id}">${esc(label)}</label><input id="${id}" ${attrs}>${small}</div>`;
      })
      .join('');
    for (const hint of $$('#' + gid + ' small')) {
      hint.parentElement.querySelector('input,select').setAttribute('aria-describedby', hint.id);
    }
  }
}
function fillForm(c) {
  // 用户改过、还没保存的字段，刷新时不要冲掉
  for (const fs of Object.values(FIELDS))
    for (const [k, , type] of fs) {
      const el = $('#c-' + k);
      if (dirty.has('c-' + k)) continue;
      if (type === 'bool') el.checked = !!c[k];
      else if (type === 'list') el.value = (c[k] || []).join(',');
      else if (type === 'urls') el.value = (c[k] || []).join(', ');
      else el.value = c[k];
      el.dataset.saved = fieldValue(el);
    }
  updateUnsaved();
  if (!dirty.has('domain')) $('#domain').value = c.domain || '';
  if (!dirty.has('manual')) $('#manual').value = (c.manual || []).join('\n');
}
function fieldValue(el) {
  return el.type === 'checkbox' ? String(el.checked) : el.value;
}
function updateUnsaved() {
  $('#unsaved').classList.toggle('hide', ![...dirty].some((key) => key.startsWith('c-')));
}
for (const ev of ['input', 'change'])
  document.addEventListener(ev, (e) => {
    const id = e.target && e.target.id;
    if (id && (id.startsWith('c-') || id === 'domain' || id === 'manual')) {
      if (id.startsWith('c-') && fieldValue(e.target) === e.target.dataset.saved) dirty.delete(id);
      else dirty.add(id);
      updateUnsaved();
    }
  });
function readForm() {
  const c = { ...S.config };
  for (const fs of Object.values(FIELDS))
    for (const [k, , type] of fs) {
      const el = $('#c-' + k);
      if (type === 'bool') c[k] = el.checked;
      else if (k === 'max_loss' && !(el.value !== '' && Number(el.value) >= 0 && Number(el.value) <= 1))
        throw new Error('连接失败率上限要填 0 到 1 之间的数，如 0.25');
      else if (k === 'ports' && !el.value.trim()) throw new Error('至少要填一个端口');
      else if (type === 'quota') {
        const v = el.valueAsNumber;
        if (!Number.isInteger(v) || v < -1 || v > 2147483647)
          throw new Error('「' + el.labels[0].textContent + '」请填 -1 或 0 到 2147483647 之间的整数');
        c[k] = v;
      } else if (type === 'number') {
        const v = Number(el.value);
        if (el.value === '' || isNaN(v) || v < 0)
          throw new Error('「' + el.closest('.f').querySelector('label').textContent + '」要填不小于 0 的数字');
        c[k] = v;
      } else if (type === 'urls') c[k] = el.value.split(/[,，\s]+/).filter(Boolean);
      else if (type === 'list') {
        const a = el.value.split(/[,，\s]+/).filter(Boolean);
        c[k] = k === 'ports' ? a.map(Number) : a.map((x) => x.toUpperCase());
        if (k === 'ports' && c[k].some((p) => !(p > 0 && p < 65536))) throw new Error('端口格式不对');
      } else c[k] = el.value.trim();
    }
  if (!(c.w_speed + c.w_latency + c.w_loss + c.w_jitter + c.w_http > 0)) throw new Error('评分权重不能全是 0');
  c.domain = $('#domain').value.trim();
  c.manual = $('#manual')
    .value.split('\n')
    .map((x) => x.trim())
    .filter(Boolean);
  return c;
}
async function saveConfig(quiet) {
  await domainSave;
  const c = readForm();
  await api('/api/config', c);
  dirty.clear();
  await load();
  if (!quiet) toast('已保存');
}

// 分页只影响可见数据。复制、导出和汇总仍使用完整列表。
function createPager(id, render, sizes = [10, 20, 50]) {
  const el = document.getElementById(id);
  let current = 1,
    size = sizes[0];
  function go(page) {
    current = page;
    render();
    const top = el.closest('.card');
    if (top.getBoundingClientRect().top < 0) top.scrollIntoView({ block: 'start' });
  }
  el.onclick = (e) => {
    const target = e.target.closest('[data-page-number]');
    if (target) go(Number(target.dataset.pageNumber));
  };
  el.onchange = (e) => {
    size = Number(e.target.value);
    go(1);
  };
  return {
    reset() {
      current = 1;
    },
    get offset() {
      return (current - 1) * size;
    },
    slice(rows) {
      const total = rows.length;
      const pages = Math.max(1, Math.ceil(total / size));
      current = Math.min(current, pages);
      el.hidden = total <= sizes[0];
      const start = this.offset;
      const button = (page, label) =>
        `<button class="sm" data-page-number="${page}" ${page === current ? 'aria-current="page"' : ''} ${page < 1 || page > pages ? 'disabled' : ''}>${label}</button>`;
      const numbers = new Set([1, current - 1, current, current + 1, pages]);
      let last = 0;
      let links = '';
      for (const n of numbers) {
        if (n < 1 || n > pages) continue;
        if (last && n > last + 1) links += '<span>…</span>';
        links += button(n, n);
        last = n;
      }
      el.innerHTML = `<span role="status">第 ${start + 1}–${Math.min(start + size, total)} 条，共 ${total} 条</span>
        <select aria-label="每页条数">${sizes.map((n) => `<option value="${n}" ${size === n ? 'selected' : ''}>${n} 条 / 页</option>`).join('')}</select>
        <div class="page-buttons">${button(current - 1, '上一页')}${links}${button(current + 1, '下一页')}</div>`;
      return rows.slice(start, start + size);
    },
  };
}
const pickPager = createPager('pick-pages', renderPicked);
const allPager = createPager('all-pages', renderRows);
const coloScroll = $('#colo-scroll');
const sourcePager = createPager('src-pages', renderSources, [12, 24, 48]);

for (const tab of $$('#result-nav button')) {
  tab.onclick = () => {
    for (const other of $$('#result-nav button')) {
      other.setAttribute('aria-pressed', other === tab);
      document.getElementById(other.getAttribute('aria-controls')).classList.toggle('hide', other !== tab);
    }
    if (tab.getAttribute('aria-controls') === 'colocard') loadMap();
  };
}

// 坐标和底图使用相同的等距圆柱投影，范围见 scripts/build_map.py。
const viewport = $('#geo-viewport');
const plane = $('.map-plane');
const tip = $('#geo-tip');
const pinByCode = new Map();
const landByRegion = new Map();
const regionNames = Intl.DisplayNames && new Intl.DisplayNames('zh-CN', { type: 'region' });
let locations = null;
let mapLoading = false;
let zoom = 1,
  panX = 0,
  panY = 0;

async function loadMap() {
  if (locations || mapLoading) return;
  mapLoading = true;
  try {
    const response = await fetch('/map.json');
    if (!response.ok) throw new Error(response.status);
    const data = await response.json();
    const land = $('#land');
    for (const [cc, d] of Object.entries(data.land)) {
      const path = document.createElementNS(land.namespaceURI, 'path');
      path.dataset.cc = cc;
      path.setAttribute('d', d);
      path.setAttribute('vector-effect', 'non-scaling-stroke');
      landByRegion.set(cc, path);
    }
    land.replaceChildren(...landByRegion.values());
    locations = new Map(Object.entries(data.locations));
    renderColos();
  } catch {
    $('#geo-status').textContent = '底图加载失败，可使用机房列表';
  } finally {
    mapLoading = false;
  }
}

function clearHighlight() {
  tip.classList.add('hide');
  for (const el of $$('#colocard .highlight')) el.classList.remove('highlight');
}

function highlight(code) {
  clearHighlight();
  const pin = pinByCode.get(code);
  if (!pin) return;
  pin.classList.add('highlight');
  const row = $$('#colos button').find((b) => b.dataset.colo === code);
  row?.classList.add('highlight');
  const box = viewport.getBoundingClientRect(),
    dot = pin.getBoundingClientRect();
  const x = dot.left + dot.width / 2 - box.left,
    y = dot.top - box.top;
  if (x < 0 || x > box.width || y + dot.height < 0 || y > box.height) return;
  showTip(box, x, y, dot.height, pin.dataset);
}

function showTip(box, x, y, height, { place, metrics, color }) {
  if (tip.classList.contains('hide')) {
    tip.innerHTML = `<b>${esc(place)}</b><small>${esc(metrics)}</small>`;
    tip.className = color;
  }
  tip.style.left = Math.max(5, Math.min(x - tip.offsetWidth / 2, box.width - tip.offsetWidth - 5)) + 'px';
  tip.style.top = (y > tip.offsetHeight + 10 ? y - tip.offsetHeight - 8 : y + height + 8) + 'px';
}

$('#land').onpointermove = (e) => {
  if (!e.target.dataset.metrics || drag) return;
  const box = viewport.getBoundingClientRect();
  showTip(box, e.clientX - box.left, e.clientY - box.top, 8, e.target.dataset);
};
$('#land').onpointerout = clearHighlight;

for (const group of [$('#markers'), $('#colos')]) {
  group.onpointerover = group.onfocusin = (e) => {
    const b = e.target.closest('[data-colo]');
    if (b) highlight(b.dataset.colo);
  };
  group.onpointerout = group.onfocusout = clearHighlight;
}

function moveMap(scale, x, y) {
  clearHighlight();
  zoom = scale;
  panX = Math.min(0, Math.max(1 - zoom, x));
  panY = Math.min(0, Math.max(1 - zoom, y));
  plane.style.transform = `translate(${panX * 100}%,${panY * 100}%) scale(${zoom})`;
  plane.style.setProperty('--inverse', 1 / zoom);
  viewport.classList.toggle('zoomed', zoom > 1);
  $('#geo-in').disabled = zoom >= 12;
  $('#geo-out').disabled = zoom <= 1;
}

function zoomAt(factor, x = 0.5, y = 0.5) {
  const next = Math.max(1, Math.min(12, zoom * factor));
  moveMap(next, x - ((x - panX) * next) / zoom, y - ((y - panY) * next) / zoom);
}
$('#geo-in').onclick = () => zoomAt(1.6);
$('#geo-out').onclick = () => zoomAt(1 / 1.6);
$('#geo-reset').onclick = () => moveMap(1, 0, 0);
plane.onclick = (e) => {
  if (zoom !== 1 || e.target.closest('.pin')) return;
  const rect = viewport.getBoundingClientRect();
  zoomAt(2.5, (e.clientX - rect.left) / rect.width, (e.clientY - rect.top) / rect.height);
};
moveMap(1, 0, 0);

let drag = null;
plane.onpointerdown = (e) => {
  if (zoom === 1 || e.button !== 0 || !e.isPrimary) return;
  drag = { id: e.pointerId, x: e.clientX, y: e.clientY, panX, panY };
};
plane.onpointermove = (e) => {
  if (drag?.id !== e.pointerId) return;
  const dx = e.clientX - drag.x,
    dy = e.clientY - drag.y;
  if (!plane.hasPointerCapture(e.pointerId)) {
    if (Math.hypot(dx, dy) < 4) return;
    plane.setPointerCapture(e.pointerId);
  }
  moveMap(zoom, drag.panX + dx / viewport.clientWidth, drag.panY + dy / viewport.clientHeight);
};
plane.onpointerup =
  plane.onpointercancel =
  plane.onlostpointercapture =
    () => {
      drag = null;
    };

// 按显示的整数毫秒比较。并列最高归为一档，只有一个延迟值时不区分快慢。
function latencyScale(values) {
  if (!values.length) return [];
  const min = Math.round(Math.min(...values));
  const max = Math.round(Math.max(...values));
  if (min === max) return [{ color: 'fast', from: min, to: max }];
  const mid = min + Math.ceil((max - min) / 3);
  const slow = min + Math.ceil((max - min) * 2 / 3);
  return [
    { color: 'fast', from: min, to: mid - 1 },
    { color: 'good', from: mid, to: slow - 1 },
    { color: 'slow', from: slow, to: max - 1 },
    { color: 'high', from: max, to: max },
  ].filter(({ from, to }) => from <= to);
}
function latencyColor(scale, ms) {
  return scale.find(({ to }) => Math.round(ms) <= to).color;
}
function renderMarkers(rows, selected, maxCount, roomScale) {
  if (!locations) return;
  clearHighlight();
  const markers = $('#markers');
  markers.replaceChildren();
  pinByCode.clear();
  const regions = new Map();
  // 大圆先画，数值相差几个数量级时也要让小机房可见。
  for (const c of [...rows].sort((a, b) => b.count - a.count)) {
    const point = locations.get(c.colo);
    if (!point) continue;
    const [lon, lat, city] = point;
    const pin = document.createElement('button');
    const region = regions.get(c.cc) || { best: Infinity, rooms: 0, ips: 0 };
    region.best = Math.min(region.best, c.best_ms);
    region.rooms++;
    region.ips += c.count;
    regions.set(c.cc, region);
    pin.className = 'pin';
    pin.dataset.colo = c.colo;
    pin.dataset.color = latencyColor(roomScale, c.best_ms);
    pin.dataset.place = [c.colo, city, c.cc].filter(Boolean).join(' · ');
    pin.dataset.metrics = `可用 IP ${c.count.toLocaleString()} · 最低延迟 ${c.best_ms.toFixed(0)} ms`;
    pin.setAttribute('aria-label', pin.dataset.place + ' ' + pin.dataset.metrics);
    pin.setAttribute('aria-pressed', selected.has(c.colo));
    // 右侧列表提供完整的键盘操作，避免 Tab 键逐一遍历数百个点。
    pin.tabIndex = -1;
    pin.style.left = ((lon + 180) / 360) * 100 + '%';
    pin.style.top = ((86 - lat) / 146) * 100 + '%';
    const ratio = Math.log1p(c.count) / Math.log1p(maxCount);
    pin.style.setProperty('--diameter', 6 + ratio * 14 + 'px');
    markers.appendChild(pin);
    pinByCode.set(c.colo, pin);
  }
  const regionScale = latencyScale(
    [...regions].filter(([cc]) => landByRegion.has(cc)).map(([, region]) => region.best),
  );
  $('#latency-key').innerHTML = '<b>地区最低延迟 (ms)</b>' + regionScale
    .map(({ color, from, to }) =>
      `<span class="${color}">${color === 'high' ? '最高 ' : ''}${from === to ? to : from + '–' + to}</span>`,
    )
    .join('');
  for (const [cc, path] of landByRegion) {
    const region = regions.get(cc);
    if (!region) {
      path.removeAttribute('class');
      delete path.dataset.metrics;
      continue;
    }
    path.dataset.color = latencyColor(regionScale, region.best);
    path.setAttribute('class', path.dataset.color);
    path.dataset.place = regionNames && cc.length === 2 ? `${regionNames.of(cc)} · ${cc}` : cc;
    path.dataset.metrics = `${region.rooms} 个机房 · 可用 IP ${region.ips.toLocaleString()} · 最低延迟 ${region.best.toFixed(0)} ms`;
  }
  const missing = rows.length - pinByCode.size;
  $('#geo-status').textContent = rows.length
    ? `已标注 ${pinByCode.size} 个机房${missing ? ' · ' + missing + ' 个未定位' : ''}`
    : '没有匹配的机房';
}

function renderColos() {
  const data = S.result?.colos || [];
  $('#colon').textContent = data.length;
  const selected = new Set(S.config.regions || []);
  $('#regnow').innerHTML = selected.size
    ? '<span>已指定</span>' +
      [...selected]
        .map(
          (code) =>
            `<button class="sm" data-colo="${esc(code)}" aria-label="移除 ${esc(code)}">${esc(code)} ×</button>`,
        )
        .join('')
    : '<span>当前不限地区</span>';
  const query = $('#colo-query').value.trim().toUpperCase();
  const byCount = $('#colo-sort').value === 'count';
  const rows = data
    .filter((c) => [c.colo, c.cc, locations?.get(c.colo)?.[2]].join(' ').toUpperCase().includes(query))
    .sort((a, b) =>
      byCount ? b.count - a.count || a.best_ms - b.best_ms : a.best_ms - b.best_ms || b.count - a.count,
    );
  const roomScale = latencyScale(rows.map((c) => c.best_ms));
  renderMarkers(rows, selected, Math.max(1, ...data.map((c) => c.count)), roomScale);
  $('#colos').innerHTML =
    rows
      .map(
        (c) => `
    <button class="colo-row" data-colo="${esc(c.colo)}" aria-pressed="${selected.has(c.colo)}">
      <span class="colo-name"><span class="tick">✓</span><b>${esc(c.colo)}</b> <small>${esc(c.cc)}</small></span>
      <span>${c.count.toLocaleString()}</span>
      <span class="colo-ms ${latencyColor(roomScale, c.best_ms)}">${c.best_ms.toFixed(0)} ms</span>
    </button>`,
      )
      .join('') || '<p class="empty">没有匹配的机房</p>';
}
for (const input of [$('#colo-query'), $('#colo-sort')]) {
  input.oninput = () => {
    if (input.id === 'colo-query') moveMap(1, 0, 0);
    renderColos();
    coloScroll.scrollTop = 0;
  };
}

/* ───── 渲染 ───── */
let loadId = 0;
async function load() {
  const id = ++loadId;
  const state = await api('/api/state' + (viewNet ? '?network=' + encodeURIComponent(viewNet) : ''));
  if (id !== loadId) return;
  if (S?.result?.started !== state.result?.started || S?.result?.network.id !== state.result?.network.id) {
    pickPager.reset();
    allPager.reset();
    coloScroll.scrollTop = 0;
    moveMap(1, 0, 0);
    $('#result-nav button').click();
  }
  S = state;
  fillForm(S.config);
  $('#source-count').textContent = S.sources.filter((s) => s.enabled).length + ' 个';
  const ports = S.config.ports;
  $('#ports').title = ports.join(', ');
  $('#ports').textContent = ports.length === 1 ? ports[0] : ports.length + ' 个';
  $('#total').textContent = S.config.total + ' 条';
  $('#ver').textContent = 'v' + S.version;
  $('#datadir').title = $('#datadir').textContent = '数据目录：' + S.data_dir;
  if (!S.running) srcStatus = Object.fromEntries((S.result?.sources || []).map((s) => [s.name, s]));
  renderResult();
  renderSources();
  renderHistory();
  setRunning(S.running);
}
function renderAlerts(extra) {
  const w = [...(S?.result?.warnings || [])];
  $('#alerts').innerHTML =
    (extra ? `<div class="err">${esc(extra)}</div>` : '') +
    w.map((x) => `<div class="warn">⚠ ${esc(x)}</div>`).join('');
}
function renderResult() {
  const r = S.result;
  $('#hasresult').classList.toggle('hide', !r);
  $('#t-result').classList.toggle('populated', !!r);
  renderAlerts();
  if (!r) {
    renderMetrics();
    $('#netinfo').textContent = '';
    return;
  }
  const n = r.network;
  $('#netinfo').textContent =
    `${n.name}${n.ip ? ' · 出口 ' + n.ip : ''}${n.location ? ' · ' + n.location : ''}`;
  renderPicked();
  $('#resmeta').textContent =
    `${ago(r.started)} · ${r.mode === 'full' ? '全量扫描' : '日常复测'} · 验证域名 ${r.verify_host}`;
  const q = (viewNet ? '&network=' + encodeURIComponent(viewNet) : '') + (TOKEN ? '&token=' + TOKEN : '');
  $('#dltxt').href = '/api/export?format=txt' + q;
  $('#dlcsv').href = '/api/export?format=csv&all=1' + q;
  const st = r.stats;
  $('#stats').innerHTML =
    `<span>候选 <b>${st.candidates}</b></span><span>TCP 通 <b>${st.tcp_ok}</b></span><span>真正可用 <b>${st.verified}</b></span><span>进决赛 <b>${st.finalists}</b></span><span>已测速 <b>${st.speed_tested}</b></span><span>官方段 <b>${st.segs_scanned}</b>/${st.segs_total}（跳过已知不可用 ${st.segs_skipped_dead}）</span>`;
  const ccs = [...new Set(r.rows.map((x) => x.cc).filter(Boolean))].sort(),
    cur = $('#fcc').value;
  $('#fcc').innerHTML = '<option value="">全部地区</option>' + ccs.map((c) => `<option>${esc(c)}</option>`).join('');
  $('#fcc').value = ccs.includes(cur) ? cur : '';
  $('#alln').textContent = r.rows.length;
  renderColos();
  renderRows();
}
const latCls = (v) => (v < 100 ? 'ok' : v < 200 ? 'mid' : 'bad');
const addrOf = (x) => (x.kind !== 'domain' && x.ip.includes(':') ? '[' + x.address + ']' : x.address) + ':' + x.port;
const formatSpeed = (v) => v.toFixed(v < 1 ? 2 : 1);
function renderMetrics(rows = [], sp = []) {
  const avg = (a) => (a.length ? a.reduce((s, v) => s + v, 0) / a.length : null);
  const lat = rows.map((x) => x.latency_ms),
    st = S.result?.stats;
  const kpi = (icon, t, v, u, e) =>
    `<div class="kpi">
      <span><svg class="icon" aria-hidden="true"><use href="#i-${icon}"/></svg>${t}</span>
      <b>${v}<small>${u}</small></b><em>${e}</em>
    </div>`;
  if (!st) {
    $('#kpis').innerHTML =
      kpi('target', '入选条数', '—', '/ ' + S.config.total, '') +
      kpi('pulse', '平均延迟', '—', 'ms', '') +
      kpi('gauge', '平均速度', '—', 'MB/s', '') +
      kpi('check', '达标地址', '—', '个', '') +
      kpi('history', '本次用时', '—', '秒', '');
    return;
  }
  $('#kpis').innerHTML =
    kpi(
      'target',
      '入选条数',
      rows.length,
      '/ ' + S.config.total,
      `域名 ${rows.filter((x) => x.kind === 'domain').length} · 反代 ${rows.filter((x) => x.proxy).length}`,
    ) +
    kpi(
      'pulse',
      '平均延迟',
      lat.length ? avg(lat).toFixed(0) : '—',
      'ms',
      lat.length ? `最低 ${Math.min(...lat).toFixed(0)} ms` : '',
    ) +
    kpi(
      'gauge',
      '平均速度',
      sp.length ? formatSpeed(avg(sp)) : '—',
      'MB/s',
      sp.length ? `最高 ${formatSpeed(Math.max(...sp))} · 已测 ${sp.length} 条` : '还没有测速',
    ) +
    kpi('check', '达标地址', S.result.rows.filter((x) => x.stable).length, '个', `决赛 ${st.finalists} · 可用 ${st.verified}`) +
    kpi('history', '本次用时', Math.round(S.result.secs), '秒', `候选 ${st.candidates}`);
}
function renderPicked() {
  const r = S.result,
    c = S.config,
    all = S.list ? S.list.split('\n') : [];
  const by = new Map(r.rows.map((x) => [x.address + '|' + x.port, x]));
  let rows = S.picked.map((k) => by.get(k)),
    lines = all;
  if (pickK) {
    // 表格、文本和复制的顺序一起变；没有数值的排最后。
    const o = rows
      .map((_, i) => i)
      .filter((i) => rows[i])
      .sort((a, b) => {
        const x = rows[a][pickK],
          y = rows[b][pickK];
        return x == null ? (y == null ? 0 : 1) : y == null ? -1 : (x - y) * pickDir;
      });
    lines = o.map((i) => all[i]).filter(Boolean);
    rows = o.map((i) => rows[i]);
  } else rows = rows.filter(Boolean);
  const sp = rows.map((x) => x.speed_mbps).filter((v) => v != null),
    maxSp = Math.max(1, ...sp);
  renderMetrics(rows, sp);
  $('#listn').textContent = rows.length;
  $('#copy span').textContent = '复制全部 ' + lines.length + ' 条';
  $('#copy').disabled = !lines.length;
  $('#metrics').checked = !!c.label_metrics;
  $('#list').value = lines.join('\n');
  $('#pick tbody').innerHTML =
    pickPager
      .slice(rows)
      .map((x, index) => {
        const i = pickPager.offset + index;
        const s =
          x.speed_mbps != null
            ? `<span class="spd">${formatSpeed(x.speed_mbps)} MB/s<i><u style="width:${Math.min(100, (x.speed_mbps / maxSp) * 100)}%"></u></i></span>`
            : `<span class="mute"${x.speed_err ? ` title="${esc(x.speed_err)}"` : ''}>${x.speed_err ? '失败' : '未测'}</span>`;
        return `<tr><td class="r mute">${i + 1}</td>
      <td class="mono addr" data-cp="${i}" title="点击复制这一条">${esc(addrOf(x))}</td>
      <td>${esc(x.label)}</td>
      <td><span class="chip ${x.proxy ? 'px' : ''}">${esc(x.proxy ? '反代' : KIND[x.kind] || x.kind)}</span></td>
      <td>${esc(x.colo)} <span class="mute">${esc(x.cc)}</span></td>
      <td class="r"><span class="chip lat ${latCls(x.latency_ms)}">${x.latency_ms.toFixed(0)} ms</span></td>
      <td class="r mute">${(x.jitter_ms || 0).toFixed(1)} ms</td>
      <td class="r">${s}</td>
      <td class="r">${x.score.toFixed(0)}</td>
      <td class="r"><button class="sm ghost" data-cp="${i}">复制</button></td></tr>`;
      })
      .join('') || '<tr><td colspan="10" class="mute">没有入选的地址</td></tr>';
  renderPicked.lines = lines;
  const short =
    rows.length < c.total
      ? `目标 ${c.total} 条，只有 ${rows.length} 条达标入选：可在「参数设置」里放宽延迟上限、同段 / 地区上限，或用「全量扫描」重测。`
      : '';
  $('#listhint').textContent = short || '点击地址可单独复制，复制全部会包含所有分页的入选地址。';
}
async function copyText(t) {
  try {
    await navigator.clipboard.writeText(t);
  } catch (_) {
    const a = document.createElement('textarea');
    a.value = t;
    document.body.appendChild(a);
    a.select();
    document.execCommand('copy');
    a.remove();
  }
}
function renderRows() {
  const r = S.result;
  if (!r) return;
  const q = $('#q').value.trim().toLowerCase(),
    fk = $('#fkind').value,
    fc = $('#fcc').value,
    fs = $('#fstable').checked;
  const picked = new Set(S.picked);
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
  if (sortK)
    rows = [...rows].sort((a, b) => {
      let x = a[sortK],
        y = b[sortK];
      if (x == null && y == null) return 0;
      if (x == null) return 1;
      if (y == null) return -1;
      return (typeof x === 'string' ? x.localeCompare(y) : x - y) * sortDir;
    });
  $('#rown').textContent = `匹配 ${rows.length} / ${r.rows.length} 条`;
  $('#tbl tbody').innerHTML =
    allPager
      .slice(rows)
      .map((x, i) => {
        const key = x.address + '|' + x.port;
        const speedInfo =
          (x.speed_source || '旧记录未保存测速地址') +
          (x.speed_at ? '；记录时间 ' + new Date(x.speed_at * 1000).toLocaleString() : '') +
          (x.speed_bytes
            ? '；有效样本 ' +
              (x.speed_bytes / 1048576).toFixed(2) +
              ' MiB / ' +
              x.speed_secs.toFixed(2) +
              ' 秒；结束方式 ' +
              (x.speed_end || '未知')
            : '');
        const sp =
          x.speed_mbps != null
            ? `<span title="${esc(speedInfo)}">${formatSpeed(x.speed_mbps)} MB/s</span>`
            : x.speed_err
              ? `<span class="mute" title="${esc(x.speed_err)}">失败</span>`
              : '<span class="mute">未测</span>';
        const dom =
          x.kind === 'domain'
            ? `<span class="mute" title="要求所有纳入检测的解析端点都通过 HTTP 验证；延迟为端点均值，测速使用延迟最佳的代表端点"> 端点 ${x.resolved_ok}/${x.resolved} 可用</span>`
            : '';
        return `<tr class="${x.stable ? '' : 'off'}">
      <td>${picked.has(key) ? '<span class="chip ok">入选</span>' : x.stable ? '<span class="chip">达标</span>' : x.extra ? '备选' : '未达标'}</td>
      <td class="mono">${esc(addrOf(x))}</td>
      <td>${esc(x.label)}</td>
      <td><span class="chip ${x.proxy ? 'px' : ''}">${esc(x.proxy ? '反代' : KIND[x.kind] || x.kind)}</span></td>
      <td>${esc(x.colo)} <span class="mute">${esc(x.cc)}</span></td>
      <td class="r"><span class="chip lat ${latCls(x.latency_ms)}">${x.latency_ms.toFixed(0)} ms</span></td>
      <td class="r">${x.extra ? '' : (x.loss * 100).toFixed(0) + '%'}</td>
      <td class="r">${x.extra ? '' : (x.jitter_ms || 0).toFixed(1) + ' ms'}</td>
      <td class="r">${x.http_ms != null ? x.http_ms.toFixed(0) + ' ms' : ''}</td>
      <td class="r">${sp}</td>
      <td class="r">${x.extra ? '' : x.score.toFixed(0)}</td>
      <td class="r">${x.streak} 次</td>
      <td class="r"><button class="sm ghost" aria-expanded="false" aria-controls="detail-${i}">展开</button></td></tr>
      <tr class="hide detail" id="detail-${i}"><td colspan="13">
        <div><b>来源</b> ${esc(x.sources.join('、') || '—')}</div>
        <div><b>备注</b> ${esc(x.note || (x.unstable_seg ? '所在段不稳定' : '—'))} ${dom}</div>
        <div><b>测速</b> ${esc(x.speed_err || (x.speed_mbps != null ? speedInfo : '未测'))}</div>
      </td></tr>`;
      })
      .join('') || '<tr><td colspan="13" class="mute">没有符合条件的行</td></tr>';
}
$('#tbl').onclick = (e) => {
  const button = e.target.closest('button[aria-expanded]');
  if (!button) return;
  const open = button.getAttribute('aria-expanded') === 'false';
  button.setAttribute('aria-expanded', open);
  button.textContent = open ? '收起' : '展开';
  document.getElementById(button.getAttribute('aria-controls')).classList.toggle('hide', !open);
};
const sourceQuery = $('#src-query');
const enabled = $('#src-enabled');
let sourceCategory = '',
  sourceFamily = 'ipv4';
let pageSources = [];
const selectedSources = new Set();

function filterSources() {
  sourcePager.reset();
  selectedSources.clear();
  renderSources();
}
sourceQuery.oninput = enabled.oninput = filterSources;
$('#source-families').onclick = (e) => {
  const button = e.target.closest('[data-family]');
  if (!button || button.dataset.family === sourceFamily) return;
  sourceFamily = button.dataset.family;
  filterSources();
};
$('#source-categories').onclick = (e) => {
  const button = e.target.closest('[data-category]');
  if (!button) return;
  sourceCategory = button.dataset.category;
  filterSources();
};

function updateSelection() {
  const n = selectedSources.size;
  $('#selected-count').textContent = '已选 ' + n + ' 个';
  $('#batch').classList.toggle('hide', !n);
  const count = pageSources.filter((i) => selectedSources.has(i)).length;
  const all = $('#src-page-select');
  all.disabled = !pageSources.length;
  all.indeterminate = count > 0 && count < pageSources.length;
  all.checked = count > 0 && count === pageSources.length;
  for (const box of $$('#source-grid [data-select]')) {
    box.checked = selectedSources.has(+box.dataset.select);
    box.closest('.source').classList.toggle('selected', box.checked);
  }
}
$('#src-page-select').onchange = (e) => {
  for (const i of pageSources) {
    if (e.target.checked) selectedSources.add(i);
    else selectedSources.delete(i);
  }
  updateSelection();
};
$('#batch-clear').onclick = () => {
  selectedSources.clear();
  updateSelection();
};

function renderSources() {
  if (!S) return;
  const list = S.sources;
  const keyword = sourceQuery.value.trim().toLowerCase();
  const matches = [];
  const counts = { '': 0 };
  const families = { '': list.length, ipv4: 0, ipv6: 0 };
  list.forEach((s, i) => {
    const family = s.ipv6 ? 'ipv6' : 'ipv4';
    families[family]++;
    if (sourceFamily && sourceFamily !== family) return;
    if (enabled.value && enabled.value !== String(s.enabled)) return;
    if (keyword && ![s.name, s.url, s.label, ...(s.items || [])].join(' ').toLowerCase().includes(keyword)) return;
    counts['']++;
    counts[s.category] = (counts[s.category] || 0) + 1;
    if (!sourceCategory || sourceCategory === s.category) matches.push(i);
  });
  $('#srcn').textContent = `共 ${list.length} 个，启用 ${list.filter((s) => s.enabled).length} 个`;
  for (const button of $$('#source-families button')) {
    const family = button.dataset.family;
    button.setAttribute('aria-pressed', family === sourceFamily);
    button.querySelector('span').textContent = families[family];
  }
  const categoryFocus = document.activeElement?.dataset?.category;
  $('#source-categories').innerHTML = Object.entries({ '': '全部来源', ...CAT })
    .map(
      ([key, label]) =>
        `<button data-category="${key}" aria-pressed="${key === sourceCategory}">${label}<span>${counts[key] || 0}</span></button>`,
    )
    .join('');
  if (categoryFocus !== undefined)
    $(`#source-categories [data-category="${categoryFocus}"]`)?.focus({ preventScroll: true });
  $('#src-matches').textContent = matches.length === families[sourceFamily] ? '' : matches.length + ' 个匹配';
  pageSources = sourcePager.slice(matches);
  $('#source-grid').innerHTML =
    pageSources
      .map((i) => {
        const s = list[i],
          st = srcStatus[s.name];
        const color = !st || st.state === 'skipped' ? '' : ['failed', 'stale'].includes(st.state) ? 'bad' : 'ok';
        const summary = s.url || (s.items || []).join('、');
        const count = st ? st.count : s.items?.length;
        const status = st ? STATE[st.state] || st.state : s.url ? '待抓取' : '内置';
        return `<article class="source">
      <input type="checkbox" aria-label="选择 ${esc(s.name)}" data-select="${i}">
      <div class="source-main">
        <button class="source-title" data-ed="${i}" title="编辑 ${esc(s.name)}">${esc(s.name)}</button>
        <div class="source-url mono" title="${esc(summary.slice(0, 320))}">${esc(summary.slice(0, 320))}</div>
      </div>
      <div class="source-kind">
        <span class="chip ${s.category}">${CAT[s.category]}</span>
        ${s.ipv6 ? '<span class="chip">IPv6</span>' : ''}
      </div>
      <div class="source-cache">${s.url ? s.ttl_hours + ' 小时' : '内置清单'}
        <small>${count == null ? '' : count + ' 项'}</small>
      </div>
      <div class="source-state">
        <span class="chip ${color}" title="${esc(st?.error)}">${esc(status)}</span>
        <small>${st?.fetched_at ? ago(st.fetched_at) : ''}</small>
      </div>
      <input type="checkbox" role="switch" aria-label="启用 ${esc(s.name)}" data-en="${i}" ${s.enabled ? 'checked' : ''}>
      <button class="sm ghost edit" data-ed="${i}" aria-label="编辑来源 ${esc(s.name)}">
        <svg class="icon" aria-hidden="true"><use href="#i-edit" /></svg>
      </button>
    </article>`;
      })
      .join('') || '<p class="empty">没有匹配的来源</p>';
  updateSelection();
}
function renderHistory() {
  const empty = !S.networks.length;
  $('#no-history').classList.toggle('hide', !empty);
  $('#histtbl').closest('.card').classList.toggle('hide', empty);
  $('#trend').closest('.card').classList.toggle('hide', empty);
  if (empty) return;
  $('#histtbl tbody').innerHTML = S.networks
    .map(
      (n) => `<tr><td>${esc(n.name)} <span class="mute">${esc(n.id)}</span></td><td>${ago(n.last_run)}</td>
    <td>${n.mode === 'full' ? '全量扫描' : n.mode === 'quick' ? '日常复测' : '—'}</td><td class="r">${n.stable}</td><td class="r">${n.segs}</td><td>${ago(n.last_full)}</td>
    <td><button class="sm" data-net="${esc(n.id)}">查看结果</button> <button class="sm" data-trend="${esc(n.id)}">走势</button></td></tr>`,
    )
    .join('');
  renderTrend();
}
let trendNet = null;
function chart(pts, series, unit) {
  const W = 330,
    H = 150,
    L = 38,
    R = 10,
    T = 10,
    B = 22;
  const vals = series.flatMap((s) => pts.map((p) => p[s.k]).filter((v) => v != null));
  if (!vals.length) return '<figure class="mute">' + esc(series[0].name) + '暂无数据</figure>';
  const max = Math.max(...vals) * 1.1 || 1,
    n = pts.length;
  const x = (i) => L + (n > 1 ? i / (n - 1) : 0.5) * (W - L - R),
    y = (v) => T + (1 - v / max) * (H - T - B);
  const grid = [0, 0.5, 1]
    .map(
      (f) =>
        `<line x1="${L}" x2="${W - R}" y1="${y(max * f)}" y2="${y(max * f)}" stroke="currentColor" opacity=".15"/><text x="${L - 6}" y="${y(max * f) + 4}" text-anchor="end" font-size="11" fill="currentColor" opacity=".7">${(max * f).toFixed(max < 10 ? 1 : 0)}</text>`,
    )
    .join('');
  const d = new Date(pts[0].t * 1000),
    e = new Date(pts[n - 1].t * 1000),
    fmt = (t) =>
      `${t.getMonth() + 1}/${t.getDate()} ${String(t.getHours()).padStart(2, '0')}:${String(t.getMinutes()).padStart(2, '0')}`;
  const lines = series
    .map((s) => {
      const p = pts.map((q, i) => (q[s.k] == null ? null : [x(i), y(q[s.k])])).filter(Boolean);
      return (
        `<polyline fill="none" stroke="${s.c}" stroke-width="2" points="${p.map((a) => a.join(',')).join(' ')}"/>` +
        p.map((a) => `<circle cx="${a[0]}" cy="${a[1]}" r="2.5" fill="${s.c}"/>`).join('')
      );
    })
    .join('');
  const legend = series.map((s) => `<span style="color:${s.c}">■</span> ${esc(s.name)}`).join('　');
  return `<figure><div class="mute" style="margin:0 0 12px">${legend}（${unit}）</div><svg viewBox="0 0 ${W} ${H}" style="width:100%;max-width:${W}px;display:block">${grid}${lines}<text x="${L}" y="${H - 5}" font-size="11" fill="currentColor" opacity=".7">${fmt(d)}</text><text x="${W - R}" y="${H - 5}" text-anchor="end" font-size="11" fill="currentColor" opacity=".7">${fmt(e)}</text></svg></figure>`;
}
function renderTrend() {
  const n =
    S.networks.find((x) => x.id === trendNet) ||
    S.networks.find((x) => x.id === S.result?.network?.id) ||
    S.networks[0];
  const pts = n.runs || [];
  $('#trendname').textContent = `${n.name} · 最近 ${pts.length} 次`;
  $('#trend').innerHTML = pts.length
    ? chart(
        pts,
        [
          { k: 'avg_ms', name: '平均延迟', c: 'var(--text)' },
          { k: 'best_ms', name: '最低延迟', c: 'var(--hint)' },
        ],
        '毫秒',
      ) +
      chart(pts, [{ k: 'avg_speed', name: '平均速度', c: 'var(--text)' }], 'MB/s') +
      chart(pts, [{ k: 'stable', name: '达标数量', c: 'var(--text)' }], '个')
    : '<div class="mute">这个网络还没有走势数据，再测一次就有了。</div>';
}

/* ───── 运行与进度 ───── */
const stages = {};
const modeHints = {
  auto: '首次全量扫描，之后优先复测。',
  quick: '优先复测上次入选的地址和新增候选。',
  full: '重新扫描所有来源，通常需要几分钟。',
};
function currentMode() {
  return $('#mode input:checked').value;
}
function setMode(value) {
  $(`#mode input[value="${value}"]`).checked = true;
  $('#mode-hint').textContent = modeHints[value];
}
$('#mode').onchange = () => setMode(currentMode());

function resetProgress() {
  for (const k in stages) delete stages[k];
  $('#run-net').textContent = '';
  $('#stages').innerHTML = '';
  $('#log').innerHTML = '';
}
function onEvent(e) {
  if (e.type === 'started') {
    resetProgress();
    setRunning(true);
    if (['full', 'quick'].includes(e.mode)) setMode(e.mode);
  } else if (e.type === 'stage') {
    if (!e.total) return;
    let el = stages[e.id + e.name];
    if (!el) {
      el = document.createElement('div');
      el.className = 'stage';
      el.innerHTML = '<span></span><div class="bar"><i></i></div><span class="num"></span>';
      $('#stages').appendChild(el);
      stages[e.id + e.name] = el;
    }
    el.children[0].textContent = e.name;
    el.children[1].classList.toggle('done', !!e.finished);
    el.children[1].firstChild.style.transform = `scaleX(${Math.min(1, e.done / e.total)})`;
    el.children[2].textContent = `${e.done}/${e.total}，通过 ${e.passed}`;
  } else if (e.type === 'log') {
    const d = document.createElement('div');
    if (e.level === 'warn') d.className = 'w';
    d.textContent = (e.level === 'warn' ? '⚠ ' : '') + e.msg;
    const L = $('#log');
    L.appendChild(d);
    L.scrollTop = L.scrollHeight;
  } else if (e.type === 'source') {
    srcStatus[e.name] = e;
    if (!$('#t-sources').classList.contains('hide')) renderSources();
  } else if (e.type === 'network') {
    $('#run-net').textContent = `当前网络：${e.name}${e.ip ? ' · 出口 ' + e.ip : ''}`;
  } else if (e.type === 'finished') {
    setRunning(false);
    viewNet = null;
    $('#progress-title').textContent = e.ok ? '测试完成' : e.error === '已取消' ? '测试已取消' : '测试失败';
    load()
      .then(() => {
        if (!e.ok)
          renderAlerts(
            e.error === '已取消' ? (S.result ? '已取消，当前显示上次结果。' : '测试已取消') : '测试失败：' + e.error,
          );
        else toast('测试完成');
      })
      .catch((err) => renderAlerts(err.message));
  }
}
let RUNNING = false,
  requestedMode = 'auto';
function setRunning(on) {
  if (!on && RUNNING) {
    setMode(requestedMode);
    $('#progress').open = false;
    $('#progress-title').textContent = '测试结束';
  }
  if (on && !RUNNING) {
    requestedMode = currentMode();
    $('#progress').open = true;
    $('#progress-title').textContent = '正在测试';
    $('#progress').classList.remove('hide');
    $('#progress details').open = true;
  }
  RUNNING = on;
  $('#go').disabled = on || starting;
  $('#go').classList.toggle('hide', on);
  $('#stop').classList.toggle('hide', !on);
  $('#mode').disabled = on;
  $('#domain').disabled = on;
  $('#noresult').classList.toggle('hide', on || !!S.result);
  $('#running-link').classList.toggle('hide', !on || !$('#t-result').classList.contains('hide'));
  $('#status').textContent = on ? '正在测试' : S.result ? '已有结果' : '等待测试';
  $('#status').classList.toggle('running', on);
}
let starting = false;
let domainSave = Promise.resolve();
function syncProgress() {
  if (!S.running) return;
  resetProgress();
  for (const event of S.backlog || []) {
    if (event.type !== 'finished') onEvent(event);
  }
}
function connect() {
  const es = new EventSource('/api/events' + (TOKEN ? '?token=' + TOKEN : ''));
  let reconnecting = false;
  es.onopen = () => {
    if (reconnecting)
      load()
        .then(syncProgress)
        .catch((err) => renderAlerts(err.message));
    reconnecting = false;
  };
  es.onmessage = (m) => {
    try {
      onEvent(JSON.parse(m.data));
    } catch (err) {
      renderAlerts(err.message);
    }
  };
  es.onerror = () => {
    reconnecting = true;
    renderAlerts('进度连接已断开，正在重新连接…');
  };
}
$('#go').onclick = async () => {
  if (starting || RUNNING) return;
  starting = true;
  $('#go').disabled = true;
  $('#go span').textContent = '准备中…';
  try {
    await saveConfig(true);
    if (RUNNING) return;
    resetProgress();
    srcStatus = {};
    await api('/api/run', { mode: currentMode() });
    await load();
    syncProgress();
  } catch (e) {
    renderAlerts(e.message);
  } finally {
    starting = false;
    $('#go span').textContent = '开始测试';
    $('#go').disabled = RUNNING;
  }
};
$('#stop').onclick = () => api('/api/cancel', {}).catch((e) => toast(e.message));

/* ───── 交互 ───── */
function showPage(t) {
  for (const button of $$('#tabs button')) {
    const active = button.dataset.t === t;
    if (active) button.setAttribute('aria-current', 'page');
    else button.removeAttribute('aria-current');
    $('#t-' + button.dataset.t).classList.toggle('hide', !active);
  }
  $('#running-link').classList.toggle('hide', !RUNNING || t === 'result');
  if (t === 'sources' && S) renderSources();
  window.scrollTo(0, 0);
}
for (const btn of $$('#tabs button, [data-page]')) {
  btn.onclick = () => {
    showPage(btn.dataset.t || btn.dataset.page);
    if (btn.dataset.field) {
      $(`#groups [data-group="${btn.dataset.group}"]`).click();
      $('#c-' + btn.dataset.field).focus();
    } else if (btn.dataset.page) {
      $(`#tabs [data-t="${btn.dataset.page}"]`).focus({ preventScroll: true });
    }
  };
}
$('#running-link').onclick = () => showPage('result');
$('#toggle-config').onclick = () => {
  const hidden = $('#launch').classList.toggle('hide');
  $('#toggle-config').setAttribute('aria-expanded', !hidden);
  const label = hidden ? '展开配置' : '收起配置';
  $('#toggle-config').setAttribute('aria-label', label);
  $('#toggle-config span').textContent = label;
  domainHelp(false);
};
for (const btn of $$('#groups button')) {
  btn.onclick = () => {
    for (const tab of $$('#groups button')) {
      tab.setAttribute('aria-pressed', tab === btn);
      $('#g-' + tab.dataset.group).parentElement.classList.toggle('hide', tab !== btn);
    }
    if ($('#t-settings').getBoundingClientRect().top < 0) $('#t-settings').scrollIntoView();
  };
}
function domainHelp(open) {
  $('.help').setAttribute('aria-expanded', open);
  $('#domain-help').classList.toggle('hide', !open);
}
$('.help').onclick = () => domainHelp($('#domain-help').classList.contains('hide'));
document.addEventListener('click', (e) => {
  if (!e.target.closest('.help,#domain-help')) domainHelp(false);
});
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape') domainHelp(false);
});

$('#copy').onclick = async () => {
  const t = $('#list').value;
  if (!t) return toast('列表是空的');
  await copyText(t);
  toast('已复制 ' + t.split('\n').length + ' 条');
};
$('#pick').onclick = async (e) => {
  const b = e.target.closest('[data-cp]');
  if (!b) return;
  const t = (renderPicked.lines || [])[+b.dataset.cp];
  if (!t) return;
  await copyText(t);
  toast('已复制：' + t);
};
$('#view').onclick = (e) => {
  const v = e.target.dataset.v;
  if (!v) return;
  $$('#view button').forEach((b) => b.setAttribute('aria-pressed', b === e.target));
  $('#pickwrap').classList.toggle('hide', v !== 'table');
  $('#pick-pages').classList.toggle('hide', v !== 'table');
  $('#pick-sort').classList.toggle('hide', v !== 'table');
  $('#textwrap').classList.toggle('hide', v !== 'text');
};
$('#metrics').onchange = async (e) => {
  try {
    await api('/api/config', { ...S.config, label_metrics: e.target.checked });
    await load();
    toast(e.target.checked ? '标注已带上延迟和速度' : '标注已恢复为纯地区');
  } catch (err) {
    toast(err.message);
  }
};
function themeLabel() {
  const d = document.documentElement.dataset.theme;
  const label = d === 'dark' ? '切换浅色模式' : '切换深色模式';
  $('#theme').title = label;
  $('#theme').setAttribute('aria-pressed', d === 'dark');
  return d;
}
$('#theme').onclick = () => {
  const n = themeLabel() === 'dark' ? 'light' : 'dark';
  document.documentElement.dataset.theme = n;
  localStorage.setItem('cfpick-theme', n);
  themeLabel();
};
themeLabel();
for (const id of ['q', 'fkind', 'fcc', 'fstable'])
  $('#' + id).oninput = () => {
    allPager.reset();
    renderRows();
  };
$('#cfgsave').onclick = () => saveConfig().catch((e) => toast(e.message));
$('#import-open').onclick = () => {
  $('#manual-error').classList.add('hide');
  $('#import-dialog').showModal();
};
$('#import-close').onclick = () => $('#import-dialog').close();
$('#manualsave').onclick = async () => {
  try {
    await saveConfig(true);
    $('#import-dialog').close();
    toast('已保存手动导入');
  } catch (e) {
    $('#manual-error').textContent = e.message;
    $('#manual-error').classList.remove('hide');
  }
};
$('#cfgreset').onclick = async () => {
  if (!confirm('将所有分组恢复为默认值？域名、手动导入、抓取代理和监听地址将保留。')) return;
  try {
    await api('/api/config/reset', {});
    for (const key of dirty) if (key.startsWith('c-')) dirty.delete(key);
    await load();
    toast('已恢复默认');
  } catch (e) {
    toast(e.message);
  }
};
$('#domain').onchange = () => {
  domainSave = domainSave.then(saveDomain);
};
async function saveDomain() {
  if (!S) return;
  const domain = $('#domain').value.trim();
  if (domain === S.config.domain) return;
  try {
    const response = await api('/api/config', { ...S.config, domain });
    if ($('#domain').value.trim() === domain) {
      S.config.domain = response.config.domain;
      dirty.delete('domain');
    }
  } catch (e) {
    toast(e.message);
  }
}
let regionSave = Promise.resolve();
$('#colocard').onclick = (e) => {
  const b = e.target.closest('[data-colo]');
  if (!b) return;
  regionSave = regionSave.then(() => toggleRegion(b.dataset.colo));
};
async function toggleRegion(c) {
  await domainSave;
  const a = new Set(S.config.regions || []);
  if (a.has(c)) a.delete(c);
  else a.add(c);
  try {
    await api('/api/config', { ...S.config, regions: [...a] });
    await load();
    toast(a.size ? '已指定 ' + a.size + ' 个地区，下次测试生效' : '已取消指定地区');
  } catch (err) {
    toast(err.message);
  }
}
$('#histtbl').onclick = async (e) => {
  if (e.target.dataset.trend) {
    trendNet = e.target.dataset.trend;
    renderTrend();
    $('#trendname').scrollIntoView({ block: 'nearest' });
    return;
  }
  const id = e.target.dataset.net;
  if (!id) return;
  viewNet = id;
  try {
    await load();
    showPage('result');
  } catch (err) {
    toast(err.message);
  }
};

// 来源接口每次保存整份清单，写入完成前避免并发提交旧数据。
let savingSources = false;
async function saveSources(list) {
  if (savingSources) return false;
  savingSources = true;
  $('#t-sources').inert = true;
  $('#dlgok').disabled = $('#src-delete').disabled = true;
  try {
    await api('/api/sources', list);
    selectedSources.clear();
    await load();
    return true;
  } catch (e) {
    if ($('#dlg').open) {
      $('#dlg-error').textContent = e.message;
      $('#dlg-error').classList.remove('hide');
    } else toast(e.message);
    return false;
  } finally {
    savingSources = false;
    $('#t-sources').inert = false;
    $('#dlgok').disabled = $('#src-delete').disabled = false;
  }
}
async function batchEnabled(value) {
  const count = selectedSources.size;
  if (!count) return;
  const list = S.sources.map((s, i) => (selectedSources.has(i) ? { ...s, enabled: value } : s));
  if (await saveSources(list)) toast(`已${value ? '启用' : '停用'} ${count} 个来源`);
}
$('#batch-on').onclick = () => batchEnabled(true);
$('#batch-off').onclick = () => batchEnabled(false);
$('#source-grid').onchange = async (e) => {
  const d = e.target.dataset;
  if (d.select !== undefined) {
    if (e.target.checked) selectedSources.add(+d.select);
    else selectedSources.delete(+d.select);
    updateSelection();
  } else if (d.en !== undefined) {
    const list = S.sources.slice();
    list[d.en] = { ...list[d.en], enabled: e.target.checked };
    if (!(await saveSources(list))) e.target.checked = !e.target.checked;
  }
};
$('#source-grid').onclick = (e) => {
  const edit = e.target.closest('[data-ed]');
  if (edit) openDlg(+edit.dataset.ed);
};
$('#src-delete').onclick = async () => {
  if (editIdx < 0 || !confirm('删除来源「' + S.sources[editIdx].name + '」？')) return;
  const list = S.sources.slice();
  list.splice(editIdx, 1);
  if (await saveSources(list)) $('#dlg').close();
};
function openDlg(i) {
  $('#dlg-error').classList.add('hide');
  editIdx = i;
  $('#src-delete').classList.toggle('hide', i < 0);
  const s =
    i >= 0
      ? S.sources[i]
      : { name: '', category: 'third', url: '', items: [], label: '', ttl_hours: 6, ipv6: sourceFamily === 'ipv6' };
  $('#dlgtitle').textContent = i >= 0 ? '编辑来源' : '添加来源';
  $('#s-name').value = s.name;
  $('#s-cat').value = s.category;
  $('#s-url').value = s.url || '';
  $('#s-items').value = (s.items || []).join('\n');
  $('#s-label').value = s.label || '';
  $('#s-ttl').value = s.ttl_hours ?? 6;
  $('#s-v6').checked = !!s.ipv6;
  $('#dlg').showModal();
}
$('#srcadd').onclick = () => openDlg(-1);
$('#dlgcancel').onclick = () => $('#dlg').close();
$('#dlgok').onclick = async () => {
  const old = editIdx >= 0 ? S.sources[editIdx] : { enabled: true };
  const s = {
    ...old,
    name: $('#s-name').value.trim(),
    category: $('#s-cat').value,
    url: $('#s-url').value.trim(),
    items: $('#s-items')
      .value.split('\n')
      .map((x) => x.trim())
      .filter(Boolean),
    label: $('#s-label').value.trim(),
    ttl_hours: Number($('#s-ttl').value) || 0,
    ipv6: $('#s-v6').checked,
  };
  const list = S.sources.map((x) => ({ ...x }));
  if (editIdx >= 0) list[editIdx] = s;
  else list.push(s);
  if (await saveSources(list)) {
    $('#dlg').close();
    toast(editIdx >= 0 ? '来源已更新' : '已添加来源 ' + s.name);
  }
};
$('#srcreset').onclick = async () => {
  if (!confirm('恢复为内置来源清单？你添加和修改的来源会丢失。')) return;
  try {
    await api('/api/sources/reset', {});
    selectedSources.clear();
    sourcePager.reset();
    await load();
    toast('已恢复');
  } catch (e) {
    toast(e.message);
  }
};

$('#upd').onclick = async () => {
  if (RUNNING) {
    toast('正在测试，等测试结束后再更新');
    return;
  }
  const b = $('#upd');
  b.disabled = true;
  $('#upd span').textContent = '检查中…';
  try {
    const c = await api('/api/update');
    if (!c.available) {
      toast('已经是最新版本（' + c.current + '）');
      return;
    }
    if (!c.supported) {
      alert(
        `有新版本 ${c.latest}，但只发布 Windows x64 的预编译版本，这个系统请用 git pull && cargo build --release 更新。`,
      );
      return;
    }
    if (!confirm(`有新版本 ${c.latest}（当前 ${c.current}${c.dev ? '，本地编译' : ''}）。现在下载并更新？`)) return;
    $('#upd span').textContent = '下载中…';
    const r = await api('/api/update', {});
    alert(`已更新到 ${r.version}。请关闭 cfpick 再重新打开，新版本才会生效。`);
  } catch (e) {
    alert('更新失败：' + e.message);
  } finally {
    b.disabled = false;
    $('#upd span').textContent = '检查更新';
  }
};

for (const th of $$('th[data-k]')) {
  th.tabIndex = 0;
  th.onkeydown = (e) => {
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      th.click();
    }
  };
  th.onclick = () => {
    const table = th.closest('table');
    const k = th.dataset.k;
    const initial = ['speed_mbps', 'score', 'streak'].includes(k) ? -1 : 1;
    let dir;
    if (table.id === 'pick') {
      pickDir = pickK === k ? -pickDir : initial;
      pickK = k;
      pickPager.reset();
      dir = pickDir;
      renderPicked();
    } else {
      sortDir = sortK === k ? -sortDir : initial;
      sortK = k;
      allPager.reset();
      dir = sortDir;
      renderRows();
    }
    table.querySelector('[aria-sort]')?.removeAttribute('aria-sort');
    th.setAttribute('aria-sort', dir === 1 ? 'ascending' : 'descending');
    $('#' + table.id + '-sort').value = k + ':' + dir;
  };
}
// 窄屏改为分行布局，保留表头的所有排序方式。
for (const id of ['pick', 'tbl']) {
  const select = $('#' + id + '-sort');
  const headers = $$('#' + id + ' th[data-k]');
  for (const th of headers) {
    select.add(new Option(th.textContent + ' ↑', th.dataset.k + ':1'));
    select.add(new Option(th.textContent + ' ↓', th.dataset.k + ':-1'));
  }
  select.onchange = () => {
    const [key, dir] = select.value.split(':');
    if (id === 'pick') {
      pickK = key;
      pickDir = -Number(dir);
    } else {
      sortK = key;
      sortDir = -Number(dir);
    }
    headers.find((th) => th.dataset.k === key).click();
  };
}
buildForm();
load()
  .then(() => {
    syncProgress();
    connect();
  })
  .catch((e) => {
    $('#alerts').innerHTML = `<div class="err">${esc(e.message)}</div>`;
    $('#status').textContent = '加载失败';
  });
