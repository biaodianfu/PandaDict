/**
 * CDEPE（剑桥高阶英汉双解词典 V2024.10.2）展示层补全。
 *
 * 原始页面依赖 cdepe.js：
 *  - 取消 `.cdepe{display:none}`，显示整部词典；
 *  - 生成词性导航与词典/栏目导航；
 *  - 折叠 More examples、Smart vocabulary、Idioms 等 `<amp-accordion>` 区块；
 *  - 默认隐藏中文释义，点击当前白色词性块时切换。
 *
 * 这里只复刻展示与安全的本地状态切换，不执行词典脚本，也不请求远程资源。
 */

const POS_LABELS = Object.freeze({
  noun: 'n.',
  verb: 'v.',
  adjective: 'adj.',
  adverb: 'adv.',
  preposition: 'prep.',
  conjunction: 'conj.',
  pronoun: 'pron.',
  determiner: 'det.',
  exclamation: 'excl.',
  'modal verb': 'modal v.',
  'auxiliary verb': 'auxiliary v.',
  number: 'number',
  prefix: 'prefix',
  suffix: 'suffix',
});

export function cdepePosLabel(raw) {
  const text = String(raw || '').trim().toLowerCase();
  return POS_LABELS[text] || String(raw || '').trim();
}

export function cdepeDictLabel(id) {
  const text = String(id || '').trim();
  return text.toLowerCase() === 'combinations' ? 'COLLOCATIONS' : text.toUpperCase();
}

function setOpen(header, open) {
  const host = header.parentElement;
  if (!host) return;
  if (open) host.setAttribute('expanded', '');
  else host.removeAttribute('expanded');
  const body = header.nextElementSibling;
  if (body) body.style.display = open ? 'block' : 'none';
}

function bindCollapse(header) {
  setOpen(header, false);
  header.style.cursor = 'pointer';
  header.addEventListener('click', (event) => {
    event.stopPropagation();
    setOpen(header, !header.parentElement?.hasAttribute('expanded'));
  });
}

export function setupCdepe(shadow) {
  if (!shadow) return;
  const root = shadow.querySelector('body-content.cdepe') || shadow.querySelector('.cdepe');
  if (!root) return;

  // 词典样式默认把根节点设为 display:none，等原 JS show()；这里由受控逻辑点亮。
  root.style.setProperty('display', 'block', 'important');
  root.classList.add('pd-cdepe-zh-off');

  const doc = root.ownerDocument;
  // 根节点直接位于 ShadowRoot 下时 parentElement 为 null，必须用 parentNode。
  const parent = root.parentNode;
  if (!parent) return;

  // 同一结果里重复初始化时保持幂等。
  parent.querySelectorAll(':scope > .cdepe-nav, :scope > .cdepe-nav-dict').forEach((n) => n.remove());

  const pageEls = Array.from(root.querySelectorAll('.page > [data-id]'));
  const posNav = doc.createElement('div');
  posNav.className = 'cdepe-nav';
  const dictNav = doc.createElement('div');
  dictNav.className = 'cdepe-nav-dict';
  parent.insertBefore(posNav, root);
  parent.insertBefore(dictNav, root);

  const activeDictId = () => {
    const active = Array.from(dictNav.children).find((s) => s.classList.contains('active'));
    if (!active || active.textContent === 'All') return pageEls[0]?.getAttribute('data-id') || '';
    return active.getAttribute('data-pd-cdepe-id') || '';
  };
  const entriesForDict = (id) => Array.from(
    root.querySelectorAll(`.page > [data-id="${id}"] .entry-body__el`),
  );
  const applyEntryFilter = (index) => {
    entriesForDict(activeDictId()).forEach((entry, i) => {
      entry.style.display = index < 0 || i === index ? '' : 'none';
    });
  };
  const fillPosNav = () => {
    posNav.replaceChildren();
    for (const entry of entriesForDict(activeDictId())) {
      const pos = entry.querySelector('.pos-header .pos.dpos, .pos-header .pos');
      const span = doc.createElement('span');
      span.textContent = cdepePosLabel(pos?.textContent) || '—';
      span.style.padding = '.2rem 1.2rem';
      posNav.appendChild(span);
    }
    const all = doc.createElement('span');
    all.textContent = 'All';
    all.classList.add('active');
    all.style.padding = '.2rem 1.2rem';
    posNav.appendChild(all);
    applyEntryFilter(-1);
  };

  for (const page of pageEls) {
    const id = page.getAttribute('data-id') || '';
    const span = doc.createElement('span');
    span.textContent = cdepeDictLabel(id);
    span.setAttribute('data-pd-cdepe-id', id);
    dictNav.appendChild(span);
  }
  const allDict = doc.createElement('span');
  allDict.textContent = 'All';
  allDict.classList.add('active');
  dictNav.appendChild(allDict);
  fillPosNav();

  dictNav.addEventListener('click', (event) => {
    const span = event.target.closest('span');
    if (!span || span.parentElement !== dictNav) return;
    dictNav.querySelectorAll('span').forEach((s) => s.classList.remove('active'));
    span.classList.add('active');
    const chosen = span.getAttribute('data-pd-cdepe-id');
    for (const page of pageEls) {
      page.style.display = !chosen || page.getAttribute('data-id') === chosen ? '' : 'none';
    }
    fillPosNav();
  });
  posNav.addEventListener('click', (event) => {
    const span = event.target.closest('span');
    if (!span || span.parentElement !== posNav) return;
    if (span.classList.contains('active')) {
      root.classList.toggle('pd-cdepe-zh-off');
      return;
    }
    posNav.querySelectorAll('span').forEach((s) => s.classList.remove('active'));
    span.classList.add('active');
    const spans = Array.from(posNav.children);
    applyEntryFilter(span.textContent === 'All' ? -1 : spans.indexOf(span));
  });

  // 默认配置：unfoldBox2/4/5 均为 false；保留原词典的折叠与点击展开行为。
  // 橙色折叠块的三个标题分别是 American Dictionary（div.link .di-head）、
  // Examples of flower（#dataset-example .c_h）和 Collocations with flower
  //（.dataset .cpexamps .cpexamps-head）。原 cdepe.js 的 fnUnfoldBox5 也会隐藏其下一兄弟。
  root.querySelectorAll([
    'section > header.ca_h',
    'div.xref > h3.bb',
    '.sense-body .phrase-head',
    '.dataset div.cpexamps .cpexamps-head',
    'div#dataset-example .c_h',
    'div.link .di-head',
  ].join(', '))
    .forEach(bindCollapse);

  // simpleFoldBox4Title 为 true。
  root.querySelectorAll('.smartt header.ca_h').forEach((header) => {
    for (const node of header.childNodes) {
      if (node.nodeType === 3 && /SMART Vocabulary/i.test(node.nodeValue || '')) {
        node.nodeValue = 'Smart vocabulary';
      }
    }
  });
}
