/**
 * LDOCE5++（朗文当代高级英语辞典第5版）中 COLLOCATIONS / THESAURUS 等
 * `.lm5ppBox` 折叠块。原 LM5Switch.js 的 boxSetup() 给 `.lm5ppBoxHead`
 * 绑定 toggleBox()：切换 BoxHide、旋转 +/− 并显示 .BoxPanel。
 * 应用不执行词典脚本，这里只复刻这一个安全的本地显隐切换。
 */

export function setLdoce5BoxOpen(box, open) {
  box.classList.toggle('BoxHide', !open);
  box.querySelectorAll('.LDOCE5pp_sensefold').forEach((el) => {
    el.classList.toggle('foldsign_fold', !open);
  });
  Array.from(box.children).filter((el) => el.classList.contains('BoxPanel')).forEach((panel) => {
    panel.style.display = open ? 'block' : 'none';
    panel.style.height = open ? 'auto' : '0';
    panel.style.opacity = open ? '1' : '0';
  });
}

/**
 * 原 LM5Switch.js 在初始化时执行：
 *   $('.Sense.Subentry').css('-webkit-animation', '');
 *
 * 词条 HTML 给部分义项内联了延迟 5 秒的 `switchcross` 动画，关键帧把
 * background-color 设为 currentColor；脚本被安全剔除后动画仍会触发，
 * 几秒后正文义项就整块变成黑色。只移除这个内联动画，保留同一条 style
 * 里的 display:none 等原有状态。
 */
export function clearLdoce5SwitchAnimation(shadow) {
  let cleared = 0;
  shadow.querySelectorAll('.Sense.Subentry').forEach((el) => {
    if (!el.style) return;
    const animation = el.style.getPropertyValue('-webkit-animation')
      || el.style.getPropertyValue('animation');
    if (!/switchcross/i.test(animation)) return;
    el.style.removeProperty('-webkit-animation');
    el.style.removeProperty('animation');
    cleared += 1;
  });
  return cleared;
}

export function setupLdoce5Boxes(shadow) {
  // 原脚本的根部初始化，必须在 5 秒延迟动画开始前清掉义项背景动画。
  clearLdoce5SwitchAnimation(shadow);
  shadow.querySelectorAll('.lm5ppBox').forEach((box) => {
    const heads = Array.from(box.children).filter((el) => el.classList.contains('lm5ppBoxHead'));
    const panels = Array.from(box.children).filter((el) => el.classList.contains('BoxPanel'));
    if (!heads.length || !panels.length) return;

    // .LDOCEVERSION_new .BoxPanel 由词典 CSS 默认隐藏；纯 BoxHide 旧块也在这里同步。
    if (box.classList.contains('BoxHide')) {
      panels.forEach((panel) => {
        panel.style.display = 'none';
        panel.style.height = '0';
        panel.style.opacity = '0';
      });
    }

    heads.forEach((head) => {
      head.addEventListener('click', (event) => {
        if (event.target instanceof Element && event.target.closest('a')) return;
        event.preventDefault();
        event.stopPropagation();
        setLdoce5BoxOpen(box, box.classList.contains('BoxHide'));
      });
    });
  });
  setupLdoce5Folds(shadow);
  setupLdoce5Badges(shadow);
}

// 原 LM5Switch.js 的 easteggSetup()：
// `.lm5ppMenu .corpusegg` 点击切换所有 `.corpus`（Examples from the Corpus）；
// `.bussdictegg` 只在词条有 `.bussdict` 时显示，点击切换商务词典内容。
export function setupLdoce5Badges(shadow) {
  const setVisible = (el, show) => {
    if (!show) {
      el.style.display = 'none';
      return;
    }
    el.style.removeProperty('display');
    if (getComputedStyle(el).display === 'none') el.style.display = 'block';
  };
  const corpora = Array.from(shadow.querySelectorAll('.corpus'));
  const corpusBadge = shadow.querySelector('.lm5ppMenu .corpusegg');
  if (corpusBadge) {
    if (!corpora.length) {
      corpusBadge.style.display = 'none';
    } else {
      const switchCorpus = shadow.querySelector('#switch_corpus');
      corpusBadge.setAttribute('role', 'button');
      corpusBadge.setAttribute('tabindex', '0');
      corpusBadge.setAttribute('aria-pressed', 'false');
      const syncPressed = (show) => {
        corpusBadge.setAttribute('aria-pressed', String(show));
        corpusBadge.classList.toggle('pd-active', show);
      };
      const setCorpus = (show) => {
        corpora.forEach((el) => setVisible(el, show));
        if (switchCorpus) switchCorpus.checked = show;
        syncPressed(show);
      };
      corpusBadge.addEventListener('click', (event) => {
        event.preventDefault();
        event.stopPropagation();
        setCorpus(corpusBadge.getAttribute('aria-pressed') !== 'true');
      });
      corpusBadge.addEventListener('keydown', (event) => {
        if (event.key !== 'Enter' && event.key !== ' ') return;
        event.preventDefault();
        setCorpus(corpusBadge.getAttribute('aria-pressed') !== 'true');
      });
      if (switchCorpus) {
        switchCorpus.addEventListener('change', () => syncPressed(switchCorpus.checked));
        if (switchCorpus.checked) syncPressed(true);
      }
    }
  }

  const business = Array.from(shadow.querySelectorAll('.bussdict'));
  const businessBadge = shadow.querySelector('.lm5ppMenu .bussdictegg');
  if (!businessBadge) return;
  if (!business.length) {
    // 原 easteggSetup() 的 else 分支：该词条没有商务词典内容就隐藏入口。
    businessBadge.style.display = 'none';
    return;
  }
  businessBadge.setAttribute('role', 'button');
  businessBadge.setAttribute('tabindex', '0');
  businessBadge.setAttribute('aria-pressed', 'false');
  const syncBusiness = (show) => {
    business.forEach((el) => setVisible(el, show));
    businessBadge.setAttribute('aria-pressed', String(show));
  };
  businessBadge.addEventListener('click', (event) => {
    event.preventDefault();
    event.stopPropagation();
    syncBusiness(businessBadge.getAttribute('aria-pressed') !== 'true');
  });
  businessBadge.addEventListener('keydown', (event) => {
    if (event.key !== 'Enter' && event.key !== ' ') return;
    event.preventDefault();
    syncBusiness(businessBadge.getAttribute('aria-pressed') !== 'true');
  });
}

// 原 senseFilter()：折叠义项时只隐藏样例、跨义项/子义项等正文块，定义和词性仍保留。
const SENSE_FOLD_CONTENT = [
  '.EXAMPLE', '.GramExa', '.ColloExa', '.Crossref', '.F2NBox', '.Thesref',
  '.GramBox', '.Subsense', '.Hint', '.UsageBox', '.Sense', '.ErrorBox',
].join(', ');

export function setupLdoce5Folds(shadow) {
  // Word family：标题初始带 foldsign_fold，.LDOCE_word_family 原内联 display:none。
  shadow.querySelectorAll('.wordfams > .LDOCE5pp_sensefold').forEach((heading) => {
    const content = Array.from(heading.parentElement.children)
      .find((el) => el.classList.contains('LDOCE_word_family'));
    if (!content) return;
    heading.addEventListener('click', (event) => {
      event.preventDefault();
      event.stopPropagation();
      const opening = heading.classList.contains('foldsign_fold');
      heading.classList.toggle('foldsign_fold', !opening);
      content.style.display = opening ? '' : 'none';
    });
  });

  // Sense 编号 +/− 与 LDOCE5pp_sensefold_other（如 in flower）共用该义项的状态。
  shadow.querySelectorAll([
    '.Sense > .LDOCE5pp_sensefold:not(.fixed)',
    '.Sense > .LDOCE5pp_sensefold_other',
  ].join(', ')).forEach((control) => {
    const sense = control.parentElement;
    const sign = Array.from(sense.children)
      .find((el) => el.matches('.LDOCE5pp_sensefold:not(.fixed)'));
    if (!sign) return;
    const contents = Array.from(sense.children).filter((el) =>
      el !== sign && !el.classList.contains('merge_sense') && el.matches(SENSE_FOLD_CONTENT));
    if (!contents.length) return;
    control.addEventListener('click', (event) => {
      event.preventDefault();
      event.stopPropagation();
      const collapse = !sign.classList.contains('foldsign_fold');
      sign.classList.toggle('foldsign_fold', collapse);
      contents.forEach((el) => { el.style.display = collapse ? 'none' : ''; });
    });
  });

  // 短语动词 SpokenSect：原脚本只切换兄弟 .Sense。
  shadow.querySelectorAll('.SpokenSect > .LDOCE5pp_sensefold:not(.fixed)').forEach((sign) => {
    const senses = Array.from(sign.parentElement.children)
      .filter((el) => el.classList.contains('Sense'));
    if (!senses.length) return;
    sign.addEventListener('click', (event) => {
      event.preventDefault();
      event.stopPropagation();
      const collapse = !sign.classList.contains('foldsign_fold');
      sign.classList.toggle('foldsign_fold', collapse);
      senses.forEach((el) => { el.style.display = collapse ? 'none' : ''; });
    });
  });
}
