/**
 * OALD9（牛津高阶英汉双解词典第9版 精装完美版）：Collocations 词语搭配
 * 原版 oalecd9.js 没有折叠逻辑；这里按 OALD10 的统一体验默认折叠，
 * 点击 Collocations 标签/方块空白处或按 Enter/空格展开、再次点击收起。
 * 折叠只切换自定义 class，原词典 CSS 的内容样式保持不变。
 */
export function setupOald9(shadow) {
  shadow.querySelectorAll('unbox[type="colloc"]').forEach((box) => {
    if (!box.children.length) return;
    box.classList.add('pd-unbox-collapsible', 'pd-unbox-folded');
    box.setAttribute('role', 'button');
    box.setAttribute('aria-expanded', 'false');
    box.setAttribute('aria-label', '展开或收起 Collocations 词语搭配');
    if (!box.hasAttribute('tabindex')) box.setAttribute('tabindex', '0');
    const toggle = () => {
      const opening = box.classList.contains('pd-unbox-folded');
      box.classList.toggle('pd-unbox-folded', !opening);
      box.setAttribute('aria-expanded', String(opening));
    };
    box.addEventListener('click', (event) => {
      if (event.target !== box) return;
      event.preventDefault();
      event.stopPropagation();
      toggle();
    });
    box.addEventListener('keydown', (event) => {
      if (event.target !== box) return;
      if (event.key !== 'Enter' && event.key !== ' ') return;
      event.preventDefault();
      event.stopPropagation();
      toggle();
    });
  });
}
