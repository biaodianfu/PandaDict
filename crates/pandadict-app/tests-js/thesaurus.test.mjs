import test from 'node:test';
import assert from 'node:assert/strict';

import { setupThesaurus } from '../ui/js/dict/thesaurus.js';

test('Thesaurus.com：非目标词条安全退出', () => {
  assert.equal(setupThesaurus({ querySelector: () => null }), false);
});

test('Thesaurus.com：标签或内容缺失时不改动导航，也不立即标记为已完成', () => {
  const nav = {
    dataset: {},
    children: [{ tagName: 'UL', children: [] }, { tagName: 'DIV', children: [] }],
  };
  const shadow = { querySelector: () => nav };
  assert.equal(setupThesaurus(shadow), false);
  assert.equal(nav.dataset.pdThesaurusReady, undefined);
});
