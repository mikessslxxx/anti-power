import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const cwd = new URL('../src-tauri/anti-power-log-guard/', import.meta.url);
const config = JSON.parse(readFileSync(new URL('hooks.json', cwd)));
const [entry] = config['anti-power-log-guard'].PreToolUse;

function runHook(input) {
  const result = spawnSync(process.execPath, ['./guard.mjs'], { cwd, input, encoding: 'utf8', timeout: 5000 });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stderr, '');
  assert.doesNotMatch(result.stdout, /private input|private-pattern/);
  return JSON.parse(result.stdout);
}

function check(line, name = 'run_command', hookEventName = 'PreToolUse') {
  return runHook(JSON.stringify({
    hookEventName, toolCall: { name, args: { CommandLine: line } }, lastUserInput: 'private input',
  }));
}

test('malformed or unknown hook payloads always defer to the client', () => {
  for (const input of ['', '{', 'null', '{}', '{"hookEventName":"PreToolUse","toolCall":{"name":"run_command"}}']) {
    assert.deepEqual(runHook(input), { decision: 'allow' });
  }
  assert.deepEqual(check({ unexpected: 'format' }), { decision: 'allow' });
});

test('plugin runs only the bundled command check and never grants permissions', () => {
  assert.equal(entry.matcher, '^run_command$');
  assert.equal(entry.hooks[0].command, 'node ./guard.mjs');
  assert.deepEqual(check('yes', 'read_file'), { decision: 'allow' });
  assert.deepEqual(check('yes', 'run_command', 'PostToolUse'), { decision: 'allow' });
});

test('blocks unbounded output even with line limits, quotes, and multiple pipelines', () => {
  for (const command of [
    'rg -n private-pattern . | head -n 60', 'grep -Rin x . | head -60',
    'git grep x | head --bytes=1048577', 'rg x | head -c -100',
    'rg -- -c .', 'rg -e -c .', 'rg -L x', 'rg "x | head -c 42" src', 'rg x # | head -c 3',
    'rg x 2>/dev/null | head -n 1', 'cd src && /usr/bin/grep --recursive x .',
    'rg x | head -c 100; tail -F server.log', 'rg x || head -c 42',
    'rg x | head -n 60\necho done | head -c 42', 'yes', 'tail --follow=name log',
    'env LANG=C rg x | sed -n 1p', 'rg x --max-filesize 2M -m 60',
    'rg x --max-columns 0 --max-filesize 2M', 'rg x --max-columns 300 --max-filesize 100M',
    'rg x --max-columns 300 --max-filesize 2M --max-columns 0',
    'rg x *.json', 'rg "pattern.md"', 'rg -g "*.js" TODO', 'rg x one.js two.js',
    'grep -Rin foo . | head -n 60 && npm test',
  ]) {
    const response = check(command);
    assert.equal(response.decision, 'deny', command);
    assert.match(response.reason, /Preserve exit status/);
    assert.doesNotMatch(response.reason, /head -c/);
    assert.deepEqual(Object.keys(response).sort(), ['decision', 'reason']);
  }
});

test('bounded searches and unrelated commands retain normal client policy', () => {
  for (const command of [
    'rg private-pattern src 2>&1 | head -c 65536', 'grep -rn foo | head -c123',
    'rg x | head -n 20 | /usr/bin/head --bytes=1048576', 'rg x |\n head -c 65536',
    'rg x |& head -c 42', 'time rg x | wc -l', 'rg x >results.txt',
    'rg -l foo', 'rg --files', 'rg --version', 'grep -R -q foo .',
    'git grep --count foo', 'echo "rg x; tail -f file"', 'tail -n 50 log',
    'npm test', 'git status', 'grep foo file', 'echo hello && echo yes',
    'rg TODO README.md', 'git grep version package.json', 'git status && rg TODO README.md',
    'rg -n TODO "docs/my notes.md"', 'rg -e foo -- src/index.ts', 'git grep x -- README.md',
    'rg -q TODO . && npm test', 'rg -n --max-columns 120 --max-filesize 1M todo src | head -n 20',
    'rg --max-columns=300 --max-filesize=2M -m 20 foo src',
    "rg --max-columns 300 --max-columns-preview --max-filesize 2M -m 20 'pattern' src",
  ]) assert.deepEqual(check(command), { decision: 'allow' }, command);
});
