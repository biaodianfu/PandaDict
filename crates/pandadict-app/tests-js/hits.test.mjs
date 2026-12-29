import test from 'node:test';
import assert from 'node:assert/strict';

import { groupLookupHitsByDictionary } from '../ui/js/hits.js';

test('查询结果归组：同一部词典的四条反查记录归为一张卡片并保留全部内容', () => {
  const hits = [
    { dict_index: 0, dict_name: '剑桥 V5.0', html: '<b>成熟</b>' },
    { dict_index: 0, dict_name: '剑桥 V5.0', html: '<b>繁荣</b>' },
    { dict_index: 0, dict_name: '剑桥 V5.0', html: '<b>花</b>' },
    { dict_index: 0, dict_name: '剑桥 V5.0', html: '<b>开花</b>' },
  ];
  const groups = groupLookupHitsByDictionary(hits);
  assert.equal(groups.length, 1);
  assert.equal(groups[0].dict_index, 0);
  assert.equal(groups[0].dict_name, '剑桥 V5.0');
  assert.equal(groups[0].hits.length, 4);
  assert.deepEqual(groups[0].hits.map(({ flatIndex }) => flatIndex), [0, 1, 2, 3]);
  assert.deepEqual(groups[0].hits.map(({ hit }) => hit.html), hits.map((h) => h.html));
});

test('查询结果归组：不同词典各自成组，数字编号按首次出现顺序且不丢弃记录', () => {
  const hits = [
    { dict_index: 2, dict_name: '词典 B', html: 'B1' },
    { dict_index: 2, dict_name: '词典 B', html: 'B2' },
    { dict_index: 0, dict_name: '词典 A', html: 'A1' },
    { dict_index: 5, dict_name: '词典 C', html: 'C1' },
    { dict_index: 5, dict_name: '词典 C', html: 'C2' },
    { dict_index: 5, dict_name: '词典 C', html: 'C3' },
  ];
  const groups = groupLookupHitsByDictionary(hits);
  assert.deepEqual(groups.map((g) => [g.dict_index, g.dict_name, g.hits.length]), [
    [2, '词典 B', 2],
    [0, '词典 A', 1],
    [5, '词典 C', 3],
  ]);
  assert.deepEqual(groups.map((g) => g.hits.map(({ flatIndex }) => flatIndex)), [
    [0, 1],
    [2],
    [3, 4, 5],
  ]);
  assert.deepEqual(groups.flatMap((g) => g.hits.map(({ hit }) => hit.html)), [
    'B1', 'B2', 'A1', 'C1', 'C2', 'C3',
  ]);
});

test('查询结果归组：空输入或非法命中不会抛异常', () => {
  assert.deepEqual(groupLookupHitsByDictionary([]), []);
  assert.deepEqual(groupLookupHitsByDictionary(null), []);
  assert.deepEqual(
    groupLookupHitsByDictionary([null, {}, { dict_index: Number.NaN }, { dict_index: 1, html: 'ok' }]).length,
    1,
  );
});
