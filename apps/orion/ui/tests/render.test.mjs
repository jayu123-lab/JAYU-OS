import test from 'node:test';
import assert from 'node:assert/strict';
import { buildFormatted } from '../js/render.js';
import { parseBlocks, splitCouncilSections } from '../js/state.js';

// Mini-DOM falso
class Node_ { constructor(t) { this.tag = t; this.children = []; this.attrs = {}; this.className = ''; } appendChild(c) { this.children.push(c); return c; } setAttribute(k, v) { this.attrs[k] = v; } }
const doc = {
  createElement: (t) => new Node_(t),
  createTextNode: (text) => ({ text }),
  createDocumentFragment: () => new Node_('#frag'),
};
function walk(n, out = []) { out.push(n); (n.children || []).forEach((c) => walk(c, out)); return out; }

test('HTML malicioso se queda como texto', () => {
  const evil = '<img src=x onerror=alert(1)>';
  const tree = walk(buildFormatted(doc, evil));
  const tags = tree.filter((n) => n.tag).map((n) => n.tag);
  assert.ok(!tags.includes('img'));
  assert.ok(tags.every((t) => ['#frag', 'div'].includes(t)));
  assert.ok(tree.some((n) => n.text === evil));
  assert.ok(tree.every((n) => !n.attrs || !('onerror' in n.attrs)));
});
test('bloques de código con HTML dentro siguen siendo texto', () => {
  const tree = walk(buildFormatted(doc, 'hola\n```js\n<script>x()</script>\n```\nfin'));
  const tags = tree.filter((n) => n.tag).map((n) => n.tag);
  assert.deepEqual(tags.filter((t) => t === 'pre' || t === 'code'), ['pre', 'code']);
  assert.ok(!tags.includes('script'));
  assert.ok(tree.some((n) => n.text === '<script>x()</script>'));
});
test('parseBlocks: bloque sin cerrar y lenguaje', () => {
  const b = parseBlocks('a\n```py\nprint(1)');
  assert.deepEqual(b.map((x) => x.type), ['text', 'code']);
  assert.equal(b[1].lang, 'py');
});
test('secciones del consejo', () => {
  const s = splitCouncilSections('## Coincidencias\nA\n## Desacuerdos\nB\n**Síntesis**\nC');
  assert.deepEqual(s.map((x) => x.title), ['Coincidencias', 'Desacuerdos', 'Síntesis']);
  assert.equal(s[2].text, 'C');
  assert.equal(splitCouncilSections('solo texto')[0].title, 'Síntesis');
});
