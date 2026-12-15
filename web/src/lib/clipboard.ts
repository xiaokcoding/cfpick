export async function copyText(t: string) {
  try {
    await navigator.clipboard.writeText(t);
  } catch {
    const a = document.createElement('textarea');
    a.value = t;
    document.body.appendChild(a);
    a.select();
    try {
      document.execCommand('copy');
    } catch {
      /* ignore */
    }
    a.remove();
  }
}
