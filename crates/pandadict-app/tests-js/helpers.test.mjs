import test from 'node:test';
import assert from 'node:assert/strict';

import { escapeHtml, safeDecode, splitEntryTarget, entryLinkFallbackWords } from '../ui/js/utils.js';
import { badgeLabel, isSafeIconDataUrl } from '../ui/js/settings-helpers.js';

test('escapeHtml：转义 & < > " \' 五个 HTML 特殊字符', () => {
  assert.equal(
    escapeHtml(`<a href="x" title='y'>&</a>`),
    '&lt;a href=&quot;x&quot; title=&#39;y&#39;&gt;&amp;&lt;/a&gt;',
  );
});

test('escapeHtml：普通文本、中文与空串保持原样', () => {
  assert.equal(escapeHtml('熊猫词典 PandaDict 0.1.0'), '熊猫词典 PandaDict 0.1.0');
  assert.equal(escapeHtml(''), '');
});

test('escapeHtml：非字符串输入先做 String 转换', () => {
  assert.equal(escapeHtml(123), '123');
  assert.equal(escapeHtml(null), 'null');
  assert.equal(escapeHtml(undefined), 'undefined');
  assert.equal(escapeHtml(['<x>']), '&lt;x&gt;');
});

test('safeDecode：解码合法的百分号编码', () => {
  assert.equal(safeDecode('hello%20world'), 'hello world');
  assert.equal(safeDecode('%E7%86%8A%E7%8C%AB'), '熊猫');
  assert.equal(safeDecode('entry%3A%2F%2Fapple'), 'entry://apple');
});

test('safeDecode：非法/残缺编码原样返回而不抛异常', () => {
  assert.equal(safeDecode('100%'), '100%');
  assert.equal(safeDecode('%E7%86'), '%E7%86');
  assert.equal(safeDecode('%ZZ%'), '%ZZ%');
});

test('safeDecode：不把 + 当作空格', () => {
  assert.equal(safeDecode('a+b%20c'), 'a+b c');
});

test('splitEntryTarget：拆分词头与锚点，并在解码前区分字面 # 与锚点 #', () => {
  assert.deepEqual(splitEntryTarget('flower'), { word: 'flower', anchor: '', hasAnchor: false });
  assert.deepEqual(splitEntryTarget('flower#flower_2'), {
    word: 'flower', anchor: 'flower_2', hasAnchor: true,
  });
  assert.deepEqual(splitEntryTarget('#relatedentries'), {
    word: '', anchor: 'relatedentries', hasAnchor: true,
  });
  assert.deepEqual(splitEntryTarget('in the flower of somebody%27s youth'), {
    word: "in the flower of somebody's youth", anchor: '', hasAnchor: false,
  });
  assert.deepEqual(splitEntryTarget('rose%23literal#actual'), {
    word: 'rose#literal', anchor: 'actual', hasAnchor: true,
  });
  assert.deepEqual(splitEntryTarget('%23anchor'), {
    word: '#anchor', anchor: '', hasAnchor: false,
  });
  assert.deepEqual(splitEntryTarget('中文 词#锚点%20一'), {
    word: '中文 词', anchor: '锚点 一', hasAnchor: true,
  });
});

test('splitEntryTarget：空值、前后空白和残缺编码保持安全', () => {
  assert.deepEqual(splitEntryTarget(null), { word: '', anchor: '', hasAnchor: false });
  assert.deepEqual(splitEntryTarget('  word  '), { word: 'word', anchor: '', hasAnchor: false });
  assert.deepEqual(splitEntryTarget('bad#%E7%86'), { word: 'bad', anchor: '%E7%86', hasAnchor: true });
});

test('entryLinkFallbackWords：只对韦氏高阶的 ?g 标记回退，不剥掉词条自身的问号', () => {
  assert.deepEqual(entryLinkFallbackWords('Hilton Head Island?g'), ['Hilton Head Island']);
  assert.deepEqual(entryLinkFallbackWords('who goes there?'), []);
  assert.deepEqual(entryLinkFallbackWords("what's the good of something?"), []);
  assert.deepEqual(entryLinkFallbackWords('?g'), []);
  assert.deepEqual(entryLinkFallbackWords(''), []);
  assert.deepEqual(entryLinkFallbackWords(null), []);
});

test('badgeLabel：已知词典状态映射为中文徽标', () => {
  assert.equal(badgeLabel('ready'), '就绪');
  assert.equal(badgeLabel('passcode'), '需注册码');
  assert.equal(badgeLabel('unsupported'), '暂不支持');
  assert.equal(badgeLabel('failed'), '失败');
});

test('badgeLabel：未知状态原样返回', () => {
  assert.equal(badgeLabel('scanning'), 'scanning');
  assert.equal(badgeLabel(''), '');
  assert.equal(badgeLabel(undefined), undefined);
  assert.equal(badgeLabel('other-status'), 'other-status');
});

test('isSafeIconDataUrl：接受白名单 MIME 的 base64 data URL', () => {
  for (const icon of [
    'data:image/png;base64,iVBORw0KGgo=',
    'data:image/jpeg;base64,/9j/4AAQ',
    'data:image/gif;base64,R0lGODlh',
    'data:image/webp;base64,UklGRg==',
    'data:image/x-icon;base64,AAABAA==',
    'data:image/svg+xml;base64,PHN2Zy8+',
    'data:image/png;base64,ab+/==',
  ]) {
    assert.equal(isSafeIconDataUrl(icon), true, icon);
  }
});

test('isSafeIconDataUrl：拒绝脚本、远程地址与非白名单 MIME', () => {
  for (const icon of [
    'javascript:alert(1)',
    'https://evil.example/icon.png',
    'data:text/html;base64,PHNjcmlwdD4=',
    'data:image/bmp;base64,AAAA',
    'data:image/png,raw-data',
    'data:image/png;base64,',
    'data:image/png;base64,AAAA<script>',
    'data:image/png;base64,AAAA#frag',
    'data:image/svg+xml;charset=utf-8,<svg/>',
    'data:image/png;base64, AAAA',
  ]) {
    assert.equal(isSafeIconDataUrl(icon), false, JSON.stringify(icon));
  }
});

test('isSafeIconDataUrl：非字符串输入一律拒绝', () => {
  for (const icon of [null, undefined, 123, {}, [], true]) {
    assert.equal(isSafeIconDataUrl(icon), false, String(icon));
  }
});
