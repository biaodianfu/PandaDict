import test from 'node:test';
import assert from 'node:assert/strict';

import { oaldpePosLabel } from '../ui/js/dict/oaldpe.js';
import { maldpePosLabel } from '../ui/js/dict/maldpe.js';

test('OALDPE：词性导航沿用原 oaldpe.js 的缩写映射', () => {
  assert.equal(oaldpePosLabel('noun'), 'n.');
  assert.equal(oaldpePosLabel('verb'), 'v.');
  assert.equal(oaldpePosLabel('modal verb'), 'modal v.');
  assert.equal(oaldpePosLabel('auxiliary verb'), 'aux. v.');
  assert.equal(oaldpePosLabel('noun, verb'), 'n., v.');
  assert.equal(oaldpePosLabel('combining form'), 'combining form');
  assert.equal(oaldpePosLabel('unknown'), 'unknown');
});

test('MALDPE：韦氏高阶词性导航映射', () => {
  assert.equal(maldpePosLabel('noun'), 'n.');
  assert.equal(maldpePosLabel('verb'), 'v.');
  assert.equal(maldpePosLabel('adjective'), 'adj.');
});
