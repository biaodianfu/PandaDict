/* ============================================================
 * 熊猫词典 PandaDict - 查询、联想、就绪等待
 * ============================================================ */

import { invoke } from './api.js';
import { $, escapeHtml, sleep, findAnchor, entryLinkFallbackWords, SCAN_TIMEOUT_MS } from './utils.js';
import { attachDictInteractions } from './dict/interactions.js';
import { hoistShadowFontFaces } from './fontface.js';
import { groupLookupHitsByDictionary } from './hits.js';

const searchInput = $('search-input');
const suggestionsEl = $('suggestions');
const resultsEl = $('results');

let querySeq = 0;  // 防止旧的查询结果覆盖新的
let suggestTimer = null;
let suggestSeq = 0;
let lastRenderedWord = '';

/** 绑定搜索框输入联想、回车/按钮查询。 */
export function initSearch() {
  searchInput.addEventListener('input', () => {
    const value = searchInput.value.trim();
    if (suggestTimer) clearTimeout(suggestTimer);
    const seq = ++suggestSeq;
    if (!value) {
      suggestionsEl.innerHTML = '';
      suggestionsEl.setAttribute('aria-expanded', 'false');
      return;
    }
    // 后端负责跨词典共识排序；前端只做防抖、在输入变化时丢弃旧结果并展示。
    suggestTimer = setTimeout(async () => {
      try {
        const list = await invoke('suggest', { prefix: value, limit: 8 });
        if (seq !== suggestSeq || searchInput.value.trim() !== value) return;
        suggestionsEl.innerHTML = list
          .map((w) => `<button type="button" class="suggestion-chip" role="option" data-word="${escapeHtml(w)}">${escapeHtml(w)}</button>`)
          .join('');
        suggestionsEl.setAttribute('aria-expanded', list.length ? 'true' : 'false');
        suggestionsEl.querySelectorAll('.suggestion-chip').forEach((chip) => {
          chip.addEventListener('click', () => {
            suggestSeq += 1;
            searchInput.value = chip.getAttribute('data-word');
            suggestionsEl.innerHTML = '';
            suggestionsEl.setAttribute('aria-expanded', 'false');
            runSearch();
          });
        });
      } catch (e) {
        console.error('suggest 失败:', e);
      }
    }, 120);
  });

  searchInput.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      runSearch();
    }
  });

  $('search-btn').addEventListener('click', () => { void runSearch(); });
}

/** 搜索结果渲染后，优先在来源词典内定位锚点；找不到锚点时定位该词典的结果卡。 */
function navigateToRenderedTarget({ anchor, hasAnchor, dictIndex }) {
  const hosts = Array.from(resultsEl.querySelectorAll('.dict-scope'));
  if (!hosts.length) return false;
  const preferred = Number.isInteger(dictIndex)
    ? hosts.filter((host) => Number(host.getAttribute('data-dict-index')) === dictIndex)
    : [];
  const ordered = preferred.concat(hosts.filter((host) => !preferred.includes(host)));
  if (hasAnchor && anchor) {
    for (const host of ordered) {
      const shadow = host.shadowRoot;
      if (!shadow) continue;
      const target = findAnchor(shadow, anchor);
      if (target) {
        target.scrollIntoView({ behavior: 'smooth', block: 'start' });
        return true;
      }
    }
  }
  // 锚点在目标词条里不存在时，仍把来源词典的结果卡滚到可视区，
  // 不要停留在无关词典的顶部。
  if (preferred[0]) {
    preferred[0].scrollIntoView({ behavior: 'smooth', block: 'start' });
    return true;
  }
  return false;
}

/** 点击词典里的 entry:// 词条链接：写入搜索框并查询（由 interactions.js 回调）。 */
function searchEntry(target, navigation = {}) {
  const word = String(target || '').trim();
  if (!word) return;
  searchInput.value = word;
  const nav = {
    anchor: navigation.anchor || '',
    hasAnchor: !!navigation.hasAnchor,
    dictIndex: navigation.dictIndex,
  };
  // 同一词的结果已经在页面上时，直接定位锚点，避免重复查询和闪屏。
  if (word === lastRenderedWord && resultsEl.querySelector('.dict-scope')) {
    if (nav.hasAnchor) navigateToRenderedTarget(nav);
    return;
  }
  void runSearch({ ...nav, fromLink: true });
}

/**
 * 等待后台扫描完成、出现至少一部已启用的「就绪」词典。
 *
 * 启动时 `lib.rs` 先用空 Registry 占位，后台线程再扫描；若用户此刻就查询，
 * `lookup` 会得到空结果。这里在查询前轮询 `list_dicts` 与 `is_scanning`，
 * 最长等待 30 分钟；若已不在扫描且仍无可用词典则提前返回 false。
 */
export async function waitForReady() {
  const deadline = Date.now() + SCAN_TIMEOUT_MS;
  while (Date.now() < deadline) {
    try {
      const dicts = await invoke('list_dicts');
      if (dicts && dicts.some((d) => d.status === 'ready' && d.enabled !== false)) {
        return true;
      }
      const scanning = await invoke('is_scanning');
      if (!scanning) return false;
    } catch (_) {}
    await sleep(400);
  }
  return false;
}

export async function runSearch(navigation = {}) {
  const word = searchInput.value.trim();
  if (!word) return;
  let resolvedWord = word;
  const seq = ++querySeq;
  lastRenderedWord = '';
  // 先显示加载态；若扫描未完成则等待就绪，避免首次查询返回空
  resultsEl.innerHTML =
    `<div class="empty-state"><div class="empty-icon">⏳</div>` +
    `<div class="empty-desc">正在加载 "${escapeHtml(word)}" …</div></div>`;
  const ready = await waitForReady();
  if (seq !== querySeq) return;  // 被新的查询打断
  if (!ready) {
    resultsEl.innerHTML =
      `<div class="empty-state"><div class="empty-icon">🕰️</div>` +
      `<div class="empty-title">词典尚未就绪</div>` +
      `<div class="empty-desc">后台正在扫描词典，请稍候再试，或到「设置」检查词典目录</div></div>`;
    return;
  }
  try {
    let hits = await invoke('lookup', { word });
    if (seq !== querySeq) return;  // 被新的查询打断
    // 词典内部链接的格式级回退：只在原词/完整目标查无结果时尝试，不改变手动查词。
    if ((!hits || !hits.length) && navigation.fromLink) {
      for (const fallbackWord of entryLinkFallbackWords(word)) {
        const fallbackHits = await invoke('lookup', { word: fallbackWord });
        if (seq !== querySeq) return;
        if (fallbackHits && fallbackHits.length) {
          hits = fallbackHits;
          resolvedWord = fallbackWord;
          searchInput.value = fallbackWord;
          break;
        }
      }
    }
    if (!hits.length) {
      // 先查一次 list_dicts 拿真实数字
      let n = 0;
      try {
        const dicts = await invoke('list_dicts');
        n = dicts.filter(d => d.status === 'ready' && d.enabled !== false).length;
      } catch (_) {}
      if (seq !== querySeq) return;
      resultsEl.innerHTML =
        `<div class="empty-state"><div class="empty-icon">🔎</div>` +
        `<div class="empty-title">未找到 "${escapeHtml(word)}"</div>` +
        `<div class="empty-desc">${n} 部可查询词典中均无此词条</div></div>`;
      console.info(`[search] "${word}" → 0/${n} 部命中`);
      return;
    }
    const groups = groupLookupHitsByDictionary(hits);
    resultsEl.innerHTML = groups
      .map((group, i) =>
        `<div class="hit">
           <div class="hit-header">
             <span class="hit-dict">${i + 1}. ${escapeHtml(group.dict_name)}</span>
             <span class="hit-count">命中 ${group.hits.length} 条</span>
           </div>
           <div class="hit-body">${group.hits.map(({ flatIndex }) =>
             `<div class="dict-scope" data-idx="${flatIndex}" data-dict-index="${Number(group.dict_index)}"></div>`,
           ).join('')}</div>
         </div>`)
      .join('');
    // 词典 HTML 内链了词典目录下的 css，且 css 里含 body/main/img 等全局选择器，
    // 直接注入页面会污染整个应用布局。用 Shadow DOM 承载，把词典样式隔离起来。
    resultsEl.querySelectorAll('.dict-scope').forEach((host) => {
      const idx = Number(host.getAttribute('data-idx'));
      const dictIndex = Number(host.getAttribute('data-dict-index'));
      const shadow = host.attachShadow({ mode: 'open' });
      // 兜底：让 Shadow 内容继承应用的字号/行高/颜色/文本可选，避免词典缺样式时裸排
      const BASE =
        '<style>:host{display:block;font-size:14px;line-height:1.7;color:inherit;user-select:text;-webkit-user-select:text;}' +
        'a{color:var(--primary-hover);text-decoration:none;}' +
        'a:hover{text-decoration:underline;}' +
        'img{max-width:100%;height:auto;}</style>';
      shadow.innerHTML = BASE + (hits[idx] ? hits[idx].html : '');
      // Chromium/WebView2 中 Shadow Root 的 @font-face 不能稳定用于伪元素图标，
      // 先登记到文档级样式再挂接交互；字体仍只来自已净化的词典样式。
      hoistShadowFontFaces(shadow);
      attachDictInteractions(shadow, Number.isInteger(dictIndex) ? dictIndex : idx, {
        onEntrySearch: searchEntry,
      });
    });
    lastRenderedWord = resolvedWord;
    if (navigation.hasAnchor) navigateToRenderedTarget(navigation);
    console.info(`[search] "${word}" → ${groups.length} 部词典命中，共 ${hits.length} 条记录`);
  } catch (e) {
    if (seq !== querySeq) return;
    resultsEl.innerHTML =
      `<div class="empty-state"><div class="empty-icon">⚠️</div>` +
      `<div class="empty-title">查询出错</div>` +
      `<div class="empty-desc">${escapeHtml(String(e))}</div></div>`;
  }
}

/** debug 自启动演示：把演示词放进搜索框并查询（等就绪由 runSearch 负责）。 */
export async function runDemoSearch(demo) {
  console.info(`[demo] 等待扫描完成后查询 "${demo}"`);
  searchInput.value = demo;
  await runSearch();
}
