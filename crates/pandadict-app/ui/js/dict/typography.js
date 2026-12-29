/**
 * 词典字体优先级整理。
 *
 * 原则：词典 CSS 明确声明的字体（Optima / Georgia / Times / Lora / 自带
 * @font-face 等）优先；完全没有指定字体的元素才继承应用默认字体。
 *
 * Shadow DOM 中没有真正的 html/body 元素，所以词典写在 `html` / `body` 上的
 * 根字体栈原本不会命中。这里读取它们并设置到 host 上；元素级字体规则继续由
 * 词典自己的 CSS 决定，本模块不再写任何统一字体覆盖。
 *
 * 同时按浏览器实际计算出的 font-family 标记 PUA 图标字体元素，供其他兜底
 * 逻辑识别，避免误处理 coresym / icomoon / oalecd9 等图标。
 */

const ICON_FONT_RE = /^(?:coresym|oalecd\d*|oaldpe\d*|icomoon|lm5pp_icomoon|ico-c|fontawesome|privatea|oup-icons|glyphicons?|fontello|entypo|iconfont|webdings?|wingdings?|marlett|symbola?)$/i;
const SKIP_TAGS = new Set([
  'STYLE', 'LINK', 'SCRIPT', 'META', 'TEMPLATE', 'BR', 'HR', 'IMG',
  'SOURCE', 'TRACK', 'AUDIO', 'VIDEO', 'WBR', 'COL', 'AREA', 'BASE',
  'EMBED', 'INPUT', 'PARAM',
]);

export function primaryFontFamily(fontFamily) {
  return String(fontFamily || '').split(',')[0].trim()
    .replace(/^['"]|['"]$/g, '').toLowerCase();
}

export function isIconFontFamily(fontFamily) {
  return ICON_FONT_RE.test(primaryFontFamily(fontFamily));
}

/**
 * 从净化后词典 CSSOM 读取根字体栈。`body` 直接声明的字体优先于从 `html`
 * 继承的字体；各自遵循 `!important` 与后声明覆盖先声明的级联顺序。
 * 返回空字符串表示词典没有指定根字体，应继续使用应用默认。
 */
export function dictionaryRootFontFamily(shadow) {
  if (!shadow || typeof shadow.querySelectorAll !== 'function') return '';
  let htmlFont = '';
  let htmlImportant = false;
  let bodyFont = '';
  let bodyImportant = false;
  const visit = (rules) => {
    if (!rules) return;
    for (const rule of rules) {
      // CSSRule.STYLE_RULE = 1；兼容 @media / @supports / @layer 的嵌套规则。
      if (rule && rule.type === 1 && rule.style && rule.selectorText) {
        const family = String(rule.style.getPropertyValue('font-family') || '').trim();
        if (!family) continue;
        const important = typeof rule.style.getPropertyPriority === 'function'
          && rule.style.getPropertyPriority('font-family') === 'important';
        const selectors = String(rule.selectorText).split(',').map((s) => s.trim().toLowerCase());
        if (selectors.includes('body') && (important || !bodyImportant)) {
          bodyFont = family;
          bodyImportant = important;
        }
        if (selectors.includes('html') && (important || !htmlImportant)) {
          htmlFont = family;
          htmlImportant = important;
        }
      }
      if (rule && rule.cssRules) visit(rule.cssRules);
    }
  };
  for (const style of shadow.querySelectorAll('style')) {
    let rules = null;
    try { rules = style.sheet && style.sheet.cssRules; } catch (_) { rules = null; }
    visit(rules);
  }
  return bodyFont || htmlFont;
}

/** 返回被保护为图标字体的元素数量。 */
export function normalizeDictionaryTypography(shadow) {
  if (!shadow || !shadow.host) return 0;
  let marked = 0;
  for (const el of shadow.querySelectorAll('*')) {
    const tag = el.tagName;
    if (SKIP_TAGS.has(tag)) continue;
    // <i> 在这些词典中几乎都是音量/折叠图标；<symbol>/<arrow> 是 OALD 专用图标标签。
    let keepIconFont = tag === 'I' || tag === 'SYMBOL' || tag === 'ARROW';
    if (!keepIconFont) {
      let family = '';
      try { family = getComputedStyle(el).fontFamily; } catch (_) { family = ''; }
      keepIconFont = isIconFontFamily(family);
    }
    if (keepIconFont && !el.classList.contains('pd-icon-font')) {
      el.classList.add('pd-icon-font');
      marked += 1;
    }
  }
  // 清理旧版统一字体覆盖留下的历史类名（重复挂接时也保持幂等）。
  if (shadow.host.classList) {
    if (typeof shadow.host.classList.remove === 'function') {
      shadow.host.classList.remove('pd-modern-type', 'pd-native-typography');
    }
  }
  // 词典自带的 html/body 字体栈优先；没有声明则保持 :host 的应用默认字体。
  const rootFont = dictionaryRootFontFamily(shadow);
  if (shadow.host.style) {
    if (rootFont) shadow.host.style.setProperty('font-family', rootFont);
    else shadow.host.style.removeProperty('font-family');
  }
  return marked;
}
