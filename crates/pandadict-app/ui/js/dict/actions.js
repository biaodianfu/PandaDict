/**
 * 词典固定交互动作（`data-pd-dict-action`）的白名单解析与执行。
 *
 * 后端只把形状完全固定的词典 inline handler（toggle(this)、expand_big(this)…）
 * 改写成这里的固定 action 名；未知 handler 直接丢弃。前端只认这份冻结的动作表，
 * 不执行任何原命令字符串、不拼 HTML、不挂全局函数。
 *
 * 顶层不访问 DOM，可被 Node 直接导入测试。
 */
export const DICT_ACTIONS = Object.freeze([
  'toggle',
  'show-at-link',
  'toggle-image',
  'toggle-active',
  'toggle-enlarger',
  'toggle-hide',
  'toggle-infl',
  'expand-big',
  'expand-thumb',
  'show-next-image',
  'show-previous-image',
  'show-tab-0',
  'show-tab-1',
  'show-tab-2',
  'show-tab-3',
]);

/** 解析 `data-pd-dict-action`：只接受白名单里的固定动作名（无参数、无表达式）。 */
export function parseDictAction(value) {
  if (typeof value !== 'string') return null;
  const name = value.trim();
  return DICT_ACTIONS.includes(name) ? name : null;
}

export function isElementHidden(el) {
  if (!el) return true;
  if (el.style && el.style.display === 'none') return true;
  const view = el.ownerDocument && el.ownerDocument.defaultView;
  if (!view) return false;
  try {
    const cs = view.getComputedStyle(el);
    return cs.display === 'none';
  } catch (_) {
    return false;
  }
}

function show(el, display = 'block') {
  if (el && el.style) el.style.display = display;
}

function hide(el) {
  if (el && el.style) el.style.display = 'none';
}

function first(scope, selector) {
  return scope && typeof scope.querySelector === 'function' ? scope.querySelector(selector) : null;
}

/**
 * 执行一个已经通过 parseDictAction 校验的动作。
 * @param {string} action 白名单动作名
 * @param {Element} el 带 data-pd-dict-action 的被点击元素
 * @returns {boolean} 是否实际处理
 */
export function runDictAction(action, el) {
  if (!el || el.nodeType !== 1 || !DICT_ACTIONS.includes(action)) return false;
  switch (action) {
    // LDOCE6：toggle(this) 打开/关闭同一父节点里的 .content，并同步箭头。
    case 'toggle': {
      const parent = el.parentElement;
      const target = first(parent, '.content');
      if (!target) return false;
      const open = isElementHidden(target);
      show(target, open ? 'block' : 'none');
      const arrow = first(parent, 'span.arrow');
      if (arrow) arrow.textContent = open ? '\u25BC' : '\u25BA';
      return true;
    }
    // LDOCE6：showAtLink(this) 切换紧随其后的 nattr=at-link 弹层。
    case 'show-at-link': {
      const next = el.nextElementSibling;
      if (!next) return false;
      show(next, isElementHidden(next) ? 'block' : 'none');
      return true;
    }
    // LDOCE6：toggleImg(this) 在缩略高度与完整高度之间切换（不再受 16px 发音样式影响）。
    case 'toggle-image': {
      const expanded = el.classList.toggle('pd-img-expanded');
      if (expanded) {
        el.style.maxHeight = 'none';
      } else {
        el.style.removeProperty('max-height');
      }
      return true;
    }
    // OALD10：toggle_active(this) 切换父级 .unbox 的 is-active（正文显隐交给词典 CSS）。
    case 'toggle-active': {
      const parent = el.parentElement;
      if (!parent) return false;
      parent.classList.toggle('is-active');
      return true;
    }
    // OALD10：toggle_enlarger(this) 在 fullsize / thumb 两张图之间切换。
    case 'toggle-enlarger': {
      const full = first(el, '.fullsize');
      const thumb = first(el, '.thumb');
      if (!full || !thumb) return false;
      const showFull = isElementHidden(full);
      show(full, showFull ? 'block' : 'none');
      show(thumb, showFull ? 'none' : 'block');
      return true;
    }
    // OALD10 的原版 helper（probe 中未出现，保留白名单映射以兼容同系列词条）。
    case 'toggle-hide': {
      el.classList.toggle('hide');
      return true;
    }
    // OALD9：toggle_infl(this) 切换 top-g 里 res-g > vp-gs 动词变形表，并切换箭头 class。
    case 'toggle-infl': {
      const scope = el.closest('top-g, subentry-g') || el.parentElement;
      const box = first(scope, 'res-g vp-gs, res-g .vp-gs, vp-gs');
      if (!box) return false;
      show(box, isElementHidden(box) ? 'block' : 'none');
      el.classList.toggle('Clicked');
      return true;
    }
    // OALD9 / OALD10：expand_big(this) 在最近的 .pic 容器内显示大图、隐藏缩略图。
    case 'expand-big': {
      const box = el.closest('.pic') || el.parentElement;
      const full = first(box, '.big_pic, .big_pic_am');
      const thumb = first(box, '.pic_thumb, .pic_thumb_am');
      if (!full || !thumb) return false;
      show(full, 'block');
      hide(thumb);
      return true;
    }
    // OALD9 / OALD10：expand_thumb(this) 反过来显示缩略图、隐藏大图。
    case 'expand-thumb': {
      const box = el.closest('.pic') || el.parentElement;
      const full = first(box, '.big_pic, .big_pic_am');
      const thumb = first(box, '.pic_thumb, .pic_thumb_am');
      if (!full || !thumb) return false;
      hide(full);
      show(thumb, 'block');
      return true;
    }
    // OALD8：隐藏自己并显示相邻的兄弟图片（nextElementSibling 已跳过空白文本节点，
    // 同时兼容原版的 nextSibling 与 nextSibling.nextSibling 两种写法）。
    case 'show-next-image':
    case 'show-previous-image': {
      const sibling = action === 'show-next-image'
        ? el.nextElementSibling
        : el.previousElementSibling;
      if (!sibling || sibling.tagName !== 'IMG') return false;
      hide(el);
      show(sibling, 'block');
      return true;
    }
    // 牛朗韦柯高阶 Tab 合集反查：原版 js_display(this,num) 在标题栏与
    // 紧随其后的 .n_c 内容区之间切换第 num 卷。这里只按固定索引切换
    // display 与配色，不接受任意选择器/HTML/脚本。
    case 'show-tab-0':
    case 'show-tab-1':
    case 'show-tab-2':
    case 'show-tab-3': {
      const index = Number(action.slice(-1));
      const bar = el.parentElement;
      const section = bar && bar.nextElementSibling && bar.nextElementSibling.nextElementSibling;
      if (!section) return false;
      const titles = Array.from(bar.children || []).filter(
        (child) => child.classList && child.classList.contains('each_smgs'),
      );
      const contents = Array.from(section.children || []).filter(
        (child) => child.classList && child.classList.contains('dict_content_display'),
      );
      if (index >= titles.length || index >= contents.length) return false;
      for (let i = 0; i < contents.length; i += 1) {
        show(contents[i], i === index ? 'block' : 'none');
      }
      for (let i = 0; i < titles.length; i += 1) {
        if (!titles[i].style) continue;
        titles[i].style.background = i === index ? '#0072c6' : '#efefef';
        titles[i].style.color = i === index ? '#FFFFFF' : '#0072c6';
      }
      return true;
    }
    default:
      return false;
  }
}
