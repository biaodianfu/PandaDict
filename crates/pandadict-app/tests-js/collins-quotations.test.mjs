import test from 'node:test';
import assert from 'node:assert/strict';

import { setupCollinsQuotations } from '../ui/js/dict/collins-quotations.js';

globalThis.Element = class Element {};

function cls(...names) {
  const set = new Set(names);
  return {
    contains: (n) => set.has(n),
    add: (n) => set.add(n),
    toggle: (n, force) => {
      const on = force === undefined ? !set.has(n) : force;
      if (on) set.add(n); else set.delete(n);
      return on;
    },
  };
}

function el(...classes) {
  return {
    classList: cls(...classes),
    attrs: {},
    handlers: {},
    setAttribute(k, v) { this.attrs[k] = v; },
    addEventListener(type, fn) { this.handlers[type] = fn; },
  };
}

test('Collins Overhaul：Quotations 默认折叠，点击或键盘可展开/收起', () => {
  const caption = el('quotation-caption', 'text_blue');
  const content = el('quotation');
  const note = el('note', 'type-quotation');
  note.children = [caption, content];
  const shadow = { querySelectorAll: (sel) => (sel === '.note.type-quotation' ? [note] : []) };
  setupCollinsQuotations(shadow);
  assert.equal(note.classList.contains('pd-quotation-folded'), true);
  assert.equal(caption.attrs.role, 'button');
  assert.equal(caption.attrs.tabindex, '0');
  assert.equal(caption.attrs['aria-expanded'], 'false');
  const event = (extra = {}) => ({
    target: {}, preventDefault() {}, stopPropagation() {}, ...extra,
  });
  caption.handlers.click(event());
  assert.equal(note.classList.contains('pd-quotation-folded'), false);
  assert.equal(caption.attrs['aria-expanded'], 'true');
  caption.handlers.keydown(event({ key: 'Enter' }));
  assert.equal(note.classList.contains('pd-quotation-folded'), true);
  assert.equal(caption.attrs['aria-expanded'], 'false');
  caption.handlers.keydown(event({ key: ' ' }));
  assert.equal(note.classList.contains('pd-quotation-folded'), false);
});
