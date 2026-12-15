const params = new URLSearchParams(location.search);
const TOKEN = params.get('token') || sessionStorage.getItem('cfpick-token') || '';
if (TOKEN) {
  sessionStorage.setItem('cfpick-token', TOKEN);
  history.replaceState(null, '', location.pathname);
}

export function authToken(): string {
  return TOKEN;
}

export async function api<T = Record<string, unknown>>(path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = {};
  if (body !== undefined) headers['content-type'] = 'application/json';
  if (TOKEN) headers.authorization = 'Bearer ' + TOKEN;
  const r = await fetch(path, body === undefined ? { headers } : { method: 'POST', headers, body: JSON.stringify(body) });
  const j = await r.json().catch(() => ({ error: '服务没有响应' }));
  if (!r.ok || j.error) throw new Error(j.error || 'HTTP ' + r.status);
  return j as T;
}

export function eventsUrl(): string {
  return '/api/events' + (TOKEN ? '?token=' + encodeURIComponent(TOKEN) : '');
}

export function exportUrl(
  format: 'txt' | 'csv',
  all: boolean,
  network: string | null,
  run: number | null = null,
): string {
  const q = new URLSearchParams();
  q.set('format', format);
  if (all) q.set('all', '1');
  if (network) q.set('network', network);
  if (run != null) q.set('run', String(run));
  if (TOKEN) q.set('token', TOKEN);
  return '/api/export?' + q.toString();
}
