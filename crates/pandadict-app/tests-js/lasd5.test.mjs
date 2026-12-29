import test from 'node:test';
import assert from 'node:assert/strict';

import { setupLasd5 } from '../ui/js/dict/lasd5.js';

function classList(...names) {
  const set = new Set(names);
  return {
    contains: (n) => set.has(n),
    add: (...ns) => ns.forEach((n) => set.add(n)),
    toggle: (n, force) => {
      const on = force === undefined ? !set.has(n) : force;
      if (on) set.add(n); else set.delete(n);
      return on;
    },
  };
}

function el(...classes) {
  return {
    classList: classList(...classes),
    attrs: {},
    handlers: {},
    setAttribute(k, v) { this.attrs[k] = String(v); },
    hasAttribute(k) { return k in this.attrs; },
    addEventListener(type, fn) { this.handlers[type] = fn; },
  };
}

test('LASD5：ColloBox 默认折叠，点击标题/键盘展开和收起', () => {
  const heading = el('heading');
  const section = el('section');
  const box = el('collobox');
  box.children = [heading, section];
  const shadow = { querySelectorAll: (sel) => (sel === 'collobox' ? [box] : []) };
  setupLasd5(shadow);
  assert.equal(box.classList.contains('pd-collobox-folded'), true);
  assert.equal(heading.attrs['aria-expanded'], 'false');
  assert.equal(heading.attrs.role, 'button');
  assert.equal(heading.attrs.tabindex, '0');
  const ev = (key) => ({ key, preventDefault() {}, stopPropagation() {} });
  heading.handlers.click(ev());
  assert.equal(box.classList.contains('pd-collobox-folded'), false);
  assert.equal(heading.attrs['aria-expanded'], 'true');
  heading.handlers.keydown(ev('Enter'));
  assert.equal(box.classList.contains('pd-collobox-folded'), true);
  assert.equal(heading.attrs['aria-expanded'], 'false');
  heading.handlers.keydown(ev(' '));
  assert.equal(box.classList.contains('pd-collobox-folded'), false);
});
