/**
 * 豆腐块兜底。
 *
 * 词典 HTML 里总有些字符在当前字体链下没有字形：
 *  - **PUA 私用区图标**（U+E000–F8FF）最典型——它们只能靠词典自带的图标字体
 *    （icomoon / coresym / oalecd9…）渲染，一旦该字体没加载成功（相对路径在内联
 *    `<style>` 后失效、mdd 里没有该资源、字体损坏…）就整片变成 □；
 *  - 少数罕见符号/扩展区汉字系统字体也覆盖不到。
 *
 * 与其让用户看一屏方框，不如**实测后隐藏**：渲染完成后用 canvas 逐字符比对
 * 「缺字形参照」（U+FFFF / U+10FFFD）的像素签名，命中的字符包进
 * `<span hidden>`（伪元素则注入规则清空 content）。
 *
 * 两个前提（都已实测）：
 *  1. canvas 必须挂在 shadow 内，才能用上 shadow 里声明的 @font-face；
 *  2. 字体是惰性加载的，所以要等元素真正渲染一拍之后再测。
 */
export function hideTofuGlyphs(shadow) {
  if (!shadow || shadow.querySelector('.pd-tofu-probe')) return;
  const cv = document.createElement('canvas');
  cv.className = 'pd-tofu-probe';
  // 画布要留足余量：32px 字号配 48px 画布会把字形裁掉一截，
  // 裁剩下的「图标」与「方框」像素签名可能撞车 → 误杀正常图标（实测踩过）。
  cv.width = 96; cv.height = 96;
  cv.style.display = 'none';
  shadow.appendChild(cv);
  const ctx = cv.getContext('2d', { willReadFrequently: true });
  if (!ctx) { cv.remove(); return; }
  const sig = (ch, font) => {
    ctx.clearRect(0, 0, 96, 96);
    ctx.font = `28px ${font}`;
    ctx.textBaseline = 'middle';
    ctx.fillStyle = '#000';
    ctx.fillText(ch, 16, 48);
    const d = ctx.getImageData(0, 0, 96, 96).data;
    let nz = 0, h = 0;
    for (let p = 0; p < d.length; p += 4) if (d[p + 3]) { nz++; h = (h * 31 + d[p + 3] + d[p]) | 0; }
    // 用「像素数 + 像素哈希 + 字宽」三元组比对：单比前两项容易撞车。
    return { nz, h, w: Math.round(ctx.measureText(ch).width * 10) };
  };
  const REF = ['\uFFFF', '\u{10FFFD}'];
  // shadow 内声明过的 @font-face 字体族一律**信任**：canvas 未必能用到 shadow 里
  // 声明的字体（实测柯林斯 icomoon 就测成了 tofu，而元素渲染是好的），
  // 盲目隐藏会把正常图标整片删掉——宁可放过，不可错杀。
  const declared = new Set();
  shadow.querySelectorAll('style').forEach((st) => {
    let rules = null;
    try { rules = st.sheet && st.sheet.cssRules; } catch (_) { rules = null; }
    if (!rules) return;
    for (const r of rules) {
      if (r.type === CSSRule.FONT_FACE_RULE) {
        declared.add(String(r.style.getPropertyValue('font-family') || '')
          .replace(/['\"]/g, '').trim().toLowerCase());
      }
    }
  });
  const usesDeclared = (font) => String(font).split(',').some(
    (f) => declared.has(f.replace(/['\"]/g, '').trim().toLowerCase())
  );
  const cache = new Map();
  /** 该字符在 font 下是否缺字形（blank=无字形，tofu=方框）。 */
  const missing = (ch, font) => {
    if (usesDeclared(font)) return false;
    const key = ch + '@' + font;
    if (cache.has(key)) return cache.get(key);
    const s = sig(ch, font);
    let r = false;
    if (s.nz === 0) {
      r = !/^[\s\u00A0\u200B-\u200F\uFEFF]$/.test(ch); // 空白字符本就无字形
    } else {
      r = REF.some((ref) => {
        const t = sig(ref, font);
        return t.nz > 0 && t.nz === s.nz && t.h === s.h && t.w === s.w;
      });
    }
    cache.set(key, r);
    return r;
  };

  // ① 文本节点里的缺字形字符 → 包进 <span hidden>
  const walker = document.createTreeWalker(shadow, NodeFilter.SHOW_TEXT, {
    acceptNode: (n) => (n.parentElement && n.nodeValue && /[^\x00-\x7F]/.test(n.nodeValue)
      ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT),
  });
  const targets = [];
  while (walker.nextNode() && targets.length < 4000) targets.push(walker.currentNode);
  for (const node of targets) {
    const font = getComputedStyle(node.parentElement).fontFamily || 'sans-serif';
    const text = node.nodeValue;
    if (!text) continue;
    let hit = null;
    for (const ch of text) {
      if (ch.codePointAt(0) > 0x7F && missing(ch, font)) { hit = true; break; }
    }
    if (!hit) continue;
    const frag = document.createDocumentFragment();
    let buf = '';
    const flush = () => {
      if (buf) { frag.appendChild(document.createTextNode(buf)); buf = ''; }
    };
    for (const ch of text) {
      if (ch.codePointAt(0) > 0x7F && missing(ch, font)) {
        flush();
        const sp = document.createElement('span');
        sp.setAttribute('hidden', '');
        sp.textContent = ch;
        frag.appendChild(sp);
      } else {
        buf += ch;
      }
    }
    flush();
    if (node.parentNode) node.parentNode.replaceChild(frag, node);
  }

  // ② 伪元素 content 里的缺字形字符（图标主力来源）→ 清空 content
  const pseudoHits = [];
  shadow.querySelectorAll('*').forEach((el, idx) => {
    ['::before', '::after'].forEach((pe) => {
      const cs = getComputedStyle(el, pe);
      const c = cs.content;
      if (!c || c === 'none' || c === 'normal') return;
      const m = c.match(/^"(.*)"$/s);
      if (!m) return;
      let body = m[1].replace(/\\([0-9a-fA-F]{1,6})\s?/g,
        (_, hex) => String.fromCodePoint(parseInt(hex, 16)));
      if (!/[^\x00-\x7F]/.test(body)) return;
      for (const ch of body) {
        if (ch.codePointAt(0) > 0x7F && missing(ch, cs.fontFamily || 'sans-serif')) {
          const cls = 'pd-tofu-' + pe.slice(2);
          el.classList.add(cls);
          pseudoHits.push(cls);
          break;
        }
      }
    });
  });
  if (pseudoHits.length) {
    const st = document.createElement('style');
    st.textContent = '.pd-tofu-before::before{content:""!important}'
      + '.pd-tofu-after::after{content:""!important}';
    shadow.appendChild(st);
  }
  cv.remove();
}
