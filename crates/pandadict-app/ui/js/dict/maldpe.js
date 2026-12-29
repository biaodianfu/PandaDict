import { oaldpePosLabel } from './oaldpe.js';

/**
 * MALDPE（韦氏高阶英汉双解词典 V2024.8.7）展示层补全。
 *
 * 原样式把 `.maldpe` 设为 display:none，由 maldpe.js 的 initialize() 显示；
 * 原脚本还会在根节点外生成 `.maldpe-nav`、默认选中 All、隐藏中文（原配置
 * showTranslation=0），点击当前导航项切换中文。这里只实现这些本地展示行为，
 * 不执行远程脚本、不访问 localStorage。
 */
export function maldpePosLabel(raw) {
  return oaldpePosLabel(raw);
}

export function setupMaldpe(shadow) {
  const root = shadow.querySelector('body-content.maldpe, .maldpe');
  if (!root) return;
  root.style.setProperty('display', 'block', 'important');
  const parent = root.parentNode;
  if (!parent) return;

  parent.querySelectorAll(':scope > .maldpe-nav').forEach((n) => n.remove());
  let entries = Array.from(root.querySelectorAll('.entry'));
  if (!entries.length) return;

  const doc = root.ownerDocument;
  const make = (tag, className, text) => {
    const el = doc.createElement(tag);
    if (className) el.className = className;
    if (text !== undefined) el.textContent = text;
    return el;
  };
  const nav = make('div', 'maldpe-nav');
  for (const entry of entries) {
    const pos = entry.querySelector('.hw_d .fl, .hw_m .fl');
    const span = make('span', '', maldpePosLabel(pos ? pos.textContent : ''));
    span.style.padding = '.2rem 1.2rem';
    nav.appendChild(span);
  }
  const all = make('span', 'active', 'All');
  all.style.padding = '.2rem 1.2rem';
  nav.appendChild(all);

  const showEntry = (index) => {
    entries.forEach((entry, i) => {
      const visible = index < 0 || i === index;
      entry.style.display = visible ? 'block' : 'none';
      const head = entry.querySelector(':scope > .hw_d');
      if (head) {
        head.style.borderTopLeftRadius = visible && index >= 0 ? '10px' : '';
        head.style.borderTopRightRadius = visible && index >= 0 ? '10px' : '';
      }
    });
  };
  showEntry(-1); // 原配置 selectNavbarAll = true
  parent.insertBefore(nav, root);

  // showTraditional=false：只保留简体；showTranslation=0：默认隐藏中文。
  root.querySelectorAll('.mw_zh.traditional').forEach((el) => el.remove());
  let translationVisible = false;
  const zh = () => root.querySelectorAll('.mw_zh');
  const setAllTranslation = (show) => {
    translationVisible = show;
    zh().forEach((el) => { el.style.display = show ? '' : 'none'; });
  };
  setAllTranslation(false);

  nav.addEventListener('click', (event) => {
    const span = event.target instanceof Element ? event.target.closest('span') : null;
    if (!span || span.parentElement !== nav) return;
    if (span.classList.contains('active')) {
      setAllTranslation(!translationVisible);
      return;
    }
    nav.querySelectorAll('span').forEach((s) => s.classList.remove('active'));
    span.classList.add('active');
    showEntry(span.textContent === 'All' ? -1 : Array.from(nav.children).indexOf(span));
  });

  // 原配置 touchToTranslate=true：例句区域点击可单独显示/隐藏该条例句译文。
  root.querySelectorAll('.entry_v2 ul.vis > li.vi').forEach((item) => {
    item.addEventListener('click', (event) => {
      if (event.target instanceof Element && event.target.closest('a')) return;
      item.querySelectorAll('.mw_zh').forEach((el) => {
        el.style.display = el.style.display === 'none' ? '' : 'none';
      });
    });
  });

  // 原配置 phrasesAddUnderline=true。
  root.querySelectorAll('h2.dre').forEach((el) => el.classList.add('underline'));
  // 原 initialize() 去掉义项编号的首尾空白。
  root.querySelectorAll('.entry_v2 .sblocks > .sblock > .sblock_c > .sn_block_num')
    .forEach((el) => { el.textContent = (el.textContent || '').trim(); });
}
