/**
 * 21世纪英汉汉英双向词典：原 MDX 是无 CSS/JS 的扁平旧式 HTML，只靠
 * `<font color>` 与 `<br>` 区分词头、音标、词性、释义、例句和近义/补充说明。
 * 这里识别其调色板，给各色字体加语义 class，由 dictionary-overrides.css
 * 做现代的字号层级、间距、缩进与浅色标签；不改写词条文字或数据。
 */
const ROLE_BY_COLOR = Object.freeze({
  '#FF0000': 'pd-21c-headword',
  '#04A6B5': 'pd-21c-pos',
  '#0000FF': 'pd-21c-sense',
  '#9933FF': 'pd-21c-example',
  '#F80AB8': 'pd-21c-sentence',
  '#4F86B4': 'pd-21c-note',
  '#F27A04': 'pd-21c-related',
  '#330099': 'pd-21c-gloss',
  '#006699': 'pd-21c-trans',
  '#046AA4': 'pd-21c-idiom',
  '#9900CC': 'pd-21c-form',
});

export function setupCentury21(shadow) {
  const fonts = Array.from(shadow.querySelectorAll('font[color]'));
  if (!fonts.length) return;
  const colors = new Set(fonts.map((el) => String(el.getAttribute('color') || '').toUpperCase()));
  const hasPhoneticFace = fonts.some((el) => /Kingsoft Phonetic/i.test(el.getAttribute('face') || ''));
  const paletteHits = ['#FF0000', '#04A6B5', '#0000FF', '#9933FF', '#F80AB8']
    .filter((color) => colors.has(color)).length;
  if (!hasPhoneticFace && paletteHits < 4) return;

  shadow.host.classList.add('pd-century21');
  fonts.forEach((el) => {
    const color = String(el.getAttribute('color') || '').toUpperCase();
    let role = ROLE_BY_COLOR[color];
    // #FB8C42 音标带原版 Kingsoft 字体，作为义项/例句配色；同色的
    // 【同義字】等小标题没有 face，单独标成 accent title。
    if (color === '#FB8C42') {
      role = el.hasAttribute('face') ? 'pd-21c-pron' : 'pd-21c-accent-title';
    }
    if (role) el.classList.add(role);
  });
}
