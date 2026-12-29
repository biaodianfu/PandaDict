import test from 'node:test';
import assert from 'node:assert/strict';

import { XSJHY_DEFAULT_CONFIG, setupXsjhy } from '../ui/js/dict/xsjhy.js';

test('新世纪汉英：默认设置与原 xsjhy20oct2.js 一致', () => {
  assert.deepEqual({ ...XSJHY_DEFAULT_CONFIG }, {
    fontSize: 16,
    tabHide: true,
    transition: true,
    mode: 2,
    subsenseindicator: '❀',
  });
  assert.ok(Object.isFrozen(XSJHY_DEFAULT_CONFIG));
});

test('新世纪汉英：非目标词条或缺少浮球节点时安全退出', () => {
  assert.equal(setupXsjhy({ querySelector: () => null }), false);
  const root = { dataset: {}, querySelector: () => null };
  const container = { querySelector: () => null };
  const shadow = {
    querySelector: (selector) => {
      if (selector === '.xsjhy20oct2') return root;
      if (selector === '.xsjhy20oct2_container') return container;
      return null;
    },
  };
  assert.equal(setupXsjhy(shadow), false);
  assert.equal(root.dataset.pdXsjhyReady, undefined);
});
