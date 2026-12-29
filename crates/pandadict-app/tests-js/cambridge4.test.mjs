import test from 'node:test';
import assert from 'node:assert/strict';

import { setupCambridge4 } from '../ui/js/dict/cambridge4.js';

globalThis.Element = class Element {};

function cls(...names) {
  const set = new Set(names);
  return {
    contains: (n) => set.has(n),
    toggle: (n, force) => {
      const on = force === undefined ? !set.has(n) : force;
      if (on) set.add(n); else set.delete(n);
      return on;
    },
  };
}

function fake({ tagName = 'DIV', ...classes } = {}) {
  return {
    tagName,
    classList: cls(...Object.keys(classes).filter((k) => classes[k])),
    style: {},
    attrs: {},
    handlers: {},
    setAttribute(k, v) { this.attrs[k] = v; },
    addEventListener(type, fn) { this.handlers[type] = fn; },
    click() {
      let prevented = false;
      this.handlers.click({ target: {}, preventDefault() { prevented = true; } });
      return prevented;
    },
  };
}

test('Cambridge4：More examples 默认折叠，点击展开/收起', () => {
  const heading = fake({ more_example_title: true });
  const examples = [fake({ en_example: true }), fake({ en_example: true })];
  const box = fake({ extraexamps: true });
  box.children = [heading, ...examples];
  const shadow = {
    querySelectorAll: (sel) => (sel === '.extraexamps' ? [box] : []),
  };
  setupCambridge4(shadow);
  assert.equal(heading.attrs['aria-expanded'], 'false');
  assert.equal(heading.style.cursor, 'pointer');
  assert.deepEqual(examples.map((e) => e.style.display), ['none', 'none']);
  assert.equal(heading.click(), true);
  assert.equal(heading.attrs['aria-expanded'], 'true');
  assert.deepEqual(examples.map((e) => e.style.display), ['', '']);
  assert.ok(examples.every((e) => e.classList.contains('active')));
  heading.click();
  assert.equal(heading.attrs['aria-expanded'], 'false');
  assert.deepEqual(examples.map((e) => e.style.display), ['none', 'none']);
});

test('Cambridge4：Idiom(s) 与 Phrasal verbs 默认折叠，点击展开/收起', () => {
  for (const name of ['idioms', 'phrasal_verbs']) {
    const heading = fake({ tagName: 'H3' });
    const items = [fake(), fake()];
    const box = fake({ [name]: true });
    box.children = [heading, ...items];
    const shadow = {
      querySelectorAll: (sel) => {
        if (sel === '.extraexamps') return [];
        return sel.includes(name) ? [box] : [];
      },
    };
    setupCambridge4(shadow);
    assert.equal(heading.attrs['aria-expanded'], 'false', name);
    assert.deepEqual(items.map((e) => e.style.display), ['none', 'none']);
    heading.click();
    assert.equal(heading.attrs['aria-expanded'], 'true', name);
    assert.deepEqual(items.map((e) => e.style.display), ['', '']);
    heading.click();
    assert.equal(heading.attrs['aria-expanded'], 'false', name);
  }
});
