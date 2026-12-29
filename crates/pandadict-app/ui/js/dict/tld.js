/**
 * The Little Dict（TLD）：原词典用 fy.js 把可见的发音来源图标设为 display:block，
 * 否则 p.css 的 `.pf img{display:none}` 会隐藏整排图标，只留下空白行。
 * 这里复刻其可见性判断（不执行词典脚本）：只有锚点已被词典 CSS 设为
 * inline-block 的来源图标才显示，其他词典的 .pf 不受影响。
 */
export function setupTld(shadow) {
  const pf = shadow.querySelector('.pf');
  if (!pf || !shadow.querySelector('.hwrap, .word-frequency')) return;
  pf.querySelectorAll('a').forEach((link) => {
    const img = link.querySelector('img');
    if (!img) return;
    if (getComputedStyle(link).display === 'inline-block') {
      img.style.setProperty('display', 'block', 'important');
    }
  });
}
