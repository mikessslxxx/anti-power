import assert from 'node:assert/strict';
import test from 'node:test';
import { fileLink, isLocalFilePath } from '../src/fileLink.ts';

test('Windows file links require a decoded absolute drive path', t => {
  t.mock.getter(navigator, 'platform', () => 'Win32');
  assert.deepEqual(fileLink('file://localhost/C:/notes/hello%20world.md#L9'), {
    path: 'C:/notes/hello world.md', line: '9',
  });
  assert.ok(isLocalFilePath('C:\\notes\\hello.md'));
  for (const path of ['//server/share/notes', '/notes', 'C:notes', 'notes']) {
    assert.equal(isLocalFilePath(path), false);
  }
  assert.equal(fileLink('file://server/share/notes'), null);
  assert.equal(fileLink('file:///notes/hello.md'), null);
});

test('local POSIX file links preserve the decoded path and line', t => {
  t.mock.getter(navigator, 'platform', () => 'MacIntel');
  assert.deepEqual(fileLink('file:///tmp/hello%20world.md#L12'), {
    path: '/tmp/hello world.md', line: '12',
  });
  assert.equal(fileLink('file://server/share/notes'), null);
  assert.equal(fileLink('file:///'), null);
});
