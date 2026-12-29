/**
 * Longman Active Study Dictionary 5th：ColloBox（COLLOCATIONS）折叠。
 * 原词典只有始终显示的 ColloBox 样式，没有折叠脚本。这里按统一体验
 * 默认折叠，点击 heading 或按 Enter/空格展开，再次操作收起。
 */
export function setupLasd5(shadow) {
  shadow.querySelectorAll('collobox').forEach((box) => {
    const heading = Array.from(box.children).find((el) => el.classList.contains('heading'));
    if (!heading) return;
    box.classList.add('pd-collobox-collapsible', 'pd-collobox-folded');
    heading.setAttribute('role', 'button');
    heading.setAttribute('aria-expanded', 'false');
    if (!heading.hasAttribute('tabindex')) heading.setAttribute('tabindex', '0');
    const toggle = () => {
      const opening = box.classList.contains('pd-collobox-folded');
      box.classList.toggle('pd-collobox-folded', !opening);
      heading.setAttribute('aria-expanded', String(opening));
    };
    heading.addEventListener('click', (event) => {
      event.preventDefault();
      event.stopPropagation();
      toggle();
    });
    heading.addEventListener('keydown', (event) => {
      if (event.key !== 'Enter' && event.key !== ' ') return;
      event.preventDefault();
      event.stopPropagation();
      toggle();
    });
  });
}
