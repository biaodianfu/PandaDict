import test from 'node:test';
import assert from 'node:assert/strict';

import { isPreviewSource } from '../ui/js/dict/image-preview.js';

test('图片预览只接受本地 data:image 与 blob: 图片地址', () => {
  assert.equal(isPreviewSource('data:image/png;base64,AAAA'), true);
  assert.equal(isPreviewSource('  data:image/jpeg;base64,AAAA  '), true);
  assert.equal(isPreviewSource('blob:https://app.local/123'), true);
  assert.equal(isPreviewSource('https://example.com/a.jpg'), false);
  assert.equal(isPreviewSource('file:///C:/a.jpg'), false);
  assert.equal(isPreviewSource('javascript:alert(1)'), false);
  assert.equal(isPreviewSource(''), false);
  assert.equal(isPreviewSource(null), false);
});
