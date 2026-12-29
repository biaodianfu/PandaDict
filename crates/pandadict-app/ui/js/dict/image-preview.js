/**
 * 词条插图预览：点击词典插图弹出大图，点击遮罩或按 Esc 关闭。
 *
 * 不同词典的放大方式各不相同：
 * - LDOCE5++：.ldoce-show-image[src]（原 showImage）
 * - CDEPE：.dimg 点击展开
 * - Cambridge5：img.illustration（原内联 HongYang_toggleImg）
 * - LDOCE6：.imgholder > img（原 toggleImg）
 * - Collins Overhaul：img.word-image-small（原 #image-show 弹层）
 * - MALDPE / 韦氏：img.entryimg
 * - OALDPE：没有 data-pd action 的 #ox-enlarge（原 imageZoomEvent）
 * - ODE Living：img.ode3img（原 base64 配图由渲染层提升为 src）
 * 其余未标注 action 的较大正文插图用 naturalWidth/naturalHeight 兜底。
 * 已有 data-pd-dict-action 的 OALD10/OALD9 原图片内联切换继续由 actions.js 处理，不重复绑定。
 */

export function isPreviewSource(src) {
  return typeof src === 'string' && /^(?:data:image\/|blob:)/i.test(src.trim());
}

function imageSource(img) {
  if (!img) return '';
  return (img.getAttribute('src') || img.currentSrc || '').trim();
}

function previewSource(target) {
  if (!target) return '';
  if (target.matches('.ldoce-show-image[src]')) {
    return (target.getAttribute('src') || imageSource(target.querySelector('img[src]'))).trim();
  }
  if (target.matches('img')) {
    const box = target.closest('#ox-enlarge');
    if (box) {
      const full = box.querySelector('img.fullsize');
      if (imageSource(full)) return imageSource(full);
    }
    return imageSource(target);
  }
  if (target.matches('#ox-enlarge')) {
    return imageSource(target.querySelector('img.fullsize'))
      || imageSource(target.querySelector('img.thumb'))
      || imageSource(target.querySelector('img'));
  }
  if (target.matches('.dimg')) {
    return imageSource(target.querySelector('.dimg_i')) || imageSource(target.querySelector('img'));
  }
  if (target.matches('.imgholder')) {
    return imageSource(target.querySelector('img'));
  }
  const own = target.getAttribute('src');
  if (own) return own.trim();
  const preferred = ['.fullsize', '.dimg_i', '.illustration', '.word-image-small', '.entryimg', 'img'];
  for (const selector of preferred) {
    const src = imageSource(target.querySelector(selector));
    if (src) return src;
  }
  return '';
}

export function setupImagePreview(shadow) {
  const closeOverlay = () => {
    const overlay = shadow.querySelector('.pd-image-overlay');
    if (overlay) overlay.remove();
  };
  const openOverlay = (src) => {
    closeOverlay();
    const overlay = document.createElement('div');
    overlay.className = 'pd-image-overlay';
    overlay.setAttribute('role', 'dialog');
    overlay.setAttribute('aria-label', '图片预览');
    const img = document.createElement('img');
    img.src = src;
    img.alt = '';
    overlay.appendChild(img);
    overlay.addEventListener('click', (event) => {
      event.preventDefault();
      event.stopPropagation();
      closeOverlay();
    });
    shadow.appendChild(overlay);
  };
  const togglePreview = (src) => {
    if (!isPreviewSource(src)) return false;
    if (shadow.querySelector('.pd-image-overlay')) {
      closeOverlay();
      return true;
    }
    openOverlay(src);
    return true;
  };

  shadow.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') closeOverlay();
  });

  const specific = [
    '.ldoce-show-image[src]',
    '.dimg',
    'img.illustration',
    '.imgholder > img',
    '.word-image-small',
    '.entryimg',
    'img.ode3img',
    '#ox-enlarge:not([data-pd-dict-action])',
    'img[role="button"]:not([data-pd-dict-action])',
  ].join(', ');
  shadow.querySelectorAll(specific).forEach((target) => {
    if (target.closest('.pd-zoomable, [data-pd-dict-action]')) return;
    const src = previewSource(target);
    if (!isPreviewSource(src)) return;
    target.classList.add('pd-zoomable');
    if (target.tagName !== 'A') {
      if (!target.hasAttribute('role')) target.setAttribute('role', 'button');
      if (!target.hasAttribute('tabindex')) target.setAttribute('tabindex', '0');
    }
    if (!target.hasAttribute('aria-label')) target.setAttribute('aria-label', '放大查看图片');
    target.addEventListener('click', (event) => {
      event.preventDefault();
      event.stopPropagation();
      togglePreview(previewSource(target));
    });
    if (target.tagName !== 'A') {
      target.addEventListener('keydown', (event) => {
        if (event.key !== 'Enter' && event.key !== ' ') return;
        event.preventDefault();
        event.stopPropagation();
        togglePreview(previewSource(target));
      });
    }
  });

  // 兜底：词典把插图直接作为正文中的普通 <img> 时，图片已加载且足够大才处理；
  // 发音按钮/小图标因为位于链接内或 naturalWidth 很小，不会变成可放大图片。
  shadow.querySelectorAll('img[src]').forEach((img) => {
    if (img.closest('[data-pd-dict-action], .pd-zoomable, .pd-image-overlay')) return;
    if (img.closest('a[href^="sound://"], a[href^="entry://"]')) return;
    img.addEventListener('click', (event) => {
      if (img.naturalWidth < 120 || img.naturalHeight < 80) return;
      if (!togglePreview(imageSource(img))) return;
      event.preventDefault();
      event.stopPropagation();
    });
  });
}
