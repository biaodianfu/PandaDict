import test from 'node:test';
import assert from 'node:assert/strict';

import { cdepeDictLabel, cdepePosLabel } from '../ui/js/dict/cdepe.js';

test('CDEPE：导航词性缩写与栏目名符合原 JS 规则', () => {
  assert.equal(cdepePosLabel('noun'), 'n.');
  assert.equal(cdepePosLabel('verb'), 'v.');
  assert.equal(cdepePosLabel('modal verb'), 'modal v.');
  assert.equal(cdepePosLabel('adjective'), 'adj.');
  assert.equal(cdepePosLabel('symbol'), 'symbol');
  assert.equal(cdepeDictLabel('cald4'), 'CALD4');
  assert.equal(cdepeDictLabel('examples'), 'EXAMPLES');
  assert.equal(cdepeDictLabel('combinations'), 'COLLOCATIONS');
});
