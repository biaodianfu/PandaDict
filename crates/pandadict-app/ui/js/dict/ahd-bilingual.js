/**
 * American Heritage English-Chinese Dictionary（ahd3e）：恢复原 ahd3e.js 的
 * 双语切换。原版页面就绪后先隐藏全部 `.ahd3e_chn`（默认仅英文）：
 *  - 点击带 `.ahd3e_switch_lang.switch_siblings` 的英文词性、释义或例句，
 *    显示/隐藏它的同级中文；
 *  - 点击词头旁的 `.ahd3e_show_all`（CSS 画成 trans 按钮），显示/隐藏全部中文；
 *  - `.switch_children` 分支切换它的直属中文子元素。
 * 这里只复刻显隐，不执行词典自带的 jQuery 脚本。
 */
const TRIGGER_SELECTOR = '.ahd3e_switch_lang.switch_children, .ahd3e_switch_lang.switch_siblings';

function setShown(el, shown) {
  if (shown) el.style.removeProperty('display');
  else el.style.display = 'none';
}

function pairedChinese(trigger) {
  if (trigger.classList.contains('switch_siblings')) {
    const parent = trigger.parentElement;
    return parent ? Array.from(parent.children).filter((el) =>
      el !== trigger && el.classList.contains('ahd3e_chn')) : [];
  }
  return Array.from(trigger.children).filter((el) => el.classList.contains('ahd3e_chn'));
}

export function setupAhdBilingual(shadow) {
  const entries = Array.from(shadow.querySelectorAll('.ahd3e_entry'));
  if (!entries.length) return;
  if (entries.every((entry) => entry.dataset.pdAhdBilingual === '1')) return;

  const chinese = Array.from(shadow.querySelectorAll('.ahd3e_chn'));
  chinese.forEach((el) => setShown(el, false));
  const triggers = Array.from(shadow.querySelectorAll(TRIGGER_SELECTOR));
  const allButtons = Array.from(shadow.querySelectorAll('.ahd3e_show_all'));

  const syncTrigger = (trigger) => {
    trigger.setAttribute('aria-expanded', String(pairedChinese(trigger)
      .some((el) => el.style.display !== 'none')));
  };

  triggers.forEach((trigger) => {
    trigger.setAttribute('role', 'button');
    if (!trigger.hasAttribute('tabindex')) trigger.setAttribute('tabindex', '0');
    trigger.setAttribute('title', '点击显示或隐藏对应中文');
    syncTrigger(trigger);
    const activate = () => {
      const targets = pairedChinese(trigger);
      targets.forEach((el) => setShown(el, el.style.display === 'none'));
      if (trigger.classList.contains('switch_siblings')) {
        // 原脚本会在 switch_siblings 触发源里一起切换 switch_siblings 子元素。
        Array.from(trigger.children)
          .filter((el) => el.matches('.ahd3e_switch_lang.switch_siblings'))
          .forEach((el) => setShown(el, el.style.display === 'none'));
      }
      syncTrigger(trigger);
    };
    trigger.addEventListener('click', (event) => {
      event.preventDefault();
      activate();
    });
    trigger.addEventListener('keydown', (event) => {
      if (event.key !== 'Enter' && event.key !== ' ') return;
      event.preventDefault();
      activate();
    });
  });

  let allOpen = false;
  const setAll = (open) => {
    allOpen = open;
    chinese.forEach((el) => setShown(el, open));
    allButtons.forEach((button) => {
      button.classList.toggle('active', open);
      button.setAttribute('aria-pressed', String(open));
    });
    triggers.forEach(syncTrigger);
  };
  allButtons.forEach((button) => {
    button.setAttribute('role', 'button');
    button.setAttribute('tabindex', '0');
    button.setAttribute('aria-label', '显示或隐藏全部中文');
    button.setAttribute('aria-pressed', 'false');
    button.setAttribute('title', '显示或隐藏全部中文');
    const activate = () => setAll(!allOpen);
    button.addEventListener('click', (event) => {
      event.preventDefault();
      event.stopPropagation();
      activate();
    });
    button.addEventListener('keydown', (event) => {
      if (event.key !== 'Enter' && event.key !== ' ') return;
      event.preventDefault();
      event.stopPropagation();
      activate();
    });
  });

  entries.forEach((entry) => { entry.dataset.pdAhdBilingual = '1'; });
}
