import assert from 'node:assert/strict';
import test from 'node:test';
import { parseNavigation } from '../src/navigation.ts';

const id = '12345678-ABCD-0000-0000-000000000001';
const session = `antipower://session/${id}`;
const cli = `antipower://session/AGY/${id}`;

test('navigation accepts legacy links and decodes the entire CLI profile value', () => {
  assert.deepEqual(parseNavigation('ANTIPOWER://PLUGINS/'), { kind: 'plugins' });
  assert.deepEqual(parseNavigation(session), { kind: 'session', provider: null, id: id.toLowerCase(), profile: null });
  assert.deepEqual(parseNavigation(`${cli}?profile=team+%E5%B7%A5%E4%BD%9C%2B?name`), {
    kind: 'session', provider: 'agy', id: id.toLowerCase(), profile: 'team 工作+?name',
  });
});

test('malformed escapes, traversal, controls and profile parameters for other sources are rejected', () => {
  for (const value of ['', '.', '%2e%2E', 'a%2Fb', 'a%5Cb', '%00', '%7F', '%FF', '%E5%B7', '%', 'a&profile=b']) {
    assert.equal(parseNavigation(`${cli}?profile=${value}`), null, value);
  }
  for (const raw of [`${session}\n`, `${session}?profile=other`, `antipower://session/vscode/${id}?profile=other`]) {
    assert.equal(parseNavigation(raw), null, raw);
  }
});
