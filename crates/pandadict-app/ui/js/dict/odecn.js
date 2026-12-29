/**
 * 新牛津英汉双解大词典（ODECN）：WFL 词频条。
 *
 * 原词条用 `<ri>` 承载 WFL / RANK / FREQ，紧邻的 `<dp>` 是默认隐藏的语域分布明细。
 * 原内联 onclick 原本负责 `ri → 显示 nextSibling(dp)`、`dp → 隐藏自身`；
 * 这里用等价的固定 DOM 事件恢复，不执行词典脚本。
 */
export function setupOdecn(shadow) {
  shadow.querySelectorAll('.ODECN ranks').forEach((ranks) => {
    ranks.querySelectorAll('ri').forEach((ri) => {
      const detail = ri.nextElementSibling;
      if (!detail || detail.tagName !== 'DP') return;
      if (ri.dataset.pdOdecnBound === '1') return;
      ri.dataset.pdOdecnBound = '1';
      detail.style.display = 'none';
      ri.setAttribute('role', 'button');
      ri.setAttribute('tabindex', '0');
      ri.setAttribute('aria-expanded', 'false');
      ri.setAttribute('title', '点击查看词频分布明细');
      detail.setAttribute('title', '点击收起词频分布明细');
      const show = () => {
        detail.style.display = 'table';
        ri.setAttribute('aria-expanded', 'true');
      };
      const hide = () => {
        detail.style.display = 'none';
        ri.setAttribute('aria-expanded', 'false');
      };
      ri.addEventListener('click', (event) => {
        event.preventDefault();
        event.stopPropagation();
        show();
      });
      ri.addEventListener('keydown', (event) => {
        if (event.key !== 'Enter' && event.key !== ' ') return;
        event.preventDefault();
        event.stopPropagation();
        show();
      });
      detail.addEventListener('click', (event) => {
        event.preventDefault();
        event.stopPropagation();
        hide();
      });
    });
  });
}
