import test from 'node:test';
import assert from 'node:assert/strict';

import { shortenMacmillanChinese, setupMacmillan } from '../ui/js/dict/macmillan.js';

test('麦克米伦：超过 12 字时按最后一个分号截短（对应 mbe.js）', () => {
  assert.equal(shortenMacmillanChinese('忍受；忍耐；容忍'), '忍受；忍耐；容忍');
  assert.equal(shortenMacmillanChinese('支配；控制；影响；左右；决定'), '支配；控制；影响；左右');
  assert.equal(shortenMacmillanChinese('一二三四五六七八九十十一'), '一二三四五六七八九十十一');
  assert.equal(shortenMacmillanChinese('一二三四五六七八九十十一；十二'), '一二三四五六七八九十十一');
  assert.equal(shortenMacmillanChinese('abcdefghijkl;mnop;qrstuv'), 'abcdefghijkl');
});

test('麦克米伦：超过 12 字且没有分号时移除括号说明', () => {
  assert.equal(shortenMacmillanChinese('写有；刻有；绘有'), '写有；刻有；绘有');
  assert.equal(shortenMacmillanChinese('abcdefghijkl(注释)'), 'abcdefghijkl');
  assert.equal(shortenMacmillanChinese('abcdefghijkl（注释）'), 'abcdefghijkl');
  assert.equal(shortenMacmillanChinese('(注释)abcdefghijkl'), 'abcdefghijkl');
  assert.equal(shortenMacmillanChinese(''), '');
  assert.equal(shortenMacmillanChinese(null), '');
});

test('麦克米伦：只给缺少中文提示的 #menu 菜单项补摘要', () => {
  const originalDocument = globalThis.document;
  const created = [];
  globalThis.document = {
    createElement: (tag) => {
      const element = { tag, className: '', textContent: '' };
      created.push(element);
      return element;
    },
    createTextNode: (text) => ({ nodeType: 3, textContent: text }),
  };
  const appended = [];
  const source = {
    querySelector: (selector) => (selector.includes('CN-TRANS') ? { textContent: '写有；刻有；绘有' } : null),
    querySelectorAll: () => [{ textContent: '写有；刻有；绘有' }],
  };
  const menuWithChinese = {
    parentElement: { getAttribute: () => 'senses', parentElement: { id: 'menu' } },
    querySelector: () => ({}),
  };
  const menuWithoutChinese = {
    parentElement: { getAttribute: () => 'senses', parentElement: { id: 'menu' } },
    querySelector: () => null,
    append: (...nodes) => appended.push(...nodes),
  };
  const explain = (definition) => ({
    parentElement: { getAttribute: () => 'senses', parentElement: { id: 'entry' } },
    querySelector: (selector) => (selector.includes('DEFINITION') ? definition : null),
  });
  const shadow = {
    querySelectorAll: () => [menuWithChinese, menuWithoutChinese, explain(source), explain(source)],
  };
  try {
    assert.equal(setupMacmillan(shadow), 1);
    assert.equal(setupMacmillan({ querySelectorAll: () => [menuWithChinese] }), 0);
  } finally {
    globalThis.document = originalDocument;
  }
  assert.equal(created.length, 1);
  assert.equal(created[0].tag, 'span');
  assert.equal(created[0].className, 'CN-TRANS');
  assert.equal(created[0].textContent, '写有；刻有；绘有');
  assert.equal(appended.length, 2);
  assert.equal(appended[0].textContent, ' ');
  assert.equal(appended[1], created[0]);
});

test('麦克米伦：普通词条没有 #menu 时不做任何修改', () => {
  let queries = 0;
  const shadow = { querySelectorAll: () => { queries += 1; return []; } };
  assert.equal(setupMacmillan(shadow), 0);
  assert.equal(queries, 1);
});
