/**
 * Collins COBUILD Overhaul V2.30：Quotations 长模块默认折叠，点击标题展开。
 *
 * 原版 `ccini_showQuotation = 1` 只控制整个模块显示/隐藏，没有折叠按钮。
 * 这里在 `.note.type-quotation` 的标题上加一个可访问的本地折叠开关；
 * 引用正文、作者出处和 TTS 按钮保持原样，展开后可继续正常使用。
 */
export function setupCollinsQuotations(shadow) {
  shadow.querySelectorAll('.note.type-quotation').forEach((note) => {
    const caption = Array.from(note.children)
      .find((el) => el.classList.contains('quotation-caption'));
    const content = Array.from(note.children)
      .find((el) => el.classList.contains('quotation'));
    if (!caption || !content) return;

    note.classList.add('pd-quotation-folded');
    caption.setAttribute('role', 'button');
    caption.setAttribute('tabindex', '0');
    caption.setAttribute('aria-expanded', 'false');
    const toggle = () => {
      const opening = note.classList.contains('pd-quotation-folded');
      note.classList.toggle('pd-quotation-folded', !opening);
      caption.setAttribute('aria-expanded', String(opening));
    };
    caption.addEventListener('click', (event) => {
      if (event.target instanceof Element && event.target.closest('a')) return;
      event.preventDefault();
      event.stopPropagation();
      toggle();
    });
    caption.addEventListener('keydown', (event) => {
      if (event.key !== 'Enter' && event.key !== ' ') return;
      event.preventDefault();
      event.stopPropagation();
      toggle();
    });
  });
}
