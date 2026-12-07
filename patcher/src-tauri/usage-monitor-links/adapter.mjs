// The host opens only typed local navigation targets. Standalone browsers use their own URL handler
import { execFile } from 'node:child_process';
import { chmod, lstat, mkdir, mkdtemp, readFile, realpath, rename, rm, writeFile } from 'node:fs/promises';
import { dirname, isAbsolute, join, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify, TextDecoder } from 'node:util';

function navigationUrl(raw) {
  if (typeof raw !== 'string' || /[\x00-\x1f\x7f]/.test(raw)) return null;
  if (/^antipower:\/\/plugins\/?$/i.test(raw)) return 'antipower://plugins';
  if (!/^antipower:\/\/session\/(?:(?:agy|antigravity|vscode)\/)?[a-f\d]{8}(?:-[a-f\d]{4}){3}-[a-f\d]{12}(?:\?profile=[^&#]+)?$/i.test(raw)) return null;
  const url = new URL(raw);
  const path = url.pathname.toLowerCase();
  let profile;
  try { profile = decodeURIComponent(url.search.slice('?profile='.length).replaceAll('+', ' ')); }
  catch { return null; }
  if (profile && (!path.startsWith('/agy/') || /[\\/\x00-\x1f\x7f]/.test(profile) || profile === '.' || profile === '..')) return null;
  // Rebuild the URL rather than passing user-provided text to the OS
  const target = new URL('antipower://session' + path);
  if (profile) target.searchParams.set('profile', profile);
  return target.href;
}

export async function openTarget(data, local, run = promisify(execFile), platform = process.platform) {
  function reply(status, body) {
    return { status, contentType: 'application/json', body: JSON.stringify(body) };
  }
  if (!local) return reply(403, { error: 'Open Anti-Power from a local panel' });
  const url = navigationUrl(data?.url);
  if (!url) return reply(400, { error: 'Invalid Anti-Power link' });
  try {
    const options = { timeout: 5000, maxBuffer: 64 * 1024 };
    if (platform === 'darwin') await run('/usr/bin/open', [url], options);
    else if (platform === 'win32') await run('rundll32.exe', ['url.dll,FileProtocolHandler', url], options);
    else await run('xdg-open', [url], options);
    return reply(200, { ok: true });
  } catch (err) {
    return reply(500, { error: err.message });
  }
}

const pendingUpdates = new Map();
const utf8 = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });

async function readPatchFile(file) {
  if (await realpath(file) !== file) throw Error('Invalid Usage Monitor file: ' + file);
  const stat = await lstat(file);
  if (!stat.isFile()) throw Error('Invalid Usage Monitor file: ' + file);
  return { source: utf8.decode(await readFile(file)), mode: stat.mode & 0o777 };
}

export async function prepareUpdate(extractedRoot) {
  const root = await realpath(extractedRoot);
  const pending = pendingUpdates.get(root);
  if (pending) return pending;
  const update = patchStagedUpdate(root);
  pendingUpdates.set(root, update);
  try {
    return await update;
  } finally {
    pendingUpdates.delete(root);
  }
}

// Patch the upstream updater's staging tree using the same hooks as the desktop installer
async function patchStagedUpdate(root) {
  const assets = await realpath(dirname(fileURLToPath(import.meta.url)));
  const panel = join(root, 'sidecars', 'panel');
  const manifest = JSON.parse((await readPatchFile(join(root, 'plugin.json'))).source);
  if (manifest.name !== 'usage-monitor' || await realpath(panel) !== panel) throw Error('Invalid Usage Monitor archive');
  const dest = join(panel, 'anti-power');
  try {
    await lstat(dest);
    return false;
  } catch (error) {
    if (error.code !== 'ENOENT') throw error;
  }
  const names = ['hooks.json', 'panel.js', 'adapter.mjs'];
  const [hookSource, panelScript, adapter] = await Promise.all(names.map(async name => {
    return (await readPatchFile(join(assets, name))).source;
  }));
  const updates = new Map();
  const modular = await lstat(join(panel, 'backend/api/router.mjs')).then(
    stat => stat.isFile(),
    error => { if (error.code === 'ENOENT') return false; throw error; }
  );
  for (const definition of JSON.parse(hookSource)) {
    const hook = modular && definition.modular ? { ...definition, ...definition.modular } : definition;
    const file = resolve(panel, hook.path);
    const path = relative(panel, file);
    if (!path || path === '..' || path.startsWith('..' + sep) || isAbsolute(path)) {
      throw Error('Invalid Usage Monitor hook path: ' + hook.path);
    }
    let edit = updates.get(file);
    if (!edit) {
      try {
        const { source: before, mode } = await readPatchFile(file);
        if (before.includes('/api/open-anti-power') || before.includes('anti-power/adapter.mjs') ||
            (hook.code === '@panel' && before.includes('antipower://plugins'))) return false;
        edit = { file, before, after: before, mode };
      } catch (error) {
        if (error.code === 'ENOENT' || error.code === 'ENOTDIR') return false;
        throw error;
      }
      updates.set(file, edit);
    }
    const pattern = new RegExp(hook.before || hook.after, 'g');
    const match = pattern.exec(edit.after);
    if (!match || pattern.test(edit.after)) return false;
    const code = hook.code === '@panel' ? panelScript : hook.code;
    const pos = match.index + (hook.after ? match[0].length : 0);
    edit.after = edit.after.slice(0, pos) + '\n' + code + '\n' + edit.after.slice(pos);
  }
  try {
    await mkdir(dest);
  } catch (error) {
    if (error.code === 'EEXIST') return false;
    throw error;
  }
  const applied = [];
  let staged;
  try {
    // Keep rollback files outside the candidate tree and remove them only after commit
    staged = await mkdtemp(join(dirname(root), '.anti-power-edit-'));
    const contents = [hookSource, panelScript, adapter];
    for (const [index, name] of names.entries()) {
      await writeFile(join(dest, name), contents[index], { flag: 'wx' });
    }
    for (const [index, edit] of [...updates.values()].entries()) {
      edit.original = join(staged, `${index}.original`);
      edit.replacement = join(staged, `${index}.replacement`);
      for (const [path, content] of [[edit.original, edit.before], [edit.replacement, edit.after]]) {
        await writeFile(path, content, { flag: 'wx', mode: edit.mode });
        await chmod(path, edit.mode);
      }
    }
    for (const edit of updates.values()) {
      const current = await readPatchFile(edit.file);
      if (current.source !== edit.before || current.mode !== edit.mode) throw Error('Usage Monitor changed: ' + edit.file);
      await rename(edit.replacement, edit.file);
      applied.push(edit);
    }
  } catch (error) {
    const failures = [];
    for (const edit of applied.reverse()) {
      try {
        const current = await readPatchFile(edit.file);
        if (current.source !== edit.after || current.mode !== edit.mode) throw Error('Usage Monitor changed: ' + edit.file);
        await rename(edit.original, edit.file);
      } catch (restore) {
        failures.push(restore);
      }
    }
    if (failures.length) {
      throw new AggregateError([error, ...failures], 'Could not fully restore Usage Monitor staging: ' + staged);
    }
    for (const path of [dest, staged].filter(Boolean)) {
      try {
        await rm(path, { recursive: true, maxRetries: 2 });
      } catch (cleanup) {
        failures.push(cleanup);
      }
    }
    if (failures.length) throw new AggregateError([error, ...failures], 'Could not remove Usage Monitor staging files');
    throw error;
  }
  await rm(staged, { recursive: true, maxRetries: 2 });
  return true;
}
