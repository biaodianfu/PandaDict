import {
  ODE_LIVING_LOGO, ODE_LIVING_LOGO_US, ODE_LIVING_POWER_LOGO,
  ODE_LIVING_SPEAKER, ODE_LIVING_FREQUENCY, ODE_LIVING_ANCHOR_LOGO,
  ODE_LIVING_ANCHOR_FLAG, ODE_LIVING_NOTE_LOGO,
} from './ode-living-assets.js';

/**
 * ODE Living Online（新牛津在线英语词典）：恢复原 OELD_script.js 的本地展示交互。
 *
 * 1. `.moreInfo .button`（Example sentences / Synonyms）切换其后的 `.exg` / `.xrg`，
 *    并同步 button 与 .moreInfo 的 .active；原脚本也允许点击示例正文空白处收起。
 * 2. 原版脚本运行时才插入的内联 SVG（Oxford 标志、词频圆点、发音喇叭及
 *    note/anchor 图标）在静态净化后是空占位；用原词典脚本中的静态 SVG 恢复。
 * 3. 配图 `<img class="ode3img">`（原 base64 属性由渲染层提升为 src）的点击放大
 *    由通用 image-preview.js 处理。
 */
function appendSvg(target, markup) {
  if (!target || target.querySelector('svg')) return;
  target.insertAdjacentHTML('beforeend', markup);
}

export function setupOdeLiving(shadow) {
  const body = shadow.querySelector('.OELDBody');
  if (!body) return;

  body.querySelectorAll('.moreInfo .button').forEach((button) => {
    const moreInfo = button.closest('.moreInfo');
    const panel = moreInfo && moreInfo.nextElementSibling;
    if (!panel || !(panel.classList.contains('exg') || panel.classList.contains('xrg'))) return;
    const isOpen = () => button.classList.contains('active');
    const setOpen = (open) => {
      button.classList.toggle('active', open);
      moreInfo.classList.toggle('active', open);
      button.setAttribute('aria-expanded', String(open));
      panel.style.display = open ? 'block' : 'none';
    };
    setOpen(isOpen());
    button.setAttribute('role', 'button');
    const caption = button.querySelector('.buttoncaption.normal') || button;
    const label = caption.textContent.trim();
    button.setAttribute('aria-label', label ? `展开或收起 ${label}` : '展开或收起');
    if (!button.hasAttribute('tabindex')) button.setAttribute('tabindex', '0');
    button.addEventListener('click', (event) => {
      event.preventDefault();
      event.stopPropagation();
      setOpen(!isOpen());
    });
    button.addEventListener('keydown', (event) => {
      if (event.key !== 'Enter' && event.key !== ' ') return;
      event.preventDefault();
      event.stopPropagation();
      setOpen(!isOpen());
    });
    // 原脚本：点击示例区空白/列表收起；点击文字强调、链接不触发。
    panel.addEventListener('click', (event) => {
      if (event.target instanceof Element && event.target.closest('svg, em, a, strong')) return;
      event.preventDefault();
      event.stopPropagation();
      setOpen(!isOpen());
    });
  });

  // 以下内联 SVG 都是原词典自带 ODE Living Online.js 在运行时注入的图形，
  // 来源为该脚本里的 _logoHeader / _freq / _speaker 等常量。
  body.querySelectorAll('.entryLogo .container').forEach((container) => {
    const us = container.closest('.us');
    appendSvg(container, us ? ODE_LIVING_LOGO_US : ODE_LIVING_LOGO);
  });
  body.querySelectorAll('.grambhead .frequency').forEach((el) => {
    appendSvg(el, ODE_LIVING_FREQUENCY);
  });
  body.querySelectorAll('.pronLogo').forEach((el) => {
    appendSvg(el, ODE_LIVING_SPEAKER);
  });
  body.querySelectorAll('.otContainer').forEach((el) => {
    appendSvg(el, ODE_LIVING_POWER_LOGO);
  });
  body.querySelectorAll('.anchorLogo').forEach((el) => {
    appendSvg(el, ODE_LIVING_ANCHOR_LOGO);
  });
  body.querySelectorAll('.anchorFlag').forEach((el) => {
    appendSvg(el, ODE_LIVING_ANCHOR_FLAG);
  });
  body.querySelectorAll('.noteLogo').forEach((el) => {
    appendSvg(el, ODE_LIVING_NOTE_LOGO);
  });
}
