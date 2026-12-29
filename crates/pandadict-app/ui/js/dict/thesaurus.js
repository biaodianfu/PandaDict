/**
 * Thesaurus.com：恢复被安全策略剔除的原 thes.js 中的标签页初始化。
 *
 * 原包使用 ZozoTabs 给 `.tabbed-nav` 动态补 class、把内容包装为
 * `.z-container > .z-content > .z-content-inner`，再绑定点击。这里用原生
 * DOM 复刻默认配置（flat-alizarin / horizontal / 多行标签）的静态结构和切换，
 * 不执行 jQuery 插件，不加载任何远程资源，也不写入 innerHTML 拼接内容。
 */

const TABBED_CLASSES = [
  'hover', 'clean', 'small', 'flat-alizarin', 'flat', 'z-icons-light',
  'z-shadows', 'z-bordered', 'z-spaced', 'z-multiline', 'z-tabs', 'horizontal',
  'top', 'top-left',
];

export function setupThesaurus(shadow) {
  const nav = shadow.querySelector('.thes > #tabbed-nav.tabbed-nav');
  if (!nav || nav.dataset.pdThesaurusReady === '1') return false;
  const list = Array.from(nav.children).find((el) => el.tagName === 'UL');
  const holder = Array.from(nav.children).find((el) => el.tagName === 'DIV');
  if (!list || !holder) return false;
  const tabs = Array.from(list.children).filter((el) => el.tagName === 'LI');
  const panels = Array.from(holder.children).filter((el) => el.tagName === 'DIV');
  if (!tabs.length || !panels.length) return false;

  nav.classList.add(...TABBED_CLASSES);
  nav.dataset.pdThesaurusReady = '1';
  list.classList.add('z-tabs-nav', 'z-tabs-desktop');

  // 原插件为窄屏插入的移动导航；桌面端由原 CSS 隐藏，保持结构一致。
  const mobile = document.createElement('ul');
  mobile.className = 'z-tabs-nav z-tabs-mobile';
  mobile.style.display = 'none';
  nav.insertBefore(mobile, list);
  const arrow = document.createElement('i');
  arrow.className = 'z-dropdown-arrow';
  nav.insertBefore(arrow, list);

  const activate = (index) => {
    tabs.forEach((tab, i) => {
      tab.classList.toggle('z-active', i === index);
      const link = tab.querySelector(':scope > a');
      if (link) link.setAttribute('aria-selected', String(i === index));
    });
    contents.forEach((panel, i) => {
      panel.classList.toggle('z-active', i === index);
      if (i === index) {
        panel.style.position = 'relative';
        panel.style.display = 'block';
      } else {
        panel.style.removeProperty('position');
        panel.style.display = 'none';
      }
    });
  };

  tabs.forEach((tab, index) => {
    tab.classList.add('z-tab');
    if (index === 0) tab.classList.add('z-first');
    if (index === tabs.length - 1) tab.classList.add('z-last');
    tab.dataset.link = `tab${index + 1}`;
    const link = tab.querySelector(':scope > a');
    if (link) {
      link.classList.add('z-link');
      link.setAttribute('role', 'tab');
      link.setAttribute('tabindex', '0');
      link.setAttribute('aria-selected', String(index === 0));
      link.addEventListener('click', (event) => {
        event.preventDefault();
        activate(index);
      });
      link.addEventListener('keydown', (event) => {
        if (event.key !== 'Enter' && event.key !== ' ') return;
        event.preventDefault();
        activate(index);
      });
    }

    // 移动导航仅保留同文本的结构，桌面阅读路径不依赖它。
    const item = document.createElement('li');
    const mobileLink = document.createElement('a');
    mobileLink.className = 'z-link';
    const title = document.createElement('span');
    title.className = 'z-title';
    if (link) title.append(...Array.from(link.childNodes).map((node) => node.cloneNode(true)));
    mobileLink.append(title);
    item.append(mobileLink);
    mobile.append(item);
  });

  // 原插件把已有内容包进 z-content；保留原有节点与词典 CSS class，不复制 HTML。
  const contents = [];
  panels.forEach((original, index) => {
    const content = document.createElement('div');
    content.className = `z-content${index === 0 ? ' z-active' : ''}`;
    const inner = document.createElement('div');
    inner.className = 'z-content-inner';
    original.replaceWith(content);
    inner.append(original);
    content.append(inner);
    content.style.position = index === 0 ? 'relative' : '';
    content.style.display = index === 0 ? 'block' : 'none';
    content.setAttribute('role', 'tabpanel');
    contents.push(content);
  });
  holder.classList.add('z-container');
  // replaceWith 会改变原数组的父级关系；直接使用新数组作为面板列表。
  activate(0);
  return true;
}
