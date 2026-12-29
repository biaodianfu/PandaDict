import { invoke } from './api.js';
import { $, escapeHtml, sleep, SCAN_TIMEOUT_MS } from './utils.js';
import { badgeLabel, isSafeIconDataUrl } from './settings-helpers.js';

// ────────────────────────────────────────────────────────────
// 设置页：目录管理 + 词典开关 + 拖拽排序
// ────────────────────────────────────────────────────────────

const dictListEl = $('dict-list');
const rootListEl = $('root-list');
let currentDicts = [];

// 目录行内图标
const FOLDER_SVG =
  '<svg class="root-folder" viewBox="0 0 24 24" width="20" height="20" fill="#2C9A6F">' +
  '<path d="M10 4H4a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-8l-2-2z"/></svg>';
const TRASH_SVG =
  '<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">' +
  '<path d="M3 6h18"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/>' +
  '<path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/>' +
  '<line x1="10" y1="11" x2="10" y2="17"/><line x1="14" y1="11" x2="14" y2="17"/></svg>';

// 无图标时的默认词典图标（绿色书本）
const DEFAULT_ICON =
  'data:image/svg+xml;charset=utf-8,' +
  encodeURIComponent(
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="18" height="18">' +
    '<rect x="4" y="3" width="16" height="18" rx="2" fill="#4FD1B5"/>' +
    '<path d="M8 8h8M8 12h8M8 16h5" stroke="#fff" stroke-width="1.6" stroke-linecap="round"/></svg>'
  );

function showSettingsMessage(message, isError = false) {
  const el = $('settings-status');
  if (!el) return;
  el.textContent = message || '';
  el.classList.toggle('error', !!isError);
}

// —— 目录列表 ——
async function refreshRoots() {
  if (!rootListEl) return;
  try {
    const roots = await invoke('list_roots');
    rootListEl.innerHTML = roots.length
      ? roots.map((r) =>
          `<div class="root-item">
             ${FOLDER_SVG}
             <span class="root-path" title="${escapeHtml(r)}">${escapeHtml(r)}</span>
             <button class="btn-icon remove-root" data-path="${escapeHtml(r)}" title="删除该目录">${TRASH_SVG}</button>
           </div>`).join('')
      : `<div class="muted root-empty">尚未添加词典目录</div>`;
    rootListEl.querySelectorAll('.remove-root').forEach((btn) => {
      btn.addEventListener('click', async () => {
        const path = btn.getAttribute('data-path');
        try {
          await invoke('remove_root', { root: path });
          await refreshRoots();
          refreshCurrentRoot();
          startScan(); // 目录已变更，后台重扫（不 await）
        } catch (e) {
          console.error('remove_root 失败:', e);
          showSettingsMessage(`移除目录失败：${String(e)}`, true);
        }
      });
    });
    refreshCurrentRoot();
  } catch (e) {
    console.error('list_roots 失败:', e);
    showSettingsMessage(`读取目录失败：${String(e)}`, true);
  }
}

async function refreshCurrentRoot() {
  try {
    const root = await invoke('get_dict_root');
    if (root) $('current-root').textContent = root;
  } catch (_) {}
}

// —— 扫描统一入口 ——
// 词典目录动辄 50+ 部 .mdx，首次扫描要为每部建索引，实测耗时可达数分钟。
// 原实现轮询上限 `200×300ms = 60s`，超时后**仍然去读 list_dicts** —— 那读到的是
// 尚未被后台线程覆盖的**旧 Registry**，表现为「改了扫描目录，列表却还是上一次的」，
// 而且之后不会再刷新（必须重启或再点一次扫描）。
// 现在：① 上限提到 30 分钟（首次扫描 15 部词典要建索引，实测可达十分钟量级）；
// ② 按钮禁用并实时显示已用秒数；
// ③ 若已有扫描在跑（如启动时的后台扫描）就等它完成，不重复触发、不报假失败。
let scanningNow = false;
let pendingScan = false;

export async function startScan(opts) {
  const quiet = !!(opts && opts.quiet);
  if (scanningNow) {
    // 扫描期间又修改了目录/偏好：等当前扫描结束后再跑一轮，避免请求被吞掉。
    pendingScan = true;
    return;
  }
  scanningNow = true;
  const btn = $('rescan-btn');
  const label = btn ? btn.textContent : '开始扫描';
  if (btn) { btn.disabled = true; showSettingsMessage('正在扫描词典…'); }
  try {
    const already = await invoke('is_scanning');
    if (!already) await invoke('rescan_dicts');
    const t0 = Date.now();
    let done = false;
    while (Date.now() - t0 < SCAN_TIMEOUT_MS) {
      const scanning = await invoke('is_scanning');
      if (!scanning) { done = true; break; }
      const sec = Math.round((Date.now() - t0) / 1000);
      if (btn) btn.textContent = `扫描中…${sec}s`;
      if (!quiet) {
        dictListEl.innerHTML =
          `<div class="empty-state"><div class="empty-desc">` +
          `扫描中…已用 ${sec}s（词典较多时首次建索引需几分钟）</div></div>`;
      }
      await sleep(500);
    }
    if (!done) console.warn('[scan] 等待扫描超时（30 分钟），列表可能不是最新');
    const dicts = await invoke('list_dicts');
    renderDictList(dicts);
    await refreshRoots();
    showSettingsMessage(done ? '' : '扫描超时，当前显示的列表可能不是最新结果', !done);
  } catch (e) {
    if (!quiet) {
      dictListEl.innerHTML =
        `<div class="empty-state"><div class="empty-desc">扫描失败：${escapeHtml(String(e))}</div></div>`;
    }
    showSettingsMessage(`扫描失败：${String(e)}`, true);
  } finally {
    scanningNow = false;
    if (btn) { btn.disabled = false; btn.textContent = label; }
    if (pendingScan) {
      pendingScan = false;
      // 新目录/偏好已在后端落盘；用下一轮扫描把它们应用到 registry。
      queueMicrotask(() => startScan());
    }
  }
}

// —— 添加目录：选目录 → 加入 roots → 自动重扫 ——
// （改了目录就该立刻看到新结果；扫描在后台线程，不阻塞 UI）
async function addRoot() {
  let dir = null;
  try {
    dir = await invoke('plugin:dialog|open', {
      options: { directory: true, multiple: false, title: '选择词典目录' },
    });
  } catch (e) {
    console.error('选择目录失败:', e);
    showSettingsMessage(`选择目录失败：${String(e)}`, true);
    return;
  }
  if (!dir || typeof dir !== 'string' || !dir.trim()) return;
  try {
    await invoke('add_root', { root: dir.trim() });
    await refreshRoots();
    startScan(); // 后台重扫，不 await
  } catch (e) {
    dictListEl.innerHTML =
      `<div class="empty-state"><div class="empty-desc">添加失败：${escapeHtml(String(e))}</div></div>`;
    showSettingsMessage(`添加目录失败：${String(e)}`, true);
  }
}

/** 绑定设置页控件（目录添加、手动扫描）。词典列表由 refreshDictList 按需刷新。 */
export function initSettings() {
  $('add-root-btn').addEventListener('click', addRoot);
  $('rescan-btn').addEventListener('click', () => startScan());
}

// —— 渲染词典列表（含开关 + 拖拽手柄）——
function renderDictList(dicts) {
  currentDicts = dicts;
  if (!dicts.length) {
    dictListEl.innerHTML =
      `<div class="empty-state"><div class="empty-desc">未找到 .mdx 词典（请添加词典目录后点「开始扫描」）</div></div>`;
    return;
  }
  dictListEl.innerHTML = dicts
    .map((d) => {
      const badge = d.status;
      const canToggle = d.status === 'ready';
      const checked = canToggle && d.enabled ? 'checked' : '';
      const disabled = canToggle ? '' : 'disabled';
      const iconSrc = isSafeIconDataUrl(d.icon) ? d.icon : DEFAULT_ICON;
      return `<div class="dict-item" data-path="${escapeHtml(d.path)}">
        <button type="button" class="drag-handle" aria-label="调整 ${escapeHtml(d.name)} 的顺序"
          title="拖动或按上下方向键调整查询顺序">⠿</button>
        <img class="dict-icon" src="${iconSrc}" alt="" />
        <div class="dict-info">
          <div class="dict-name">${escapeHtml(d.name)}</div>
          <div class="dict-detail">${escapeHtml(d.detail)}</div>
        </div>
        <label class="switch" title="${canToggle ? '是否参与查询' : '该词典不可用'}">
          <input type="checkbox" data-path="${escapeHtml(d.path)}"
            aria-label="启用 ${escapeHtml(d.name)}" ${checked} ${disabled} />
          <span class="slider"></span>
        </label>
        <span class="badge ${escapeHtml(badge)}">${escapeHtml(badgeLabel(badge))}</span>
      </div>`;
    })
    .join('');

  // 开关：启用/禁用某部词典
  dictListEl.querySelectorAll('.dict-item input[type=checkbox]').forEach((cb) => {
    cb.addEventListener('change', async () => {
      const path = cb.getAttribute('data-path');
      const enabled = cb.checked;
      try {
        const dicts = await invoke('set_dict_enabled', { path, enabled });
        renderDictList(dicts);
      } catch (e) {
        console.error('set_dict_enabled 失败:', e);
        cb.checked = !enabled;  // 回滚
        showSettingsMessage(`更新启用状态失败：${String(e)}`, true);
      }
    });
  });

  attachDragOrder();
}

// —— 拖拽排序（鼠标事件，WebView2 可靠；同时支持键盘方向键）——
let draggingItem = null;
function attachDragOrder() {
  const items = Array.from(dictListEl.querySelectorAll('.dict-item'));
  items.forEach((item) => {
    const handle = item.querySelector('.drag-handle');
    if (!handle) return;
    handle.addEventListener('mousedown', (e) => {
      e.preventDefault();
      startDrag(item);
    });
    handle.addEventListener('keydown', (e) => {
      if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return;
      e.preventDefault();
      const sibling = e.key === 'ArrowUp' ? item.previousElementSibling : item.nextElementSibling;
      if (!sibling) return;
      if (e.key === 'ArrowUp') dictListEl.insertBefore(item, sibling);
      else dictListEl.insertBefore(sibling, item);
      commitDictOrder().then(() => handle.focus());
    });
  });
}

async function commitDictOrder() {
  const order = Array.from(dictListEl.querySelectorAll('.dict-item'))
    .map((el) => el.getAttribute('data-path'));
  try {
    const dicts = await invoke('reorder_dicts', { order });
    renderDictList(dicts);
    showSettingsMessage('词典顺序已更新');
  } catch (e) {
    console.error('reorder_dicts 失败:', e);
    showSettingsMessage(`保存排序失败：${String(e)}`, true);
    await refreshDictList();
  }
}

function startDrag(item) {
  if (draggingItem) return;
  draggingItem = item;
  item.classList.add('dragging');

  const onMove = (e) => {
    e.preventDefault();
    const y = e.clientY;
    const siblings = Array.from(dictListEl.querySelectorAll('.dict-item'))
      .filter((el) => el !== draggingItem);
    let next = null;
    for (const sib of siblings) {
      const r = sib.getBoundingClientRect();
      if (y < r.top + r.height / 2) { next = sib; break; }
    }
    if (next) {
      dictListEl.insertBefore(draggingItem, next);
    } else if (draggingItem.nextElementSibling) {
      dictListEl.appendChild(draggingItem);
    }
  };

  const onUp = async () => {
    document.removeEventListener('mousemove', onMove);
    document.removeEventListener('mouseup', onUp);
    const was = draggingItem;
    draggingItem = null;
    if (!was) return;
    was.classList.remove('dragging');
    await commitDictOrder();
  };

  document.addEventListener('mousemove', onMove);
  document.addEventListener('mouseup', onUp);
}

export async function refreshDictList() {
  try {
    if (scanningNow) return;
    if (await invoke('is_scanning')) {
      await startScan();
      return;
    }
    const dicts = await invoke('list_dicts');
    renderDictList(dicts);
  } catch (e) {
    console.error('list_dicts 失败:', e);
    showSettingsMessage(`读取词典列表失败：${String(e)}`, true);
  }
}
