export function isLocalFilePath(path: string): boolean {
  if (!path || path.includes('\0')) return false;
  if (/^win/i.test(navigator.platform)) return /^[a-z]:[\\/]/i.test(path);
  return path.startsWith('/') && !path.startsWith('//');
}

// Parse a file:// URL into a local path and optional #L line
export function fileLink(href: string): { path: string; line: string | null } | null {
  if (!/^file:/i.test(href)) return null;
  let url: URL;
  try {
    url = new URL(href);
  } catch {
    return null;
  }
  let path = url.pathname;
  try {
    path = decodeURIComponent(path);
  } catch {
    return null;
  }
  if (url.hostname && url.hostname.toLowerCase() !== 'localhost') return null;
  // file:///C:/x on Windows
  if (/^win/i.test(navigator.platform) && /^\/[a-z]:[\\/]/i.test(path)) path = path.slice(1);
  const line = /^#L(\d+)/i.exec(url.hash)?.[1] ?? null;
  return isLocalFilePath(path) && path !== '/' ? { path, line } : null;
}
