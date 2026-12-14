export type View = 'sessions' | 'monitor' | 'guard';
export type ExternalApp = 't3code' | 'magpie';
export type SessionSource = 'sessions' | ExternalApp;

export interface SessionTarget {
  kind: 'session';
  provider: 'agy' | 'antigravity' | 'vscode' | null;
  id: string;
  profile: string | null;
}

export function parseNavigation(raw: string): SessionTarget | { kind: 'plugins' } | null {
  if (/[\u0000-\u001f\u007f]/.test(raw)) return null;
  if (/^antipower:\/\/plugins\/?$/i.test(raw)) return { kind: 'plugins' };
  const match = /^antipower:\/\/session\/(?:(agy|antigravity|vscode)\/)?([\da-f]{8}(?:-[\da-f]{4}){3}-[\da-f]{12})(?:\?profile=([^&#]+))?$/i.exec(raw);
  if (!match) return null;
  const provider = (match[1]?.toLowerCase() ?? null) as SessionTarget['provider'];
  let profile: string | null = null;
  if (match[3]) {
    if (provider !== 'agy') return null;
    try {
      profile = decodeURIComponent(match[3].replace(/\+/g, ' '));
    } catch {
      return null;
    }
    if (/[\\/\u0000-\u001f\u007f]/.test(profile) || profile === '.' || profile === '..') return null;
  }
  return { kind: 'session', provider, id: match[2].toLowerCase(), profile };
}
