import assert from 'node:assert/strict';
import test from 'node:test';
import { agentTone, buildSessionTree } from '../src/sessionTree.ts';

const row = (id, subagent = null, dir = '/s/conversations') => ({
  sessionId: id, sourcePath: `${dir}/${id}.db`, providerId: 'antigravity', indexOnly: false, subagent, lastActiveAt: null,
});
const agent = (parentId, rootId = null) => ({ parentId, rootId });
const shape = families => families.map(f => [f.root.sessionId, f.members.map(m => `${m.row.sessionId}:${m.depth}`)]);
const buildFamilies = rows => buildSessionTree(rows).families(new Set(rows));

test('subagents nest under the nearest listed ancestor at the most recent member', () => {
  const rows = [
    row('c2', agent('c1', 'p')),
    row('x'),
    row('c1', agent('p')),
    row('p'),
    row('r', agent(null, 'P')),
  ];
  assert.deepEqual(shape(buildFamilies(rows)), [['p', ['c1:1', 'c2:2', 'r:1']], ['x', []]]);
});

test('missing ancestors fall back to the root, then stand alone', () => {
  const rows = [row('a', agent('gone', 'p')), row('b', agent('gone')), row('p')];
  const tree = buildSessionTree(rows);
  assert.deepEqual(shape(tree.families(new Set(rows))), [['p', ['a:1']], ['b', []]]);
  assert.deepEqual(tree.childrenOf(rows[2]), [rows[0]]);
  assert.equal(tree.ownerOf(rows[0]).session, rows[2]);
});

test('an ID or text match keeps only its ancestors as context, including across client origins', () => {
  const root = row('root');
  const parent = row('parent', agent('root'));
  const worker = { ...row('worker', agent('parent', 'root')), origin: 'vscode' };
  const tree = buildSessionTree([row('sibling', agent('parent')), worker, parent, root, row('unrelated')]);
  const matches = new Set([worker]);
  assert.deepEqual(shape(tree.families(matches)), [['root', ['parent:1', 'worker:2']]]);
  assert.deepEqual([...matches], [worker]);
  assert.deepEqual(tree.ownerOf(worker), { id: 'parent', session: parent, isParent: true });
});

test('breadcrumbs use the available root in the same store, then fall back to a static ID', () => {
  const worker = row('worker', agent('missing', 'ROOT'));
  const root = row('root');
  const otherParent = row('missing', null, '/other/conversations');
  assert.deepEqual(buildSessionTree([worker, otherParent, root]).ownerOf(worker),
    { id: 'ROOT', session: root, isParent: false });
  assert.deepEqual(buildSessionTree([worker, otherParent]).ownerOf(worker),
    { id: 'missing', session: undefined, isParent: true });
});

test('the collapsed timestamp and family order follow the most recent visible activity', () => {
  const hidden = { ...row('hidden', agent('root')), lastActiveAt: 50 };
  const other = { ...row('other'), lastActiveAt: 40 };
  const worker = { ...row('worker', agent('root')), lastActiveAt: 30 };
  const root = { ...row('root'), lastActiveAt: 10 };
  const tree = buildSessionTree([hidden, other, worker, root]);
  const families = tree.families(new Set([other, worker]));
  assert.deepEqual(families.map(f => [f.root.sessionId, f.lastActiveAt]), [['other', 40], ['root', 30]]);
  assert.equal(families[1].root.lastActiveAt, 10);
});

test('links never cross stores and cycles stay finite', () => {
  const rows = [row('a', agent('p'), '/other/conversations'), row('p'), row('m', agent('n')), row('n', agent('m'))];
  assert.deepEqual(shape(buildFamilies(rows)), [['a', []], ['p', []], ['n', ['m:1']]]);
});

test('a deep family can be displayed without overflowing the call stack', () => {
  const depth = 12_000;
  const rows = Array.from({ length: depth + 1 }, (_, i) => {
    const id = depth - i;
    return row(String(id), id ? agent(String(id - 1)) : null);
  });
  const [{ root, members }] = buildSessionTree(rows).families(new Set([rows[0]]));
  assert.equal(root, rows[depth]);
  assert.equal(members.length, depth);
  assert.deepEqual(members.at(-1), { row: rows[0], depth });
});

test('agent tones are stable and bounded', () => {
  assert.equal(agentTone(null), 0);
  assert.equal(agentTone('Research'), agentTone('research'));
  for (const name of ['research', 'explore', 'review', 'plan']) assert.ok(agentTone(name) < 4);
});
