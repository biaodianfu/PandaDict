/**
 * Chambers Dictionary 11th（钱伯斯英语词典）：旧式扁平 HTML。
 * 主词条的词性/义项保持原样全部展开；只把 `• • •` 省略号之后的派生词条
 * （flowerage / flowered / ...）包成可折叠区域，默认收起，点击省略号展开。
 */
export function setupChambers(shadow) {
  if (shadow.querySelector('.pd-chambers-more-toggle')) return;
  const marker = Array.from(shadow.querySelectorAll('font[color="lightgray"]'))
    .find((el) => el.textContent.includes('•'));
  if (!marker) return;

  const nodes = [];
  let node = marker.nextSibling;
  while (node) {
    // 应用在词条末尾追加的 <style> 不属于派生词正文，不能卷进隐藏容器。
    if (node.nodeType === 1 && node.matches('style, link, script')) break;
    const next = node.nextSibling;
    nodes.push(node);
    node = next;
  }
  if (!nodes.length) return;

  const body = document.createElement('div');
  body.className = 'pd-chambers-more';
  marker.parentNode.insertBefore(body, marker.nextSibling);
  nodes.forEach((n) => body.appendChild(n));

  marker.classList.add('pd-chambers-more-toggle');
  marker.setAttribute('role', 'button');
  marker.setAttribute('aria-expanded', 'false');
  marker.setAttribute('aria-label', '展开或收起派生词条');
  marker.setAttribute('title', '展开或收起派生词条');
  if (!marker.hasAttribute('tabindex')) marker.setAttribute('tabindex', '0');
  const setOpen = (open) => {
    body.style.display = open ? 'block' : 'none';
    marker.setAttribute('aria-expanded', String(open));
    marker.classList.toggle('pd-chambers-open', open);
  };
  const toggle = () => setOpen(!marker.classList.contains('pd-chambers-open'));
  setOpen(false);
  marker.addEventListener('click', (event) => {
    event.preventDefault();
    event.stopPropagation();
    toggle();
  });
  marker.addEventListener('keydown', (event) => {
    if (event.key !== 'Enter' && event.key !== ' ') return;
    event.preventDefault();
    event.stopPropagation();
    toggle();
  });
}
