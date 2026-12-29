import test from 'node:test';
import assert from 'node:assert/strict';

import {
  DICT_ACTIONS,
  parseDictAction,
  runDictAction,
} from '../ui/js/dict/actions.js';

test('DICT_ACTIONS：固定动作表冻结且只包含已知安全动作', () => {
  assert.deepEqual([...DICT_ACTIONS], [
    'toggle',
    'show-at-link',
    'toggle-image',
    'toggle-active',
    'toggle-enlarger',
    'toggle-hide',
    'toggle-infl',
    'expand-big',
    'expand-thumb',
    'show-next-image',
    'show-previous-image',
    'show-tab-0',
    'show-tab-1',
    'show-tab-2',
    'show-tab-3',
  ]);
  assert.equal(Object.isFrozen(DICT_ACTIONS), true);
  assert.throws(() => { DICT_ACTIONS.push('alert'); }, TypeError);
});

test('parseDictAction：接受白名单动作名（允许首尾空白）', () => {
  for (const action of DICT_ACTIONS) {
    assert.equal(parseDictAction(action), action);
    assert.equal(parseDictAction(` ${action} `), action);
  }
});

test('parseDictAction：拒绝任意脚本、表达式、参数、属性访问和大小写变体', () => {
  for (const bad of [
    '',
    '   ',
    'alert(1)',
    'eval',
    'toggle(this)',
    'toggle-image()',
    'toggle-image;alert(1)',
    'toggle-image alert(1)',
    'toggle-image" onclick="alert(1)',
    'toggle_image',
    'Toggle-Image',
    'TOGGLE',
    'v0r.h(this,0)',
    'window.alert(1)',
    'constructor',
    '__proto__',
    'toString',
    'valueOf',
    'hasOwnProperty',
    'toggle-image\0',
    'toggle-image,expand-big',
    'toggle-image+expand-big',
    'toggle-image/**/',
  ]) {
    assert.equal(parseDictAction(bad), null, JSON.stringify(bad));
  }
});

test('parseDictAction：非字符串输入返回 null 而不抛异常', () => {
  for (const bad of [null, undefined, 0, 1, true, {}, ['toggle'], Symbol('toggle')]) {
    assert.equal(parseDictAction(bad), null, String(bad));
  }
});

test('runDictAction：拒绝未知动作和非元素，不执行任何字符串', () => {
  assert.equal(runDictAction('alert', { nodeType: 1 }), false);
  assert.equal(runDictAction('toggle', null), false);
  assert.equal(runDictAction('toggle', {}), false);
  assert.equal(runDictAction('toString', { nodeType: 1 }), false);
  assert.equal(runDictAction('__proto__', { nodeType: 1 }), false);
});

test('runDictAction：toggle-image 只切 class 与 maxHeight，不写 innerHTML/onclick', () => {
  const classes = new Set(['imgholder']);
  const style = {
    maxHeight: '',
    removeProperty(name) { if (name === 'max-height') this.maxHeight = ''; },
  };
  const fake = {
    nodeType: 1,
    style,
    classList: {
      toggle(name) {
        if (classes.has(name)) { classes.delete(name); return false; }
        classes.add(name);
        return true;
      },
    },
  };
  assert.equal(runDictAction('toggle-image', fake), true);
  assert.equal(classes.has('pd-img-expanded'), true);
  assert.equal(style.maxHeight, 'none');
  assert.equal(runDictAction('toggle-image', fake), true);
  assert.equal(classes.has('pd-img-expanded'), false);
  assert.equal(style.maxHeight, '');
  assert.equal(Object.hasOwn(fake, 'innerHTML'), false);
});

test('runDictAction：牛朗韦柯反查合集只显示所选 tab 的内容并更新选中配色', () => {
  const make = (cls) => ({
    style: {},
    classList: { contains: (name) => name === cls },
  });
  const titles = Array.from({ length: 4 }, () => make('each_smgs'));
  const contents = Array.from({ length: 4 }, () => make('dict_content_display'));
  contents[0].style.display = 'block';
  contents[1].style.display = 'none';
  contents[2].style.display = 'none';
  contents[3].style.display = 'none';
  const section = { children: contents };
  titles.parentElement = {
    children: titles,
    nextElementSibling: { nextElementSibling: section },
  };
  const clicked = { nodeType: 1, parentElement: titles.parentElement };

  for (const index of [1, 2, 3, 0]) {
    assert.equal(runDictAction(`show-tab-${index}`, clicked), true);
    assert.deepEqual(contents.map((c) => c.style.display), ['none', 'none', 'none', 'none'].map((_, i) => (
      i === index ? 'block' : 'none'
    )));
    assert.deepEqual(titles.map((t) => t.style.background), titles.map((_, i) => (
      i === index ? '#0072c6' : '#efefef'
    )));
    assert.deepEqual(titles.map((t) => t.style.color), titles.map((_, i) => (
      i === index ? '#FFFFFF' : '#0072c6'
    )));
  }
  assert.equal(runDictAction('show-tab-4', clicked), false);
  assert.equal(runDictAction('show-tab-3', { nodeType: 1, parentElement: null }), false);
});
