import test from 'node:test';
import assert from 'node:assert/strict';

import { setupOdecn } from '../ui/js/dict/odecn.js';

globalThis.Element = class Element {};

function fake(tagName) {
  return {
    tagName,
    dataset: {},
    style: {},
    attrs: {},
    handlers: {},
    setAttribute(k, v) { this.attrs[k] = String(v); },
    getAttribute(k) { return this.attrs[k] ?? null; },
    addEventListener(type, fn) { this.handlers[type] = fn; },
  };
}

test('ODECN：WFL 排名栏初始折叠词频明细，点击排名展开、点击明细收起', () => {
  const ri = fake('RI');
  const detail = fake('DP');
  ri.nextElementSibling = detail;
  const ranks = { querySelectorAll: (sel) => (sel === 'ri' ? [ri] : []) };
  const shadow = { querySelectorAll: (sel) => (sel === '.ODECN ranks' ? [ranks] : []) };

  setupOdecn(shadow);
  assert.equal(detail.style.display, 'none');
  assert.equal(ri.attrs.role, 'button');
  assert.equal(ri.attrs.tabindex, '0');
  assert.equal(ri.attrs['aria-expanded'], 'false');
  assert.match(ri.attrs.title, /词频分布/);

  const event = () => ({ prevented: false, stopped: false, preventDefault() { this.prevented = true; }, stopPropagation() { this.stopped = true; } });
  const click = event();
  ri.handlers.click(click);
  assert.equal(click.prevented, true);
  assert.equal(click.stopped, true);
  assert.equal(detail.style.display, 'table');
  assert.equal(ri.attrs['aria-expanded'], 'true');

  const detailClick = event();
  detail.handlers.click(detailClick);
  assert.equal(detailClick.stopped, true);
  assert.equal(detail.style.display, 'none');
  assert.equal(ri.attrs['aria-expanded'], 'false');

  const key = { ...event(), key: 'Enter' };
  ri.handlers.keydown(key);
  assert.equal(detail.style.display, 'table');
  assert.equal(ri.attrs['aria-expanded'], 'true');
});
