/**
 * 新世纪汉英大词典：本地复刻 xsjhy20oct2.js 的阅读交互。
 *
 * 原脚本通过 IndexedDB 保存用户设置并动态生成字号浮球。这里不调用原脚本、
 * 不访问 IndexedDB/网络；设置只保存于当前页面会话，默认值与词典脚本一致：
 * mode=2（读音上下文二选一）、字号 16px、点击词头折叠/展开、过渡开启、
 * 子释义符号 ❀。
 */

export const XSJHY_DEFAULT_CONFIG = Object.freeze({
  fontSize: 16,
  tabHide: true,
  transition: true,
  mode: 2,
  subsenseindicator: '❀',
});

const sessionConfig = { ...XSJHY_DEFAULT_CONFIG };

function makeElement(doc, tag, className = '', text = '') {
  const el = doc.createElement(tag);
  if (className) el.className = className;
  if (text) el.textContent = text;
  return el;
}

function appendSettingToggle(doc, parent, labelText, className) {
  const box = makeElement(doc, 'div', className);
  box.append(makeElement(doc, 'div', 'title', labelText));
  const label = makeElement(doc, 'label', 'toggler');
  const input = makeElement(doc, 'input');
  input.type = 'checkbox';
  label.append(input, makeElement(doc, 'span', 'slider round'));
  box.append(label);
  parent.append(box);
  return { box, input };
}

function buildSettings(doc) {
  const wrap = makeElement(doc, 'div', 'userconfig');
  const fontsize = makeElement(doc, 'div', 'fontsize');
  fontsize.append(
    makeElement(doc, 'div', 'title', '字体大小'),
    makeElement(doc, 'div', 'minus'),
    makeElement(doc, 'div', 'showfontsize'),
    makeElement(doc, 'div', 'plus'),
  );
  wrap.append(fontsize);
  const tabHide = appendSettingToggle(doc, wrap, '点击展开收起', 'tab_hide_container');
  const transition = appendSettingToggle(doc, wrap, '过渡动画开关', 'transition_container');
  const mode = appendSettingToggle(doc, wrap, '点击跳转', 'mode_container');
  mode.box.append(makeElement(doc, 'div', 'title', '左右切换'));
  const indicator = makeElement(doc, 'div', 'subsenseindicator');
  const content = makeElement(doc, 'div', 'content');
  const input = makeElement(doc, 'input');
  input.type = 'text';
  const confirm = makeElement(doc, 'span', '', '确认');
  content.append(input, confirm);
  indicator.append(makeElement(doc, 'div', 'title', '子释义前的图标：'), content);
  wrap.append(indicator, makeElement(doc, 'div', 'reset', '点击还原默认设置'));
  for (const el of [fontsize.querySelector('.minus'), fontsize.querySelector('.plus'), confirm, wrap.querySelector('.reset')]) {
    el.style.cursor = 'pointer';
  }
  return {
    wrap,
    fontDisplay: fontsize.querySelector('.showfontsize'),
    minus: fontsize.querySelector('.minus'),
    plus: fontsize.querySelector('.plus'),
    tabHide: tabHide.input,
    transition: transition.input,
    mode: mode.input,
    indicatorInput: input,
    indicatorConfirm: confirm,
    reset: wrap.querySelector('.reset'),
  };
}

export function setupXsjhy(shadow) {
  const root = shadow.querySelector('.xsjhy20oct2');
  const container = shadow.querySelector('.xsjhy20oct2_container');
  const ball = container && container.querySelector('span.floatball');
  if (!root || !container || !ball || root.dataset.pdXsjhyReady === '1') return false;
  root.dataset.pdXsjhyReady = '1';
  container.dataset.pdXsjhyReady = '1';

  const state = { ...sessionConfig };
  const tabs = Array.from(root.querySelectorAll('.fayintab .single'));
  const contexts = Array.from(root.querySelectorAll('.context'));
  const categories = Array.from(root.querySelectorAll('.category'));
  const heads = Array.from(root.querySelectorAll('.context > .head'));
  const groups = Array.from(root.querySelectorAll('div.fayintab'));
  const foldPairs = heads.map((head) => {
    const category = head.nextElementSibling;
    return category && category.classList.contains('category') ? { head, category } : null;
  }).filter(Boolean);
  // 与原 initializeHeight 一致：类别下只有一个主义项时隐藏 "1." 编号。
  categories.forEach((category) => {
    const singles = Array.from(category.querySelectorAll('.context > .category > .sense.single'));
    if (singles.length === 1) singles[0].classList.add('snhide');
  });
  const targetOf = (tab) => {
    const anchor = tab.querySelector('a');
    return String((anchor && (anchor.getAttribute('orihref') || anchor.getAttribute('href'))) || '')
      .replace(/^entry:\/\//, '')
      .replace(/^#/, '');
  };
  const contextFor = (tab) => {
    const id = targetOf(tab);
    return contexts.find((ctx) => ctx.id === id) || null;
  };
  const activate = (tab) => {
    const ctx = contextFor(tab);
    if (!ctx) return;
    tabs.forEach((item) => item.classList.toggle('active', contextFor(item) === ctx));
    contexts.forEach((item) => item.classList.toggle('active', item === ctx));
  };

  // 字号浮球：只创建本地 DOM，不执行原脚本的 innerHTML 字符串。
  ball.replaceChildren();
  const dot = makeElement(shadow.ownerDocument || document, 'span', 'ph', '●');
  const ui = buildSettings(shadow.ownerDocument || document);
  ball.append(dot, ui.wrap);
  ui.wrap.classList.remove('active');

  const indicator = () => {
    root.querySelectorAll('.sub.desc').forEach((el) => el.setAttribute('indicator', state.subsenseindicator));
  };
  const applyTransition = () => {
    categories.forEach((el) => el.classList.toggle('transition', state.transition));
    contexts.forEach((el) => el.classList.toggle('transition', state.transition));
  };
  const applyMode = () => {
    root.classList.toggle('mode2', state.mode === 2);
    if (state.mode === 2) {
      for (const group of groups) {
        if (!group.querySelector('.single.active')) {
          const first = group.querySelector('.single');
          if (first) first.classList.add('active');
        }
      }
      const activeTab = tabs.find((tab) => tab.classList.contains('active')) || tabs[0];
      if (activeTab) activate(activeTab);
    }
  };
  const applyFont = () => {
    container.style.fontSize = `${state.fontSize}px`;
    ui.fontDisplay.textContent = `${state.fontSize}px`;
  };
  const syncSettings = () => {
    ui.tabHide.checked = state.tabHide;
    ui.transition.checked = state.transition;
    ui.mode.checked = state.mode === 2;
    ui.indicatorInput.placeholder = state.subsenseindicator;
  };
  const markChanged = () => {
    ui.reset.textContent = '点击还原默认设置';
  };

  // 单读音时原脚本隐藏读音切换条。
  const topSingles = root.querySelectorAll('.fayintab.top .fayintab.single');
  if (topSingles.length <= 1) root.querySelectorAll('.fayintab').forEach((el) => { el.style.display = 'none'; });

  tabs.forEach((tab) => {
    tab.addEventListener('click', (event) => {
      if (state.mode === 2) {
        event.preventDefault();
        activate(tab);
      } else {
        const ctx = contextFor(tab);
        if (ctx) {
          event.preventDefault();
          ctx.scrollIntoView({ behavior: 'smooth', block: 'start' });
        }
      }
    });
    tab.setAttribute('role', 'tab');
    tab.setAttribute('tabindex', '0');
    tab.addEventListener('keydown', (event) => {
      if (event.key !== 'Enter' && event.key !== ' ') return;
      event.preventDefault();
      tab.click();
    });
  });

  // 词头点击折叠/展开当前读音上下文的内容。
  const setCategoryOpen = (category, head, open) => {
    category.classList.toggle('hide', !open);
    category.style.height = open ? 'auto' : '0';
    if (head) head.classList.toggle('hide', !open);
  };
  heads.forEach((head) => {
    const category = head.nextElementSibling;
    if (!category || !category.classList.contains('category')) return;
    head.setAttribute('role', 'button');
    head.setAttribute('tabindex', '0');
    const toggle = (event) => {
      if (!state.tabHide) return;
      if (event) event.preventDefault();
      setCategoryOpen(category, head, category.classList.contains('hide'));
    };
    head.addEventListener('click', toggle);
    head.addEventListener('keydown', (event) => {
      if (event.key === 'Enter' || event.key === ' ') toggle(event);
    });
  });

  // 「有关词组」与原脚本一致，从容器查找：它可能是 .xsjhy20oct2 的兄弟节点。
  const cizu = container.querySelector('.cizu_container');
  if (cizu) cizu.addEventListener('click', () => cizu.classList.toggle('active'));

  dot.setAttribute('role', 'button');
  dot.setAttribute('tabindex', '0');
  dot.setAttribute('aria-label', '展开或收起词典设置');
  const toggleSettings = () => {
    const active = ui.wrap.classList.contains('active');
    dot.classList.toggle('active', !active);
    ui.wrap.classList.toggle('active', !active);
    ball.classList.toggle('active', !active);
  };
  dot.addEventListener('click', toggleSettings);
  dot.addEventListener('keydown', (event) => {
    if (event.key !== 'Enter' && event.key !== ' ') return;
    event.preventDefault();
    toggleSettings();
  });

  const setFontSize = (next) => {
    state.fontSize = Math.max(5, Math.min(40, next));
    applyFont();
    sessionConfig.fontSize = state.fontSize;
    markChanged();
  };
  ui.minus.addEventListener('click', () => setFontSize(state.fontSize - 1));
  ui.plus.addEventListener('click', () => setFontSize(state.fontSize + 1));
  ui.tabHide.addEventListener('change', () => {
    state.tabHide = ui.tabHide.checked;
    sessionConfig.tabHide = state.tabHide;
    if (!state.tabHide) foldPairs.forEach(({ category, head }) => setCategoryOpen(category, head, true));
    markChanged();
  });
  ui.transition.addEventListener('change', () => {
    state.transition = ui.transition.checked;
    sessionConfig.transition = state.transition;
    applyTransition();
    markChanged();
  });
  ui.mode.addEventListener('change', () => {
    state.mode = ui.mode.checked ? 2 : 1;
    sessionConfig.mode = state.mode;
    applyMode();
    markChanged();
  });
  ui.indicatorConfirm.addEventListener('click', () => {
    state.subsenseindicator = ui.indicatorInput.value.trim() || XSJHY_DEFAULT_CONFIG.subsenseindicator;
    sessionConfig.subsenseindicator = state.subsenseindicator;
    indicator();
    markChanged();
  });
  ui.reset.addEventListener('click', () => {
    Object.assign(state, XSJHY_DEFAULT_CONFIG);
    Object.assign(sessionConfig, XSJHY_DEFAULT_CONFIG);
    container.style.fontSize = `${state.fontSize}px`;
    tabs.forEach((tab) => tab.classList.remove('active'));
    contexts.forEach((ctx) => ctx.classList.remove('active'));
    ui.indicatorInput.value = '';
    foldPairs.forEach(({ category, head }) => setCategoryOpen(category, head, true));
    applyFont();
    applyTransition();
    applyMode();
    indicator();
    syncSettings();
    ui.reset.textContent = '已还原默认设置';
  });

  applyMode();
  applyTransition();
  applyFont();
  indicator();
  syncSettings();
  return true;
}
