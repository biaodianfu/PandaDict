import { speakText } from './speech.js';

/**
 * Vocabulary.com Dictionary 白名单内允许调用的运行时方法。
 * 后端把原版 inline onclick 转成 `data-pd-vocab-click`；事件委托只允许调用这里列出的方法。
 * 该白名单是纯数据，可被 Node 直接导入测试（本模块顶层不访问 window/document）。
 */
export const VOCAB_METHODS = Object.freeze(['h', 'o', 'b', 'v', 'l', 'n', 'p', 'c', 'e', 'g', 'x']);

/**
 * 解析 `data-pd-vocab-click` 命令：必须是 `v0r.<白名单方法>(<字面量参数>)`。
 * 返回 null 表示命令不在白名单内或参数不是合法字面量（调用方必须忽略该命令）。
 * 只做字符串解析，不执行任何 JavaScript。
 */
export function parseVocabCommand(command) {
  if (typeof command !== 'string') return null;
  const m = /^v0r\.([a-z]+)\((.*)\)$/.exec(command);
  if (!m || !VOCAB_METHODS.includes(m[1])) return null;
  const args = parseVocabArgs(m[2]);
  return args ? { method: m[1], args } : null;
}

/**
 * Vocabulary.com Dictionary：为单个结果创建独立的 v0r 交互运行时。
 *
 * 后端会把原版 inline onclick 转成 `data-pd-vocab-click`，这里只通过事件委托
 * 调用白名单内的交互方法，不执行任意 JavaScript，也不挂全局 window.v0r。
 * 完全离线：USAGE EXAMPLES 仅整理 MDX 自带的本地例句，按来源筛选并逐条翻页。
 */
export function createVocabRuntime() {
  /** 取当前词条的词头（发音合成兜底用）。 */
  const headwordOf = (el) => {
    const root = el && el.getRootNode ? el.getRootNode() : null;
    const scope = root && root.querySelector ? root : document;
    const h = scope.querySelector('#v5A, .b.t');
    return h ? (h.textContent || '').trim().split(/\s+/)[0] : '';
  };
  const setStatus = (w, text = '') => {
    if (!w || !w.status) return;
    w.status.textContent = text;
  };
  const setEnabled = (el, enabled) => {
    if (!el) return;
    el.classList.toggle('e', !enabled);
    el.classList.toggle('n', enabled);
    el.setAttribute('aria-disabled', String(!enabled));
  };
  const closeSources = (w) => {
    if (!w) return;
    if (w.dd) w.dd.style.display = 'none';
    if (w.all) {
      w.all.style.visibility = 'visible';
      w.all.setAttribute('aria-expanded', 'false');
    }
  };
  const syncControls = (w) => {
    if (!w) return;
    setEnabled(w.prev, w[2] > 1);
    setEnabled(w.next, w[2] < w[4].length);
  };
  const showCached = (w, page) => {
    if (!w || page < 1 || page > w[4].length) return;
    w[2] = page;
    w.container.innerHTML = w[4][page - 1];
    setStatus(w, `${page} / ${w[4].length}`);
    syncControls(w);
  };
  const runtime = {
    /** WORD FAMILY：`+` 展开详情（`.w_`），`/` 收起。 */
    o(c) {
      c.style.display = 'none';
      const n = c.nextElementSibling;
      if (n) n.style.display = 'inline';
    },
    b(c) {
      const p = c.parentNode;
      if (!p) return;
      p.style.display = 'none';
      const prev = p.previousElementSibling;
      if (prev) prev.style.display = 'inline-block';
    },
    /** Syn | Hypo | Hyper 三选一：显示第 n 个 `div.p`，其余隐藏。 */
    h(c, n) {
      const p = c.parentNode;
      if (!p) return;
      Array.prototype.forEach.call(p.children, (el) => { el.style.textDecoration = ''; });
      const box = p.nextElementSibling;
      if (!box) return;
      Array.prototype.forEach.call(box.children, (el, i) => {
        if (i === n) {
          const open = el.style.display !== 'block';
          el.style.display = open ? 'block' : 'none';
          if (open) c.style.textDecoration = 'underline';
        } else {
          el.style.display = 'none';
        }
      });
    },
    /** 词头发音：只使用系统合成朗读，不请求远程资源。 */
    v(c) {
      if (c) speakText(headwordOf(c));
    },
    /** 例句里的音频入口（原版动态插入 <audio controls>）。 */
    l(c, u) {
      if (!c || typeof u !== 'string' || !/^(data:audio\/|blob:)/.test(u)) return;
      c.style.display = 'none';
      const p = c.parentNode;
      if (!p) return;
      const a = document.createElement('audio');
      a.setAttribute('src', u);
      a.setAttribute('controls', 'true');
      a.style.width = '300px';
      a.style.margin = '8px 0';
      if (c.nextSibling) p.insertBefore(a, c.nextSibling); else p.appendChild(a);
      a.play().catch(() => {});
    },
    /**
     * fieldset 长文收起（复刻 j.js 的 x_）：`x(this)` 的 this 是 fieldset 末尾
     * 的 `<img class="i_">` 开关。原版用 `p.childNodes[0]` 的高度 h 与
     * `p.childNodes[2]`（长文容器 div.i_）比较，超过 6h 就限高到 6h 并切
     * 到 i_ 图标；再次点击（已不高于 6h）则恢复 auto 并切到 j_ 图标。
     */
    x(c) {
      const p = c && c.parentElement;
      if (!p) return;
      const head = p.firstElementChild;
      const body = c.previousElementSibling || p.children[2];
      if (!body || body === c) return;
      const h = head ? head.offsetHeight : 0;
      const collapsed = h > 0 && body.offsetHeight > h * 6;
      body.style.height = collapsed ? `${h * 6}px` : 'auto';
      if (collapsed) body.style.overflow = 'hidden';
      c.classList.remove('i_', 'j_');
      c.classList.add(collapsed ? 'i_' : 'j_');
    },
    /**
     * 例句导航状态（沿用原版 j.js 的 Z 数组字段）：
     * w[2]=当前页（从 1 起）、w[4]=当前来源的本地例句页（每页 1 条）、
     * w.choice=当前来源在 w.choices 中的下标。
     * 所有内容均取自 MDX 自带的 `.n + .g.r` 例句，不存在远程请求。
     */
    Z: [],
    /** 打开来源下拉（只列当前词条实际拥有的本地来源）。 */
    e(c, w) {
      if (!w || !w.dd) return;
      if (!w.choices || w.choices.length <= 1) return;
      closeSources(w);
      w.dd.style.display = 'block';
      c.style.visibility = 'hidden';
      c.setAttribute('aria-expanded', 'true');
    },
    /** 选择本地来源：切换为该来源的例句并回到第 1 条。 */
    c(c, d, w) {
      if (!w || !Array.isArray(w.choices) || !w.choices[d]) return;
      const choice = w.choices[d];
      closeSources(w);
      w.choice = d;
      w[4] = choice.pages;
      w.all.textContent = choice.name;
      w.options.forEach((option, i) => option.setAttribute('aria-selected', String(i === d)));
      if (!w[4].length) {
        w[2] = 1;
        w.container.innerHTML = '';
        setStatus(w, '该来源暂无本地例句');
        syncControls(w);
        return;
      }
      showCached(w, 1);
    },
    /** 下一条本地例句。 */
    n(w) {
      if (!w || w[2] >= w[4].length) return;
      showCached(w, w[2] + 1);
    },
    /** 上一条本地例句（原版 v0r.p）。 */
    p(w) {
      if (!w || w[2] <= 1) return;
      showCached(w, w[2] - 1);
    },
    /** 兼容原版方法名；本应用完全离线，不请求远程例句。 */
    g() {},
  };
  return runtime;
}

/**
 * Vocabulary.com Dictionary：补上被剔除的 `j.js` 在 load 时做的初始化。
 *
 * 1. Syn/Hypo/Hyper：v.css `.p{display:none}` 默认收起，点击 `span.y_` 由
 *    `v0r.h()` 切换 —— 与 GD-NG 一致，**不做默认展开**（2026-09-10 教训：
 *    自动展开首组会让整页比 GD-NG 长出一大截，观感差异反而更大）。
 * 2. USAGE EXAMPLES：给每个 `#vUi` 注入本地来源筛选和 Prev/Next 翻页。
 *    原版按钮需要联网取 corpus.vocabulary.com；本应用保持离线，不发起远程请求。
 *    因此将 MDX 自带的本地例句按真实来源分组，每页显示一条，并显示「当前条/总数」。
 */
export function setupVocab(shadow) {
  // 守卫：非 Vocabulary 词条直接返回
  if (!shadow.querySelector('#v5A, #vUi, .b.t')) return null;
  const v = createVocabRuntime();

  // ② WORD FAMILY：`+` 展开后 v.css 只给 `.w_` 解除 display，
  //    这里的 `/` 收起按钮（`span.h`）同样由 v0r.b 处理，无需额外绑定。

  // USAGE EXAMPLES 导航（每个 #vUi 注入一次）
  shadow.querySelectorAll('#vUi').forEach((vui) => {
    if (vui.querySelector('.pd-usage-nav')) return; // 防重复注入
    const container = vui.firstElementChild;
    if (!container) return;
    // 本地例句是交替的 div.n（句子）与 div.g.r（来源/日期），按此分组。
    // 先把原始节点克隆出来，再改 container.innerHTML 做分页，不会丢数据。
    const children = Array.from(container.children);
    const items = [];
    for (let i = 0; i < children.length; i += 1) {
      const sentence = children[i];
      if (!sentence.classList.contains('n')) continue;
      const nodes = [sentence.cloneNode(true)];
      let source = 'Local examples';
      const sourceEl = children[i + 1];
      if (sourceEl && sourceEl.classList.contains('g') && sourceEl.classList.contains('r')) {
        nodes.push(sourceEl.cloneNode(true));
        const raw = (sourceEl.textContent || '').trim();
        // "Washington Post(Jan 02, 2017)" -> "Washington Post"
        source = raw.replace(/\s*\([^()]*\)\s*$/, '').trim() || raw || source;
        i += 1;
      }
      items.push({ source, html: nodes.map((node) => node.outerHTML).join('') });
    }
    if (!items.length && container.innerHTML.trim()) {
      items.push({ source: 'Local examples', html: container.innerHTML });
    }
    if (!items.length) return;
    const sources = Array.from(new Set(items.map((item) => item.source)));
    const choices = [{ name: 'All Sources', pages: items.map((item) => item.html) }].concat(
      sources.map((source) => ({
        name: source,
        pages: items.filter((item) => item.source === source).map((item) => item.html),
      })),
    );
    const w = {
      2: 1, // 当前页
      4: choices[0].pages, // 当前来源的本地例句（每页一条）
      choices,
      choice: 0,
      container,
      dd: null,
      all: null,
      prev: null,
      next: null,
      status: null,
      options: [],
    };

    const all = document.createElement('span');
    all.className = 'p k';
    all.textContent = 'All Sources';
    all.setAttribute('role', 'button');
    all.setAttribute('tabindex', '0');
    all.setAttribute('aria-haspopup', 'listbox');
    all.setAttribute('aria-expanded', 'false');
    all.addEventListener('click', (ev) => {
      ev.stopPropagation();
      v.e(all, w);
    });
    all.addEventListener('keydown', (ev) => {
      if (ev.key !== 'Enter' && ev.key !== ' ') return;
      ev.preventDefault();
      ev.stopPropagation();
      v.e(all, w);
    });

    const dd = document.createElement('div');
    dd.className = 'f';
    dd.setAttribute('role', 'listbox');
    dd.setAttribute('aria-label', '选择例句来源');
    w.choices.forEach((choice, d) => {
        const it = document.createElement('span');
        it.className = 'f';
        it.textContent = choice.name;
        it.title = choice.name;
        it.setAttribute('role', 'option');
        it.setAttribute('aria-selected', String(d === 0));
        it.addEventListener('click', (ev) => {
          ev.stopPropagation();
          v.c(it, d, w);
        });
        dd.appendChild(it);
        w.options.push(it);
      });
    w.dd = dd;
    w.all = all;

    const prev = document.createElement('span');
    prev.className = 'e';
    prev.setAttribute('role', 'button');
    prev.setAttribute('tabindex', '0');
    prev.setAttribute('aria-label', '上一条例句');
    prev.setAttribute('aria-disabled', 'true');
    prev.style.marginLeft = '.4em';
    prev.textContent = '<Prev';
    prev.addEventListener('click', (ev) => {
      ev.stopPropagation();
      v.p(w);
    });

    const next = document.createElement('span');
    next.className = 'n';
    next.setAttribute('role', 'button');
    next.setAttribute('tabindex', '0');
    next.setAttribute('aria-label', '下一条例句');
    next.setAttribute('aria-disabled', 'false');
    next.style.textAlign = 'right';
    next.style.borderLeft = '1px solid gray';
    next.textContent = 'Next>';
    next.addEventListener('click', (ev) => {
      ev.stopPropagation();
      v.n(w);
    });
    for (const [button, method] of [[prev, 'p'], [next, 'n']]) {
      button.addEventListener('keydown', (ev) => {
        if (ev.key !== 'Enter' && ev.key !== ' ') return;
        ev.preventDefault();
        ev.stopPropagation();
        v[method](w);
      });
    }

    const qbox = document.createElement('span');
    qbox.className = 'p q';
    qbox.append(prev, next);

    const status = document.createElement('span');
    status.className = 'pd-usage-status';
    status.setAttribute('role', 'status');
    status.setAttribute('aria-live', 'polite');
    w.prev = prev;
    w.next = next;
    w.status = status;

    // 原版 d() 注入的是三个**兄弟节点**（All Sources 标签 / 下拉 div / Prev|Next 盒），
    // 不能包进同一个定宽容器 —— span.q 自身 8.8em + overflow:hidden 会把内容裁掉。
    all.classList.add('pd-usage-nav');
    vui.insertBefore(all, vui.firstChild);
    vui.insertBefore(dd, all.nextSibling);
    vui.insertBefore(qbox, dd.nextSibling);
    vui.insertBefore(status, qbox.nextSibling);
    // 初始显示第 1 条；只有存在下一条时 Next 才可用，并显示当前位置/总数。
    container.innerHTML = w[4][0];
    w[2] = 1;
    w.prev.classList.remove('n');
    w.prev.classList.add('e');
    w.prev.setAttribute('aria-disabled', 'true');
    const hasNext = w[4].length > 1;
    w.next.classList.toggle('n', hasNext);
    w.next.classList.toggle('e', !hasNext);
    w.next.setAttribute('aria-disabled', String(!hasNext));
    status.textContent = `1 / ${w[4].length}`;
    v.Z.push(w);
  });

  // 点击导航以外区域收起打开的下拉（复刻 j.js 的 document click 监听）
  shadow.addEventListener('click', () => {
    v.Z.forEach((w) => {
      if (w.dd && w.dd.style.display === 'block') {
        w.dd.style.display = 'none';
        w.all.style.visibility = 'visible';
        w.all.setAttribute('aria-expanded', 'false');
      }
    });
  });
  // ③ 原版 j.js 的 d() 在加载时会调用 x_(fieldset 末尾的 img, 0)：长文先收起。
  //    等一拍布局完成后再测高度；短内容只切到 j_ 图标，长内容限高为 6 倍标题高。
  setTimeout(() => {
    shadow.querySelectorAll('fieldset.a > img[data-pd-vocab-click]').forEach((img) => {
      if (!img.isConnected) return;
      const command = parseVocabCommand(img.getAttribute('data-pd-vocab-click') || '');
      if (command && command.method === 'x') v.x(img);
    });
  }, 0);
  return v;
}

/** 解析白名单内的 v0r 命令参数：只接受 this、整数、单/双引号字符串。 */
export function parseVocabArgs(src) {
  if (typeof src !== 'string') return null;
  const out = [];
  let i = 0;
  while (i < src.length) {
    while (i < src.length && /[\s,]/.test(src[i])) i += 1;
    if (i >= src.length) break;
    if (src.startsWith('this', i) && !/[A-Za-z0-9_$]/.test(src[i + 4] || '')) {
      out.push('this'); i += 4; continue;
    }
    const num = /^-?\d+(?:\.\d+)?/.exec(src.slice(i));
    if (num) { out.push(Number(num[0])); i += num[0].length; continue; }
    const quote = src[i];
    if (quote === "'" || quote === '"') {
      i += 1;
      let value = '';
      let closed = false;
      while (i < src.length) {
        const ch = src[i++];
        if (ch === '\\' && i < src.length) { value += src[i++]; continue; }
        if (ch === quote) { closed = true; break; }
        value += ch;
      }
      if (!closed) return null;
      out.push(value); continue;
    }
    return null;
  }
  return out;
}
