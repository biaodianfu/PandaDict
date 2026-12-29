import test from 'node:test';
import assert from 'node:assert/strict';

import { setupTld } from '../ui/js/dict/tld.js';

function fakeImage() {
  const calls = [];
  return {
    calls,
    style: { setProperty: (...args) => calls.push(args) },
  };
}

test('TLD：按原 fy.js 逻辑显示 inline-block 来源的发音图标', () => {
  const visible = fakeImage();
  const hidden = fakeImage();
  const links = [
    { display: 'inline-block', img: visible },
    { display: 'none', img: hidden },
  ].map(({ display, img }) => ({
    display,
    querySelector: () => img,
  }));
  const pf = { querySelectorAll: () => links };
  const shadow = {
    querySelector: (sel) => (sel === '.pf' ? pf : sel.includes('.hwrap') ? {} : null),
  };
  const old = globalThis.getComputedStyle;
  globalThis.getComputedStyle = (el) => ({ display: el.display });
  try {
    setupTld(shadow);
  } finally {
    globalThis.getComputedStyle = old;
  }
  assert.deepEqual(visible.calls, [['display', 'block', 'important']]);
  assert.deepEqual(hidden.calls, []);
});

test('TLD：非 The Little Dict 内容不会改动 .pf 图片', () => {
  const img = fakeImage();
  let queried = 0;
  const pf = { querySelectorAll: () => { queried += 1; return [{ querySelector: () => img }]; } };
  const shadow = { querySelector: (sel) => (sel === '.pf' ? pf : null) };
  setupTld(shadow);
  assert.equal(queried, 0);
  assert.deepEqual(img.calls, []);
});
