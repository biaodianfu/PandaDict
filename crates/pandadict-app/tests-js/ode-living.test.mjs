import test from 'node:test';
import assert from 'node:assert/strict';

import { setupOdeLiving } from '../ui/js/dict/ode-living.js';

globalThis.Element = class Element {};

function cls(...names) {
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

function element(tagName, ...classes) {
  return {
    tagName,
    classList: cls(...classes),
    attrs: {},
    handlers: {},
    style: {},
    textContent: '',
    setAttribute(k, v) { this.attrs[k] = String(v); },
    getAttribute(k) { return this.attrs[k] ?? null; },
    hasAttribute(k) { return k in this.attrs; },
    addEventListener(type, fn) { this.handlers[type] = fn; },
    querySelector(sel) { return sel === 'svg' && this.hasSvg ? {} : null; },
    insertAdjacentHTML(position, markup) {
      if (position !== 'beforeend') return;
      this.insertedHtml = (this.insertedHtml || '') + markup;
      this.hasSvg = true;
    },
  };
}

test('ODE Living：Example sentences / Synonyms 按钮可展开收起并同步 active 状态', () => {
  const caption = element('SPAN', 'buttoncaption', 'normal');
  caption.textContent = 'Example sentences';
  const button = element('SPAN', 'button');
  button.textContent = 'Example sentencesExamples';
  button.querySelector = (sel) => (sel === '.buttoncaption.normal' ? caption : null);
  const moreInfo = element('DIV', 'moreInfo');
  const panel = element('DIV', 'exg');
  moreInfo.nextElementSibling = panel;
  button.closest = (sel) => (sel === '.moreInfo' ? moreInfo : null);
  const logo = element('DIV', 'entryLogo');
  const logoContainer = element('DIV', 'container');
  logoContainer.textContent = ' ';
  logoContainer.closest = (sel) => (sel === '.us' ? null : logo);
  const body = element('DIV', 'OELDBody');
  body.querySelectorAll = (sel) => {
    if (sel === '.moreInfo .button') return [button];
    if (sel === '.entryLogo .container') return [logoContainer];
    return [];
  };
  const shadow = { querySelector: (sel) => (sel === '.OELDBody' ? body : null) };
  setupOdeLiving(shadow);
  assert.equal(button.attrs.role, 'button');
  assert.equal(button.attrs['aria-label'], '展开或收起 Example sentences');
  assert.equal(button.attrs['aria-expanded'], 'false');
  assert.equal(panel.style.display, 'none');
  assert.ok(logoContainer.insertedHtml?.includes('id="logo_OELD"'));
  assert.equal(logo.classList.contains('pd-empty-logo'), false);
  setupOdeLiving(shadow);
  assert.equal(logoContainer.insertedHtml.match(/id="logo_OELD"/g)?.length, 1, '重复初始化不应重复插入 SVG');
  const ev = { target: {}, preventDefault() {}, stopPropagation() {} };
  button.handlers.click(ev);
  assert.equal(button.classList.contains('active'), true);
  assert.equal(moreInfo.classList.contains('active'), true);
  assert.equal(panel.style.display, 'block');
  assert.equal(button.attrs['aria-expanded'], 'true');
  button.handlers.keydown({ ...ev, key: 'Enter' });
  assert.equal(button.classList.contains('active'), false);
  assert.equal(panel.style.display, 'none');
  button.handlers.click(ev);
  panel.handlers.click(ev);
  assert.equal(button.classList.contains('active'), false);
});
