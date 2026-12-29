import test from 'node:test';
import assert from 'node:assert/strict';

import { COLLINS_TREND_MAX_YEAR, parseTrendData, renderTrendChart } from '../ui/js/dict/trend.js';

const sample = Array.from({ length: 301 }, (_, i) => `${300 - i}:${100 + i}`).join('|');

test('Collins Trends：原始键是 2008 年之前的年数，应换算为实际年份', () => {
  const rows = parseTrendData('300:358|299:437|1:268|0:242', 300);
  assert.equal(COLLINS_TREND_MAX_YEAR, 2008);
  assert.deepEqual(rows, [
    { y: 1708, c: 358 },
    { y: 1709, c: 437 },
    { y: 2007, c: 268 },
    { y: 2008, c: 242 },
  ]);
});

test('Collins Trends：默认 50 年应显示 1958 至 2008，共 51 个年度点', () => {
  const rows = parseTrendData(sample, 50);
  assert.equal(rows.length, 51);
  assert.equal(rows[0].y, 1958);
  assert.equal(rows.at(-1).y, 2008);
  assert.ok(rows.every((p, i) => i === 0 || p.y === rows[i - 1].y + 1));
});

test('Collins Trends：100 / 300 年范围应按原 JS 规则截取并升序排列', () => {
  assert.equal(parseTrendData(sample, 100)[0].y, 1908);
  assert.equal(parseTrendData(sample, 100).length, 101);
  assert.equal(parseTrendData(sample, 300)[0].y, 1708);
  assert.equal(parseTrendData(sample, 300).length, 301);
  const shuffled = parseTrendData('0:242|300:358|150:600', 300);
  assert.deepEqual(shuffled.map((p) => p.y), [1708, 1858, 2008]);
});

test('Collins Trends：忽略损坏片段，空串和单点不产生坐标数据', () => {
  assert.deepEqual(parseTrendData('bad|300:358||0:242|x:1', 300), [
    { y: 1708, c: 358 },
    { y: 2008, c: 242 },
  ]);
  assert.deepEqual(parseTrendData('', 50), []);
  assert.deepEqual(parseTrendData('300:358', 50), []);
  assert.deepEqual(parseTrendData('300:358', 300), [{ y: 1708, c: 358 }]);
});

test('Collins Trends：SVG 坐标轴输出实际年份而非 0/50 等相对键', () => {
  const chart = {
    clientWidth: 640,
    innerHTML: '',
    getAttribute(name) { return name === 'data-frequencydata' ? sample : null; },
    closest() { return { querySelector: () => ({ className: 'select 50 selected' }) }; },
  };
  renderTrendChart(chart);
  assert.match(chart.innerHTML, /<svg /);
  assert.match(chart.innerHTML, />1958<\/text>/);
  assert.match(chart.innerHTML, />2008<\/text>/);
  assert.match(chart.innerHTML, />1983<\/text>/);
  assert.doesNotMatch(chart.innerHTML, />50<\/text>/);
  assert.match(chart.innerHTML, /Last 50 years/);
  assert.match(chart.innerHTML, /aria-label="Trends · Last 50 years: 1958 to 2008"/);
});
