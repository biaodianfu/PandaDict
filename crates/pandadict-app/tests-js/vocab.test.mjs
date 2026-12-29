import test from 'node:test';
import assert from 'node:assert/strict';

import {
  createVocabRuntime,
  parseVocabArgs,
  parseVocabCommand,
  VOCAB_METHODS,
} from '../ui/js/dict/vocab.js';

test('VOCAB_METHODS：与迁移前的白名单逐项一致且冻结不可篡改', () => {
  assert.deepEqual([...VOCAB_METHODS], ['h', 'o', 'b', 'v', 'l', 'n', 'p', 'c', 'e', 'g', 'x']);
  assert.equal(Object.isFrozen(VOCAB_METHODS), true);
  assert.throws(() => { VOCAB_METHODS.push('evil'); }, TypeError);
});

test('VOCAB_METHODS：不包含运行时数据字段、原型属性或任意脚本方法', () => {
  for (const name of [
    'Z', 'D', 'constructor', '__proto__', 'prototype', 'toString', 'valueOf', 'hasOwnProperty',
    'eval', 'alert', 'open', 'Function',
  ]) {
    assert.equal(VOCAB_METHODS.includes(name), false, name);
  }
});

test('parseVocabArgs：解析 this、整数、小数与单/双引号字符串', () => {
  assert.deepEqual(parseVocabArgs('this'), ['this']);
  assert.deepEqual(
    parseVocabArgs(`this, 0, 1, -2, 3.5, -0.5, 'hello', "world"`),
    ['this', 0, 1, -2, 3.5, -0.5, 'hello', 'world'],
  );
});

test('parseVocabArgs：空白与逗号都是分隔符，空输入返回空参数', () => {
  assert.deepEqual(parseVocabArgs(''), []);
  assert.deepEqual(parseVocabArgs('   '), []);
  assert.deepEqual(parseVocabArgs('  , , '), []);
  assert.deepEqual(parseVocabArgs('  this  ,  '), ['this']);
  assert.deepEqual(parseVocabArgs('1,2, 3 ,4'), [1, 2, 3, 4]);
});

test('parseVocabArgs：字符串支持反斜杠转义，引号/逗号/括号只是数据', () => {
  assert.deepEqual(parseVocabArgs(`'it\\'s', "say \\"hi\\""`), ["it's", 'say "hi"']);
  assert.deepEqual(parseVocabArgs(`'a, b(c)'`), ['a, b(c)']);
  assert.deepEqual(parseVocabArgs(`'<img src=x onerror=alert(1)>'`), ['<img src=x onerror=alert(1)>']);
});

test('parseVocabArgs：拒绝任意表达式、函数调用与属性访问（恶意输入）', () => {
  for (const bad of [
    'window.alert(1)',
    'this.owner.constructor(1)',
    'this, alert(1)',
    'this, () => 1',
    'this; alert(1)',
    "this, 'x' + alert(1)",
    'this, `x`',
    'this, /x/',
    'this, true',
    'this, false',
    'this, null',
    'this, {a: 1}',
    'this, [1]',
    'this, (1)',
    'this, this.constructor',
    'this, $$',
    'alert(1)//',
    '((()=>{alert(1)})())',
  ]) {
    assert.equal(parseVocabArgs(bad), null, bad);
  }
});

test('parseVocabArgs：拒绝未闭合字符串、非法数字与 this 边界不成立的输入', () => {
  assert.equal(parseVocabArgs(`'unterminated`), null);
  assert.equal(parseVocabArgs(`"unterminated`), null);
  assert.equal(parseVocabArgs(`'a' 'b`), null);
  assert.equal(parseVocabArgs(`this, 'a' 'b`), null);
  assert.equal(parseVocabArgs('thisx'), null);
  assert.equal(parseVocabArgs('this1'), null);
  assert.equal(parseVocabArgs('this_'), null);
  assert.equal(parseVocabArgs('this$'), null);
  assert.equal(parseVocabArgs('this extra'), null);
  assert.equal(parseVocabArgs('1.'), null);
  assert.equal(parseVocabArgs('-'), null);
  assert.equal(parseVocabArgs('+1'), null);
  assert.equal(parseVocabArgs('0x10'), null);
  assert.equal(parseVocabArgs('NaN'), null);
  assert.equal(parseVocabArgs('Infinity'), null);
});

test('parseVocabArgs：非字符串输入返回 null 而不抛异常', () => {
  for (const bad of [null, undefined, 42, true, {}, ['this']]) {
    assert.equal(parseVocabArgs(bad), null, String(bad));
  }
});

test('parseVocabCommand：合法命令解析出白名单方法与字面量参数', () => {
  assert.deepEqual(parseVocabCommand('v0r.h(this, 2)'), { method: 'h', args: ['this', 2] });
  assert.deepEqual(parseVocabCommand('v0r.o(this)'), { method: 'o', args: ['this'] });
  assert.deepEqual(
    parseVocabCommand(`v0r.l(this, 'data:audio/mpeg;base64,AAAA')`),
    { method: 'l', args: ['this', 'data:audio/mpeg;base64,AAAA'] },
  );
  assert.deepEqual(parseVocabCommand('v0r.g()'), { method: 'g', args: [] });
  assert.deepEqual(parseVocabCommand('v0r.x()'), { method: 'x', args: [] });
  // 后端 sanitize.rs 实际改写出的命令形状
  assert.deepEqual(parseVocabCommand('v0r.h(this,0)'), { method: 'h', args: ['this', 0] });
  assert.deepEqual(parseVocabCommand(`v0r.l(this,'F/a b')`), { method: 'l', args: ['this', 'F/a b'] });
  assert.deepEqual(parseVocabCommand(`v0r.v(this,'F/x')`), { method: 'v', args: ['this', 'F/x'] });
  assert.deepEqual(parseVocabCommand('v0r.n(this)'), { method: 'n', args: ['this'] });
});

test('parseVocabCommand：拒绝未授权方法、原型属性、非 v0r 前缀', () => {
  for (const bad of [
    'v0r.alert(1)',
    'v0r.constructor(1)',
    'v0r.valueof()',
    'v0r.toString()',
    'v0r.D(1)',
    'v0r.Z()',
    'v0r.__proto__()',
    'v0r.H(this)',
    'V0R.h(this)',
    'window.v0r.h(this)',
    'v0r.hx(this)',
    'v0r.h(this',
    'v0r.h(this) ',
    ' v0r.h(this)',
  ]) {
    assert.equal(parseVocabCommand(bad), null, bad);
  }
});

test('parseVocabCommand：拒绝在命令后拼接语句或注入表达式', () => {
  for (const bad of [
    'v0r.h(this, 1);alert(1)',
    'v0r.h(this),alert(1)',
    'v0r.h(this); window.evil()',
    'v0r.h(window.alert(1))',
    `v0r.h(this, 'a' + 'b')`,
    'v0r.h(this, true)',
    'v0r.h(this, null)',
    'v0r.h(this, /x/)',
    'v0r.h(this, `x`)',
    'v0r.h(this, "unterminated)',
    'v0r.h(this, eval("1"))',
  ]) {
    assert.equal(parseVocabCommand(bad), null, bad);
  }
});

test('parseVocabCommand：非字符串命令返回 null', () => {
  for (const bad of [null, undefined, 0, {}, ['v0r.h(this)']]) {
    assert.equal(parseVocabCommand(bad), null, String(bad));
  }
});

test('Vocabulary 例句导航：使用本地例句逐条翻页，并在边界禁用 Prev/Next', () => {
  const makeControl = (initial) => {
    const names = new Set([initial]);
    return {
      attrs: {},
      style: {},
      classList: {
        contains: (n) => names.has(n),
        add: (...ns) => ns.forEach((n) => names.add(n)),
        remove: (...ns) => ns.forEach((n) => names.delete(n)),
        toggle: (n, force) => {
          const on = force === undefined ? !names.has(n) : force;
          if (on) names.add(n); else names.delete(n);
          return on;
        },
      },
      setAttribute(k, v) { this.attrs[k] = String(v); },
    };
  };
  const v = createVocabRuntime();
  const container = { innerHTML: 'E1' };
  const prev = makeControl('e');
  const next = makeControl('n');
  const all = { textContent: 'All Sources', style: {}, attrs: {}, setAttribute(k, v) { this.attrs[k] = String(v); } };
  const status = { textContent: '' };
  const options = [makeControl(), makeControl(), makeControl()];
  const w = {
    2: 1,
    4: ['E1', 'E2', 'E3'],
    choices: [
      { name: 'All Sources', pages: ['E1', 'E2', 'E3'] },
      { name: 'Washington Post', pages: ['E1'] },
      { name: 'Golf Digest', pages: ['E2'] },
    ],
    choice: 0,
    container,
    dd: { style: { display: 'none' } },
    all,
    prev,
    next,
    status,
    options,
  };

  v.n(w);
  assert.equal(container.innerHTML, 'E2');
  assert.equal(status.textContent, '2 / 3');
  assert.equal(prev.classList.contains('n'), true);
  assert.equal(next.classList.contains('e'), false);
  v.n(w);
  assert.equal(container.innerHTML, 'E3');
  assert.equal(status.textContent, '3 / 3');
  assert.equal(next.classList.contains('e'), true);
  assert.equal(next.attrs['aria-disabled'], 'true');
  v.n(w);
  assert.equal(container.innerHTML, 'E3');
  v.p(w);
  assert.equal(container.innerHTML, 'E2');
  assert.equal(next.attrs['aria-disabled'], 'false');

  v.e(all, w);
  assert.equal(w.dd.style.display, 'block');
  assert.equal(all.style.visibility, 'hidden');
  assert.equal(all.attrs['aria-expanded'], 'true');
  v.c(options[1], 1, w);
  assert.equal(container.innerHTML, 'E1');
  assert.equal(all.textContent, 'Washington Post');
  assert.equal(all.style.visibility, 'visible');
  assert.equal(w.dd.style.display, 'none');
  assert.equal(status.textContent, '1 / 1');
  assert.equal(prev.classList.contains('e'), true);
  assert.equal(next.classList.contains('e'), true);
  assert.deepEqual(options.map((o) => o.attrs['aria-selected']), ['false', 'true', 'false']);

  v.n(w);
  v.p(w);
  assert.equal(container.innerHTML, 'E1');
  v.c(options[0], 0, w);
  assert.equal(container.innerHTML, 'E1');
  assert.equal(status.textContent, '1 / 3');
  assert.equal(prev.classList.contains('e'), true);
  assert.equal(next.classList.contains('n'), true);
});
