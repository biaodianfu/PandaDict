/* ============================================================
 * 熊猫词典 PandaDict - 无边框标题栏的窗口控制
 * ============================================================ */

import { invokeWindow } from './api.js';
import { $ } from './utils.js';

const winMaxBtn = $('win-max');

async function syncMaxButton() {
  try {
    const maximized = await invokeWindow('plugin:window|is_maximized');
    const label = maximized ? '还原' : '最大化';
    winMaxBtn.title = label;
    winMaxBtn.setAttribute('aria-label', label);
  } catch (_) {}
}

async function toggleMaximize() {
  try {
    const maximized = await invokeWindow('plugin:window|is_maximized');
    await invokeWindow(maximized ? 'plugin:window|unmaximize' : 'plugin:window|maximize');
    await syncMaxButton();
  } catch (_) {}
}

/** 绑定最小化/最大化/关闭按钮与标题栏双击；初始化时同步一次最大化状态。 */
export function initWindowControls() {
  $('win-min').addEventListener('click', () => invokeWindow('plugin:window|minimize'));
  $('win-close').addEventListener('click', () => invokeWindow('plugin:window|close'));
  winMaxBtn.addEventListener('click', toggleMaximize);
  document.querySelector('.titlebar').addEventListener('dblclick', async (ev) => {
    if (ev.target instanceof Element && ev.target.closest('.titlebar-right')) return;
    await toggleMaximize();
  });
  window.addEventListener('resize', () => { void syncMaxButton(); });
  void syncMaxButton();
}
