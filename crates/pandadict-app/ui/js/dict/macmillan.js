/**
 * Macmillan mbe.js 的本地安全替代。
 *
 * 原脚本只做一件事：在多词条菜单（#menu）中，若菜单项没有短中文提示，
 * 就从对应释义的 DEFINITION / SAMEAS 中取 CN-TRANS，截短后插入
 * `<span class="CN-TRANS">`。普通单词释义没有 #menu 时不会改变内容。
 */

export function shortenMacmillanChinese(text) {
  let cn = String(text || '');
  if (!cn) return '';
  let index = -1;
  while ((index = Math.max(cn.lastIndexOf(';'), cn.lastIndexOf('；'))) > -1 && cn.length > 12) {
    cn = cn.substring(0, index);
  }
  if (cn.length > 12) cn = cn.replace(/[(（][^)）]*[)）]/g, '');
  return cn;
}

export function setupMacmillan(shadow) {
  const menu = [];
  const explain = [];
  for (const li of shadow.querySelectorAll('ol:not(.SUB-SENSES) li:not(.noNumberElement)')) {
    const parent = li.parentElement;
    if (!parent || parent.getAttribute('class') === 'SUB-SENSES') continue;
    const grandparent = parent.parentElement;
    if (grandparent && grandparent.id === 'menu') menu.push(li);
    else if (explain.length + 1 <= menu.length) explain.push(li);
  }
  if (!menu.length) return 0;
  let added = 0;
  menu.forEach((li, index) => {
    if (li.querySelector('span.CN-TRANS')) return;
    const source = explain[index]
      && explain[index].querySelector('span.DEFINITION,span.SAMEAS');
    if (!source || !source.querySelector('span.CN-TRANS')) return;
    const cn = shortenMacmillanChinese(
      Array.from(source.querySelectorAll('span.CN-TRANS'))
        .map((item) => item.textContent || '')
        .join(''),
    );
    if (!cn) return;
    const span = document.createElement('span');
    span.className = 'CN-TRANS';
    span.textContent = cn;
    li.append(document.createTextNode(' '), span);
    added += 1;
  });
  return added;
}
