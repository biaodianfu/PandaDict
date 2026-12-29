/**
 * 剑桥高阶英语词典 第4版（英汉双解）：补充折叠交互。
 *
 * 原 cambridge4.js 只给 `.extraexamps .more_example_title` 绑定点击，示例默认
 * 展开；原脚本没有为 `.idioms` / `.phrasal_verbs` 提供折叠逻辑。这里按统一的
 * 阅读体验让三类区块默认折叠、点击标题展开，并保留 More examples 按钮。
 */

function bindFold(heading, items) {
  if (!heading || !items.length) return;
  let open = false;
  const sync = () => {
    heading.setAttribute('aria-expanded', String(open));
    heading.style.cursor = 'pointer';
    items.forEach((item) => {
      item.style.display = open ? '' : 'none';
      item.classList.toggle('active', open);
    });
  };
  sync();
  heading.addEventListener('click', (event) => {
    if (event.target instanceof Element && event.target.closest('a')) return;
    event.preventDefault();
    open = !open;
    sync();
  });
}

/**
 * CALD3 / 剑桥第3版旧式词条：`See pictures` 后直接跟两张 500×500 的原图。
 * 原数据没有缩略图逻辑（无链接、无 onclick、无 CSS/JS）。这里把连续的图片
 * 收进一个小缩略图栏，点击缩略图仍由通用 image-preview.js 打开大图。
 */
function setupCambridge4Pictures(shadow) {
  if (typeof shadow.querySelector === 'function' && shadow.querySelector('.pd-cam4-pictures')) return;
  const label = Array.from(shadow.querySelectorAll('font'))
    .find((el) => el.textContent.trim().toLowerCase() === 'see pictures');
  if (!label) return;

  // 原数据形如：See pictures <img><br>, <img><br><br><span>SMART ...
  // 只收集紧邻的图片与空白/逗号/换行分隔，遇到后续正文就停止。
  const range = [];
  let node = label.nextSibling;
  while (node) {
    if (node.nodeType === 1 && node.tagName === 'IMG') {
      range.push(node);
    } else if (node.nodeType === 1 && node.tagName === 'BR') {
      range.push(node);
    } else if (node.nodeType === 3 && /^[\s,，、;；]*$/.test(node.nodeValue)) {
      range.push(node);
    } else {
      break;
    }
    node = node.nextSibling;
  }
  const pictures = range.filter((n) => n.nodeType === 1 && n.tagName === 'IMG');
  if (!pictures.length) return;

  const gallery = document.createElement('div');
  gallery.className = 'pd-cam4-pictures';
  label.classList.add('pd-cam4-see-pictures');
  label.parentNode.insertBefore(gallery, label.nextSibling);
  range.forEach((n) => {
    if (n.nodeType === 1 && n.tagName === 'IMG') {
      n.classList.add('pd-cam4-picture');
      n.setAttribute('title', '点击查看大图');
      n.setAttribute('aria-label', '查看大图');
      gallery.appendChild(n);
    } else {
      // 去掉原始图片之间单独成行的逗号和换行，缩略图由 flex 间距排列。
      n.remove();
    }
  });
}

export function setupCambridge4(shadow) {
  shadow.querySelectorAll('.extraexamps').forEach((box) => {
    const heading = Array.from(box.children).find((el) => el.classList.contains('more_example_title'));
    const examples = Array.from(box.children).filter((el) => el.classList.contains('en_example'));
    bindFold(heading, examples);
  });
  shadow.querySelectorAll('.idioms, .phrasal_verbs').forEach((box) => {
    const heading = Array.from(box.children).find((el) => el.tagName === 'H3');
    const items = Array.from(box.children).filter((el) => el !== heading);
    bindFold(heading, items);
  });
  setupCambridge4Pictures(shadow);
}
