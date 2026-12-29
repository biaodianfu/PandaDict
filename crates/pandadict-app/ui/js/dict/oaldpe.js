/**
 * OALDPE（牛津高阶英语词典第10版·英汉双解精装版）展示层补全。
 *
 * 原包由 oaldpe.js 在加载后动态生成词性导航、折叠状态、图片/中文切换等。
 * 本项目不执行词典脚本，这里只复刻默认配置下的关键展示行为：
 *  - 生成 .oaldpe-nav，默认选中第一项并只显示第一个 .oald 词条；
 *  - 点击导航项切换词条；点击当前项切换中文显隐；
 *  - 折叠块（Homophones / Collocations / Extra Examples 等）默认收起，
 *    仅原配置 autoUnfoldBox2.wordorigin 的 Word Origin 默认展开；
 *  - Idioms / Phrasal verbs 按原默认展开；图片默认显示缩略图；
 *  - 添加原版的 O10 圆形入口图标（点击可切换中文）。
 */

const OALDPE_POS = Object.freeze({
  noun: 'n.',
  adjective: 'adj.',
  adverb: 'adv.',
  abbreviation: 'abbr.',
  'adverb, adjective': 'adv., adj.',
  verb: 'v.',
  'phrasal verb': 'phrasal v.',
  exclamation: 'interj.',
  idiom: 'idiom',
  conjunction: 'conj.',
  preposition: 'prep.',
  'modal verb': 'modal v.',
  'combining form': 'combining form',
  prefix: 'prefix',
  'linking verb': 'linking v.',
  suffix: 'suffix',
  number: 'num.',
  pronoun: 'pron.',
  'ordinal number': 'ordinal num.',
  determiner: 'det.',
  'auxiliary verb': 'aux. v.',
  'indefinite article': 'indefinite a.',
  'definite article': 'definite a.',
  'infinitive marker': 'infinitive marker',
  symbol: 'symbol',
  'adjective, adverb': 'adj., adv.',
  'adverb, preposition': 'adv., prep.',
  'noun, adjective': 'n., adj.',
  'short form': 'short form',
  'noun, exclamation': 'n., interj.',
  'determiner, pronoun': 'det., pron.',
  'noun, verb': 'n., v.',
});

export function oaldpePosLabel(raw) {
  const text = String(raw || '').trim().toLowerCase();
  return OALDPE_POS[text] || String(raw || '').trim();
}

function make(tag, className, text) {
  const el = document.createElement(tag);
  if (className) el.className = className;
  if (text !== undefined) el.textContent = text;
  return el;
}

function setupGear(root) {
  if (root.querySelector(':scope > .oaldpe-config-gear')) return;
  const gear = make('div', 'oaldpe-config-gear');
  const head = make('div', 'oaldpe-config-gear__head');
  const brand = make('div', 'oaldpe-config-gear__head__brand');
  const dictname = make('div', 'dictname');
  dictname.append(make('span', 'abbv', 'OALD'), make('span', 'ver', ' 10th '), ' edition');
  const arts = make('div', 'dictarts', '—— Artworks from OXFORD');
  brand.append(dictname, arts);
  const icon = make('div', 'oaldpe-config-gear__head__icon');
  head.append(brand, icon);
  gear.append(head);
  gear.addEventListener('click', () => root.classList.toggle('pd-oaldpe-zh-off'));
  const first = root.querySelector(':scope > .oaldpe-nav');
  root.insertBefore(gear, first ? first.nextSibling : root.firstChild);
}

export function setupOaldpe(shadow) {
  const root = shadow.querySelector('body-content.oaldpe, .oaldpe');
  if (!root) return;
  root.style.setProperty('display', 'block', 'important');
  const entries = Array.from(root.querySelectorAll('.oald'));
  if (!entries.length) return;

  // 删除上次渲染可能残留的生成节点，保证重复初始化安全。
  root.querySelectorAll(':scope > .oaldpe-nav, :scope > .oaldpe-config-gear')
    .forEach((el) => el.remove());

  const nav = make('div', 'oaldpe-nav');
  for (const entry of entries) {
    const pos = entry.querySelector('.webtop .pos');
    const head = entry.querySelector('.webtop .headword');
    const text = (pos && pos.textContent.trim()) || (head && head.textContent.trim()) || '';
    const span = make('span', '', oaldpePosLabel(text));
    span.style.padding = '.2rem 1.2rem';
    nav.appendChild(span);
  }
  const all = make('span', '', 'All');
  all.style.padding = '.2rem 1.2rem';
  nav.appendChild(all);

  const showEntry = (index) => {
    entries.forEach((entry, i) => {
      const visible = index < 0 || i === index;
      // 2024.11+ 的 CSS 默认隐藏 .oald，并用 .visible 显示；旧版裸 inline 即可。
      entry.classList.toggle('visible', visible);
      entry.style.display = visible ? 'block' : 'none';
    });
  };
  nav.firstElementChild.classList.add('active');
  showEntry(0);
  nav.addEventListener('click', (event) => {
    const span = event.target instanceof Element ? event.target.closest('span') : null;
    if (!span || span.parentElement !== nav) return;
    if (span.classList.contains('active')) {
      root.classList.toggle('pd-oaldpe-zh-off');
      return;
    }
    nav.querySelectorAll('span').forEach((s) => s.classList.remove('active'));
    span.classList.add('active');
    showEntry(span.textContent === 'All' ? -1 : Array.from(nav.children).indexOf(span));
  });
  root.prepend(nav);
  setupGear(root);

  // 折叠块 2：默认全部折叠；原 autoUnfoldBox2 配置只自动展开 wordorigin。
  root.querySelectorAll('.collapse .unbox > .box_title').forEach((title) => {
    const unbox = title.parentElement;
    const body = title.nextElementSibling;
    if (!body) return;
    const setOpen = (open) => {
      unbox.classList.toggle('is-active', open);
      body.style.display = open ? 'block' : 'none';
    };
    setOpen(unbox.getAttribute('unbox') === 'wordorigin');
    title.addEventListener('click', (event) => {
      event.stopPropagation();
      setOpen(!unbox.classList.contains('is-active'));
    });
  });

  // 折叠块 3：09 版默认展开 Idioms / Phrasal verbs；11 版把 unwrap 默认改为
  // false，CSS 本身已隐藏正文，不能再强行加 expanded/height。
  root.querySelectorAll('.idioms, .phrasal_verb_links').forEach((section) => {
    const heading = section.querySelector(':scope > .idioms_heading, :scope > .unbox');
    const content = Array.from(section.children).find((el) => el !== heading);
    if (!content || getComputedStyle(content).display === 'none') return;
    section.classList.add('expanded');
    section.style.height = 'auto';
  });

  // 原图默认显示缩略图；点击后的全屏预览由通用的 image-preview.js 绑定。
  root.querySelectorAll('#ox-enlarge').forEach((box) => {
    const full = box.querySelector('.fullsize');
    const thumb = box.querySelector('.thumb');
    if (full && thumb) {
      full.style.display = 'none';
      thumb.style.display = 'block';
    }
  });
}
