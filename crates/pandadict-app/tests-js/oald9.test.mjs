import test from 'node:test';
import assert from 'node:assert/strict';

import { setupOald9 } from '../ui/js/dict/oald9.js';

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

test('OALD9：Collocations 默认折叠，点击标签/键盘可展开收起，点击正文链接不切换', () => {
  const body = { tagName: 'BODY' };
  const box = {
    tagName: 'UNBOX',
    classList: classList(),
    attrs: {},
    children: [body],
    handlers: {},
    setAttribute(k, v) { this.attrs[k] = String(v); },
    hasAttribute(k) { return k in this.attrs; },
    addEventListener(type, fn) { this.handlers[type] = fn; },
  };
  const shadow = {
    querySelectorAll: (sel) => (sel === 'unbox[type="colloc"]' ? [box] : []),
  };
  setupOald9(shadow);
  assert.equal(box.classList.contains('pd-unbox-folded'), true);
  assert.equal(box.attrs['aria-expanded'], 'false');
  assert.equal(box.attrs.role, 'button');
  assert.equal(box.attrs.tabindex, '0');
  const ev = (target, key) => ({
    target, key, preventDefault() {}, stopPropagation() {},
  });
  box.handlers.click(ev(body));
  assert.equal(box.classList.contains('pd-unbox-folded'), true);
  box.handlers.click(ev(box));
  assert.equal(box.classList.contains('pd-unbox-folded'), false);
  assert.equal(box.attrs['aria-expanded'], 'true');
  box.handlers.keydown(ev(box, 'Enter'));
  assert.equal(box.classList.contains('pd-unbox-folded'), true);
  box.handlers.keydown(ev(box, ' '));
  assert.equal(box.classList.contains('pd-unbox-folded'), false);
});
