/**
 * Chromium 会把 `@font-face` 限制在声明它的 Shadow Root 内，但伪元素图标字体
 * 在部分 WebView2 版本里不能可靠解析 Shadow 内字体。把各词典的 @font-face
 * 同步登记到文档级样式表，让 coresym / icomoon / Optima 等在 Shadow DOM 中正常加载。
 *
 * 仍然只登记净化后 HTML 中已有的字体规则（CSP font-src 仅允许 self/data），
 * 不新增远程请求，也不执行任何脚本。
 */
const registered = new Set();

function globalFontStyle() {
  let style = document.getElementById('pd-global-fontfaces');
  if (!style) {
    style = document.createElement('style');
    style.id = 'pd-global-fontfaces';
    document.head.appendChild(style);
  }
  return style;
}

/** 返回本次新登记的字体规则数。 */
export function hoistShadowFontFaces(shadow) {
  if (!shadow) return 0;
  const pending = [];
  shadow.querySelectorAll('style').forEach((node) => {
    let rules = null;
    try { rules = node.sheet && node.sheet.cssRules; } catch (_) { rules = null; }
    if (!rules) return;
    for (const rule of rules) {
      if (rule.type !== CSSRule.FONT_FACE_RULE) continue;
      const css = String(rule.cssText || '').trim();
      if (css) pending.push(css);
    }
  });
  let added = 0;
  for (const css of pending) {
    const key = css.replace(/\s+/g, ' ');
    if (registered.has(key)) continue;
    registered.add(key);
    globalFontStyle().appendChild(document.createTextNode(`${css}\n`));
    added += 1;
  }
  return added;
}
