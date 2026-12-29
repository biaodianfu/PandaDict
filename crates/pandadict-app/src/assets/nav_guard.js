
(function () {
  'use strict';
  try {
    Object.defineProperty(window, 'open', {
      configurable: false,
      writable: false,
      value: function () { return null; }
    });
  } catch (_e) {}
  function allowed(href) {
    if (!href) return true;
    var raw = String(href).trim();
    if (!raw || raw.charAt(0) === '#') return true;
    // 词典专用的伪 scheme 由前端事件委托处理（不会真的导航），放行。
    if (/^(entry|sound|audio):/i.test(raw)) return true;
    var u;
    try { u = new URL(raw, location.href); } catch (_e) { return false; }
    if (u.origin !== location.origin) return false;
    var p = u.pathname;
    return p === location.pathname || p === '/' || p === '/index.html';
  }
  document.addEventListener('click', function (ev) {
    var t = ev.target;
    var a = t && t.closest ? t.closest('a[href]') : null;
    if (!a) return;
    var target = String(a.getAttribute('target') || '').trim().toLowerCase();
    if (target && target !== '_self') { ev.preventDefault(); return; }
    if (!allowed(a.getAttribute('href') || '')) ev.preventDefault();
  }, true);
  document.addEventListener('submit', function (ev) { ev.preventDefault(); }, true);
})();
