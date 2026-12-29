/**
 * LDOCE6（朗文当代英语词典第6版）：主词条尾部的 COLLOCATIONS `.collobox`
 * 原词典始终展开（只是内部每个搭配例证由原 toggle 控制）。应用不执行词典脚本，
 * 这里给整个 COLLOCATIONS 模块加默认折叠，点击其蓝色标题栏展开/收起。
 * 顶部 `Collocations` 按钮对应的 `.at-link` 弹出面板不在此处理，仍由原动作控制。
 */
export function setupLdoce6Boxes(shadow) {
  shadow.querySelectorAll('.tail > .collobox').forEach((box) => {
    if (box.classList.contains('pd-collobox-collapsible')) return;
    const headings = Array.from(box.children)
      .filter((el) => el.classList.contains('heading'));
    const head = headings[0];
    if (!head) return;

    box.classList.add('pd-collobox-collapsible', 'pd-collobox-folded');
    head.setAttribute('role', 'button');
    head.setAttribute('tabindex', '0');
    head.setAttribute('aria-expanded', 'false');
    head.setAttribute('aria-label', '展开或收起 COLLOCATIONS');
    head.setAttribute('title', '展开或收起 COLLOCATIONS');
    const setOpen = (open) => {
      box.classList.toggle('pd-collobox-folded', !open);
      head.setAttribute('aria-expanded', String(open));
    };
    const toggle = () => setOpen(box.classList.contains('pd-collobox-folded'));
    headings.forEach((heading) => {
      heading.addEventListener('click', (event) => {
        event.preventDefault();
        event.stopPropagation();
        toggle();
      });
    });
    head.addEventListener('keydown', (event) => {
      if (event.key !== 'Enter' && event.key !== ' ') return;
      event.preventDefault();
      event.stopPropagation();
      toggle();
    });
  });
}
