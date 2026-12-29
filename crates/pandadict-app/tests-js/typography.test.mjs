import test from 'node:test';
import assert from 'node:assert/strict';

import {
  dictionaryRootFontFamily,
  isIconFontFamily,
  normalizeDictionaryTypography,
  primaryFontFamily,
} from '../ui/js/dict/typography.js';

test('词典字体：识别主字体、图标字体与系统字体栈', () => {
  assert.equal(primaryFontFamily('"Segoe UI Variable Text", "Segoe UI", sans-serif'), 'segoe ui variable text');
  assert.equal(primaryFontFamily("'coresym'"), 'coresym');
  assert.equal(isIconFontFamily('coresym, sans-serif'), true);
  assert.equal(isIconFontFamily("'oalecd9', 'Segoe UI Symbol'"), true);
  assert.equal(isIconFontFamily('"Segoe UI", "Microsoft YaHei UI", sans-serif'), false);
  assert.equal(isIconFontFamily(''), false);
});

test('词典字体：保护 PUA 图标并标记使用现代排版的 host', () => {
  function fakeElement(tagName, family = '') {
    const classes = new Set();
    return {
      tagName,
      family,
      marked: false,
      classList: {
        add(name) { classes.add(name); if (name === 'pd-icon-font') this.marked = true; },
        contains(name) { return classes.has(name); },
      },
    };
  }
  const normal = fakeElement('SPAN', '"Times New Roman", serif');
  const icon = fakeElement('SPAN', '"coresym", sans-serif');
  const italicIcon = fakeElement('I', '"Segoe UI", sans-serif');
  const style = fakeElement('STYLE', '"coresym"');
  const host = fakeElement('DIV');
  const shadow = { host, querySelectorAll: () => [normal, icon, italicIcon, style] };
  const old = globalThis.getComputedStyle;
  globalThis.getComputedStyle = (el) => ({ fontFamily: el.family });
  let marked;
  try { marked = normalizeDictionaryTypography(shadow); } finally { globalThis.getComputedStyle = old; }

  assert.equal(marked, 2);
  assert.equal(icon.classList.contains('pd-icon-font'), true);
  assert.equal(italicIcon.classList.contains('pd-icon-font'), true);
  assert.equal(normal.classList.contains('pd-icon-font'), false);
  assert.equal(style.classList.contains('pd-icon-font'), false);
  assert.equal(host.classList.contains('pd-modern-type'), false);
  assert.equal(host.classList.contains('pd-native-typography'), false);
});

test('词典字体：读取词典 body/html 根字体到 host，后声明/!important 遵循级联', () => {
  const rule = (selectorText, family, priority = '') => ({
    type: 1,
    selectorText,
    style: {
      getPropertyValue(name) { return name === 'font-family' ? family : ''; },
      getPropertyPriority(name) { return name === 'font-family' ? priority : ''; },
    },
  });
  const style = (rules) => ({ sheet: { cssRules: rules } });
  const shadow = {
    querySelectorAll(selector) {
      if (selector !== 'style') return [];
      return [
        style([rule('html', 'Georgia, serif'), rule('body', 'Optima, sans-serif')]),
        style([rule('body', 'Later sans')]),
      ];
    },
  };
  assert.equal(dictionaryRootFontFamily(shadow), 'Later sans');

  const important = {
    querySelectorAll: () => [style([
      rule('body', 'First important, serif', 'important'),
      rule('body', 'Later normal, sans-serif'),
    ])],
  };
  assert.equal(dictionaryRootFontFamily(important), 'First important, serif');

  const listSelector = {
    querySelectorAll: () => [style([{ ...rule('body, .macmillan', 'Georgia, serif') }])],
  };
  assert.equal(dictionaryRootFontFamily(listSelector), 'Georgia, serif');
  assert.equal(dictionaryRootFontFamily({ querySelectorAll: () => [] }), '');
});

test('词典字体：body 字体成为 host 内联字体，没有声明时沿用软件默认', () => {
  const makeHost = () => {
    const classes = new Set(['pd-modern-type', 'pd-native-typography']);
    const style = new Map([['font-family', 'old inline']]);
    return {
      style: {
        setProperty(name, value) { style.set(name, value); },
        removeProperty(name) { style.delete(name); },
        getPropertyValue(name) { return style.get(name) || ''; },
      },
      classList: {
        add(name) { classes.add(name); },
        remove(...names) { names.forEach((name) => classes.delete(name)); },
        contains(name) { return classes.has(name); },
      },
    };
  };
  const makeShadow = (rules) => {
    const host = makeHost();
    const styleNode = { sheet: { cssRules: rules } };
    return {
      host,
      querySelectorAll(selector) {
        if (selector === 'style') return [styleNode];
        if (selector === '*') return [];
        return [];
      },
    };
  };
  const bodyRule = {
    type: 1,
    selectorText: 'body',
    style: {
      getPropertyValue(name) { return name === 'font-family' ? '"Times New Roman", serif' : ''; },
      getPropertyPriority() { return ''; },
    },
  };
  const withFont = makeShadow([bodyRule]);
  normalizeDictionaryTypography(withFont);
  assert.equal(withFont.host.style.getPropertyValue('font-family'), '"Times New Roman", serif');
  assert.equal(withFont.host.classList.contains('pd-modern-type'), false);
  assert.equal(withFont.host.classList.contains('pd-native-typography'), false);

  const withoutFont = makeShadow([]);
  normalizeDictionaryTypography(withoutFont);
  assert.equal(withoutFont.host.style.getPropertyValue('font-family'), '');
});

test('词典字体：新世纪英汉自带 Lora 根字体继续保留，不切换为软件默认', () => {
  const hostClasses = new Set(['pd-modern-type']);
  const hostStyle = new Map();
  const host = {
    style: {
      setProperty(name, value) { hostStyle.set(name, value); },
      removeProperty(name) { hostStyle.delete(name); },
    },
    classList: {
      add(name) { hostClasses.add(name); },
      remove(...names) { names.forEach((name) => hostClasses.delete(name)); },
      contains(name) { return hostClasses.has(name); },
    },
  };
  const elementClasses = new Set();
  const sense = {
    tagName: 'DIV',
    classList: { add(name) { elementClasses.add(name); }, contains(name) { return elementClasses.has(name); } },
  };
  const shadow = {
    host,
    querySelectorAll: (selector) => (selector === 'style' ? [{
      sheet: { cssRules: [{
        type: 1,
        selectorText: 'body',
        style: {
          getPropertyValue(name) { return name === 'font-family' ? 'Lora,"Microsoft Yahei UI","PingFang SC"' : ''; },
          getPropertyPriority() { return ''; },
        },
      }] },
    }] : [sense]),
  };
  const old = globalThis.getComputedStyle;
  globalThis.getComputedStyle = () => ({ fontFamily: 'Lora, sans-serif' });
  try {
    normalizeDictionaryTypography(shadow);
  } finally {
    globalThis.getComputedStyle = old;
  }
  assert.equal(hostClasses.has('pd-native-typography'), false);
  assert.equal(hostClasses.has('pd-modern-type'), false);
  assert.equal(hostStyle.get('font-family'), 'Lora,"Microsoft Yahei UI","PingFang SC"');
});
