/* ============================================================
 * 熊猫词典 PandaDict - 前端入口（原生 ES Module，无打包器）
 *
 * 业务逻辑按职责拆分在 js/ 下：
 *   js/api.js              Tauri internals 校验 + invoke 封装
 *   js/utils.js            escapeHtml / findAnchor / safeDecode / sleep 等
 *   js/search.js           查询、联想、并发序号、waitForReady
 *   js/window.js           最小化 / 最大化 / 还原 / 关闭、标题栏双击
 *   js/settings.js         目录管理、扫描轮询、词典开关、拖拽 + 键盘排序
 *   js/settings-helpers.js badgeLabel / isSafeIconDataUrl 等纯函数
 *   js/dict/speech.js      speakText（语音合成）
 *   js/dict/trend.js       renderTrendChart
 *   js/dict/coca.js        renderCoca
 *   js/dict/oald.js        setupOald
 *   js/dict/tofu.js        hideTofuGlyphs
 *   js/dict/vocab.js       createVocabRuntime / setupVocab / 白名单解析
 *   js/dict/interactions.js playSound / attachDictInteractions
 *
 * 依赖方向：dict/* → utils/api；interactions → dict/*；search → interactions；
 * main → 所有初始化入口。模块之间没有循环依赖。
 *
 * 本入口只负责：导航切换、初始化各模块、debug 自动演示入口。
 * ============================================================ */

import { invoke } from './js/api.js';
import { $ } from './js/utils.js';
import { initSearch, runDemoSearch, waitForReady } from './js/search.js';
import { initWindowControls } from './js/window.js';
import { initSettings, refreshDictList } from './js/settings.js';

let currentPage = 'search';

// ────────────────────────────────────────────────────────────
// 导航切换
// ────────────────────────────────────────────────────────────

function initNavigation() {
  document.querySelectorAll('.nav-btn').forEach((btn) => {
    btn.addEventListener('click', () => {
      const page = btn.getAttribute('data-page');
      if (page === currentPage) return;
      currentPage = page;
      document.querySelectorAll('.nav-btn').forEach((b) => {
        b.classList.remove('active');
        b.removeAttribute('aria-current');
      });
      btn.classList.add('active');
      btn.setAttribute('aria-current', 'page');
      document.querySelectorAll('.page').forEach((p) => {
        p.classList.toggle('active', p.getAttribute('data-page') === page);
      });
      if (page === 'settings') void refreshDictList();
    });
  });
}

// ────────────────────────────────────────────────────────────
// 启动：当前词典根目录 + debug 自动演示入口
// ────────────────────────────────────────────────────────────

async function initApp() {
  try {
    const root = await invoke('get_dict_root');
    $('current-root').textContent = root || '(未知)';
  } catch (e) {
    $('current-root').textContent = '(未知)';
  }
  try {
    // 自启动入口仅用于自动化烟测：`PANDA_DEMO_QUERY=hello` 或 `settings`。
    const demo = ((await invoke('get_demo_query')) || '').trim();
    if (demo === 'settings') {
      console.info('[demo] 等待扫描完成后跳转设置页...');
      await waitForReady();
      document.querySelectorAll('.nav-btn').forEach((b) => {
        if (b.getAttribute('data-page') === 'settings') b.click();
      });
    } else if (demo) {
      await runDemoSearch(demo);
    }
  } catch (e) {
    console.warn('[demo] 自启动流程失败:', e);
  }
}

initNavigation();
initWindowControls();
initSearch();
initSettings();
void initApp();
