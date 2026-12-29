import test from 'node:test';
import assert from 'node:assert/strict';

import { setupCentury21 } from '../ui/js/dict/century21.js';

function classes(...names) {
  const set = new Set(names);
  return {
    add: (...ns) => ns.forEach((n) => set.add(n)),
    contains: (n) => set.has(n),
  };
}

function font(color, attrs = {}) {
  return {
    classList: classes(),
    getAttribute(name) { return name === 'color' ? color : (attrs[name] ?? null); },
    hasAttribute(name) { return name in attrs; },
  };
}

test('21世纪英汉汉英：识别旧式配色并标记词头、词性、释义、例句和近义等语义', () => {
  const head = font('#FF0000');
  const pron = font('#FB8C42', { face: 'Kingsoft Phonetic Plain, Tahoma' });
  const title = font('#FB8C42');
  const pos = font('#04A6B5');
  const sense = font('#0000FF');
  const example = font('#9933FF');
  const sentence = font('#F80AB8');
  const note = font('#4F86B4');
  const related = font('#F27A04');
  const gloss = font('#330099');
  const hostClasses = classes();
  const shadow = {
    host: { classList: hostClasses },
    querySelectorAll: () => [head, pron, title, pos, sense, example, sentence, note, related, gloss],
  };
  setupCentury21(shadow);
  assert.equal(hostClasses.contains('pd-century21'), true);
  assert.equal(head.classList.contains('pd-21c-headword'), true);
  assert.equal(pron.classList.contains('pd-21c-pron'), true);
  assert.equal(title.classList.contains('pd-21c-accent-title'), true);
  assert.equal(pos.classList.contains('pd-21c-pos'), true);
  assert.equal(sense.classList.contains('pd-21c-sense'), true);
  assert.equal(example.classList.contains('pd-21c-example'), true);
  assert.equal(sentence.classList.contains('pd-21c-sentence'), true);
  assert.equal(note.classList.contains('pd-21c-note'), true);
  assert.equal(related.classList.contains('pd-21c-related'), true);
  assert.equal(gloss.classList.contains('pd-21c-gloss'), true);
});

test('21世纪英汉汉英：普通词典的少量 font 配色不会被误判', () => {
  const hostClasses = classes();
  const shadow = {
    host: { classList: hostClasses },
    querySelectorAll: () => [font('#FF0000'), font('#0000FF')],
  };
  setupCentury21(shadow);
  assert.equal(hostClasses.contains('pd-century21'), false);
});
