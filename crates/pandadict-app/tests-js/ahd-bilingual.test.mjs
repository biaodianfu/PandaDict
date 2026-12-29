import test from 'node:test';
import assert from 'node:assert/strict';

import { setupAhdBilingual } from '../ui/js/dict/ahd-bilingual.js';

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

function fake(tagName, ...names) {
  const style = { display: '' };
  style.removeProperty = (name) => { if (name === 'display') style.display = ''; };
  return {
    tagName,
    classList: cls(...names),
    dataset: {},
    style,
    attrs: {},
    handlers: {},
    children: [],
    setAttribute(k, v) { this.attrs[k] = String(v); },
    getAttribute(k) { return this.attrs[k] ?? null; },
    hasAttribute(k) { return k in this.attrs; },
    matches(selector) {
      return selector.split(',').some((part) => {
        const required = part.trim().split('.').filter(Boolean);
        return required.every((name) => this.classList.contains(name));
      });
    },
    addEventListener(type, fn) { this.handlers[type] = fn; },
  };
}

test('AHD 英汉双解：默认隐藏中文，点击英文显示对应中文，trans 按钮切换全部', () => {
  const entry = fake('SPAN', 'ahd3e_entry');
  const button = fake('SPAN', 'ahd3e_show_all');
  const definition = fake('SPAN', 'ahd3e_define');
  const english = fake('SPAN', 'ahd3e_en_define', 'ahd3e_switch_lang', 'switch_siblings');
  const chinese = fake('SPAN', 'ahd3e_chn', 'ahd3e_cn_define');
  definition.children = [english, chinese];
  english.parentElement = definition;
  chinese.parentElement = definition;
  const shadow = {
    querySelectorAll(selector) {
      if (selector === '.ahd3e_entry') return [entry];
      if (selector === '.ahd3e_chn') return [chinese];
      if (selector === '.ahd3e_show_all') return [button];
      if (selector.includes('.ahd3e_switch_lang')) return [english];
      return [];
    },
  };

  setupAhdBilingual(shadow);
  assert.equal(chinese.style.display, 'none');
  assert.equal(english.attrs.role, 'button');
  assert.equal(english.attrs['aria-expanded'], 'false');
  assert.equal(button.attrs['aria-pressed'], 'false');

  const click = {
    defaultPrevented: false,
    preventDefault() { this.defaultPrevented = true; },
    stopPropagation() {},
  };
  english.handlers.click(click);
  assert.equal(click.defaultPrevented, true);
  assert.equal(chinese.style.display, '');
  assert.equal(english.attrs['aria-expanded'], 'true');
  english.handlers.click(click);
  assert.equal(chinese.style.display, 'none');
  assert.equal(english.attrs['aria-expanded'], 'false');

  button.handlers.click(click);
  assert.equal(chinese.style.display, '');
  assert.equal(button.classList.contains('active'), true);
  assert.equal(button.attrs['aria-pressed'], 'true');
  assert.equal(english.attrs['aria-expanded'], 'true');
  button.handlers.keydown({ key: 'Enter', preventDefault() {}, stopPropagation() {} });
  assert.equal(chinese.style.display, 'none');
  assert.equal(button.classList.contains('active'), false);
  assert.equal(button.attrs['aria-pressed'], 'false');
});
