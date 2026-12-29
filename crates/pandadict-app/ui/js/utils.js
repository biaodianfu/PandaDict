/* ============================================================
 * 熊猫词典 PandaDict - 通用 DOM / 纯工具
 *
 * 顶层不访问 DOM，可被 Node 直接导入测试。
 * ============================================================ */

/** 按 id 取元素。 */
export function $(id) { return document.getElementById(id); }

export function escapeHtml(s) {
  return String(s)
    .replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;').replace(/'/g, '&#39;');
}

/** 不拼接 selector，按 DOM 属性值精确查找，词典里的任意 id/name 都不会破坏选择器。 */
export function findAnchor(root, id) {
  if (!id) return null;
  for (const el of root.querySelectorAll('[id], [name]')) {
    if (el.id === id || el.getAttribute('name') === id) return el;
  }
  return null;
}

export function safeDecode(s) {
  try { return decodeURIComponent(s); } catch (_) { return s; }
}

/**
 * 拆分 `entry://` 后的目标：`词`、`词#锚点`、`#锚点`。
 * 必须在解码前按原始 `#` 拆分，这样原文 `%23` 仍可表示词条键里的字面 `#`。
 */
export function splitEntryTarget(rawTarget) {
  const value = String(rawTarget ?? '');
  const hash = value.indexOf('#');
  const wordPart = hash === -1 ? value : value.slice(0, hash);
  const anchorPart = hash === -1 ? '' : value.slice(hash + 1);
  return {
    word: safeDecode(wordPart).trim(),
    anchor: safeDecode(anchorPart),
    hasAnchor: hash !== -1,
  };
}

/**
 * 词典内部链接目标的格式级回退候选。
 *
 * 韦氏高阶的 `entry://Hilton Head Island?g` 中 `?g` 是词条类型标记，不是词头；
 * 仅在该词不存在时回退到去掉标记的写法，避免误伤本身以 `?` 结尾的词条。
 */
export function entryLinkFallbackWords(word) {
  const value = String(word || '').trim();
  const out = [];
  if (value.endsWith('?g')) {
    const base = value.slice(0, -2).trim();
    if (base && base !== value) out.push(base);
  }
  return out;
}

export function sleep(ms) { return new Promise((r) => setTimeout(r, ms)); }

/**
 * 扫描/查询等待上限。首次为 50+ 部词典建索引可能需要十分钟量级，
 * 原 60 秒上限会让列表停留在旧 Registry，因此统一放宽到 30 分钟。
 */
export const SCAN_TIMEOUT_MS = 30 * 60 * 1000;
