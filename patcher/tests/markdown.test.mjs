import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import * as marked from 'marked';
import ts from 'typescript';
import * as fileLink from '../src/fileLink.ts';

const source = readFileSync(new URL('../src/markdown.ts', import.meta.url), 'utf8');
const { outputText } = ts.transpileModule(source, {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2020 },
});

function element(nodeName, attributes) {
  return {
    nodeName,
    attributes,
    setAttribute(name, value) {
      attributes[name] = value;
    },
  };
}

// Exercise Marked's output at the sanitization boundary without a browser DOM
function markdown(t, nodes = []) {
  const hooks = {};
  const sanitize = t.mock.fn(html => {
    for (const node of nodes) hooks.afterSanitizeAttributes?.(node);
    return html;
  });
  const addHook = (name, hook) => { hooks[name] = hook; };
  const modules = { marked, './fileLink': fileLink, dompurify: { sanitize, addHook } };
  const exports = {};
  new Function('require', 'exports', outputText)(name => modules[name], exports);
  return { render: exports.renderMarkdown, sanitize };
}

test('an image label inside a link keeps a single anchor and standalone images stay opt-in', t => {
  const { render } = markdown(t);
  const result = render('[![Build](https://example.test/badge.png)](https://example.test/run)\n\n![Chart](https://example.test/chart.png)');
  assert.match(result, /<a href="https:\/\/example\.test\/run"[^>]*><span class="md-image">Build<\/span><\/a>/);
  assert.match(result, /<a href="https:\/\/example\.test\/chart\.png" class="md-image">Chart<\/a>/);
  assert.doesNotMatch(result, /badge\.png|<img\b/);
  assert.equal(result.match(/<a\b/g).length, 2);
});

test('file links retain local Windows paths and transcript markup stays inert', t => {
  t.mock.getter(navigator, 'platform', () => 'Win32');
  const input = element('INPUT', { type: 'text' });
  const anchor = element('A', { href: 'https://example.test' });
  const { render, sanitize } = markdown(t, [input, anchor]);
  const result = render([
    '[Local](file:///C:/notes/hello%20world.md#L9) [Remote](file://server/share/notes.md)',
    '<em>literal</em>',
    '- [x] Done',
    '```ts\nconst a = "<b>";\n```',
  ].join('\n\n'));
  assert.match(result, /class="md-file" data-path="C:\/notes\/hello world\.md"/);
  assert.match(result, /class="md-file-line">:9/);
  assert.doesNotMatch(result, /file:\/\/server|<em>|<b>/);
  assert.match(result, /&#60;em&#62;literal&#60;\/em&#62;/);
  assert.match(result, /<input type="checkbox" disabled checked>/);
  assert.match(result, /class="md-code-lang">ts<\/span>/);
  assert.deepEqual(input.attributes, { type: 'checkbox', disabled: '' });
  assert.deepEqual(anchor.attributes, { href: 'https://example.test' });
  assert.equal(sanitize.mock.callCount(), 1);
  const [, config] = sanitize.mock.calls[0].arguments;
  assert.equal(config.ALLOW_DATA_ATTR, false);
  assert.deepEqual(config.FORBID_TAGS, ['style', 'img', 'iframe', 'form', 'button', 'select', 'textarea']);
  assert.ok(config.ALLOWED_ATTR.includes('data-path'));
  assert.deepEqual(config.ADD_URI_SAFE_ATTR, ['data-path']);
});

test('unsafe link and image schemes are rejected', t => {
  const { render } = markdown(t);
  const unsafe = [
    ['JS', 'javascript:alert(1)'],
    ['Data', 'data:text/html,<script>1</script>'],
    ['VB', 'vbscript:x'],
  ];
  const result = render([
    ...unsafe.flatMap(([label, href]) => [`[${label}](${href})`, `![${label} img](${href})`]),
    '[![Badge](https://example.test/badge.png)](javascript:alert(1))',
  ].join('\n\n'));
  assert.doesNotMatch(result, /<a\b|href=|javascript:|data:|vbscript:/i);
  for (const [label] of unsafe) {
    assert.ok(result.includes(`<p>${label}</p>`), label);
    assert.ok(result.includes(`<span class="md-image">${label} img</span>`), label);
  }
  assert.match(result, /<span class="md-image">Badge<\/span>/);
});
