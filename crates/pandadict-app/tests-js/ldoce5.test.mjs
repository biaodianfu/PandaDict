import test from 'node:test';
import assert from 'node:assert/strict';

import { clearLdoce5SwitchAnimation } from '../ui/js/dict/ldoce5.js';

function styled(entries) {
  const values = new Map(entries);
  return {
    values,
    style: {
      getPropertyValue(name) { return values.get(name) || ''; },
      removeProperty(name) { values.delete(name); },
    },
  };
}

test('LDOCE5++：清理 switchcross 背景动画，同时保留隐藏义项的 display:none', () => {
  const visible = styled([
    ['-webkit-animation', 'switchcross 0.01s linear 5s forwards'],
    ['display', 'block'],
  ]);
  const hidden = styled([
    ['-webkit-animation', 'switchcross 0.01s linear 5s forwards'],
    ['display', 'none'],
  ]);
  const otherAnimation = styled([['animation', 'somethingElse 1s infinite']]);
  const shadow = {
    querySelectorAll(selector) {
      assert.equal(selector, '.Sense.Subentry');
      return [visible, hidden, otherAnimation];
    },
  };
  assert.equal(clearLdoce5SwitchAnimation(shadow), 2);
  assert.equal(visible.style.getPropertyValue('-webkit-animation'), '');
  assert.equal(hidden.style.getPropertyValue('-webkit-animation'), '');
  assert.equal(visible.style.getPropertyValue('display'), 'block');
  assert.equal(hidden.style.getPropertyValue('display'), 'none');
  assert.equal(otherAnimation.style.getPropertyValue('animation'), 'somethingElse 1s infinite');
});
