/** 渲染 COCA Frequency 词频分布（复刻词典被剔除的 coca.js 行为）。
 *  ① 词性缩写→全称（noun/verb…）；
 *  ② 多词性按词频降序排（对齐 goldendict-ng：高词频词性在前）；
 *  ③ 每个词性行尾追加 `.pos-percent > .pos-percent-block/.pos-percent-text`
 *     横向进度条（width = total ÷ Σtotal × 6em，text = 该词性占比 %）；
 *  ④ 每语域单元格（spoken/fiction/magazine/newspaper/academic）插入
 *     `.title` 与 `.percent > .percent-post` 柱状条（height = freq ÷ total × 3em）；
 *  ⑤ 词性列宽对齐（coca.js 的 maxWidth(".pos")）；
 *  ⑥ `.total`（FREQ）桌面悬停展开对应 `.table`，移出后收起；触屏/点击可固定展开。
 *     COCA 的 `.table` 是 position:relative 文档流表格，显示后自然排在当前词性行
 *     下方；TLD 的 `.table` 是 position:absolute 浮层，要按当前行位置设置 top。
 *     绝对定位浮层会盖住触发区，不能把“指针移入表格”当作保持展开的理由。 */
export function renderCoca(shadow) {
  const POS_FULL = { n: 'noun', v: 'verb', j: 'adj', r: 'adv', c: 'conj', i: 'prep', d: 'determiner', a: 'article', m: 'number', p: 'pronoun', t: 'infinitive', u: 'interjection', x: 'negation', e: 'existential', g: 'genitive' };
  const FIELDS = [
    ['spoken', 'Spoken'], ['fiction', 'Fiction'], ['magazine', 'Magazine'],
    ['newspaper', 'Newspaper'], ['academic', 'Academic'],
  ];
  // iWeb 汇总块只有 POS / RANK / FREQ，没有自己的 .table。完整版 TLD 的
  // 隐藏 COCA 块里有同词性的五列明细；按词性缓存并给 iWeb 行补一份克隆表。
  const detailTables = new Map();
  shadow.querySelectorAll('.coca').forEach((coca) => {
    // ① 收集词性组：<pos><rank><total><table>
    const groups = [];
    coca.querySelectorAll('.pos').forEach((pos) => {
      const rank = pos.nextElementSibling;
      const total = rank && rank.classList.contains('rank') ? rank.nextElementSibling : null;
      const afterTotal = total && total.classList.contains('total') ? total.nextElementSibling : null;
      // iWeb 汇总块没有自己的 .table，后面直接跟下一词性的 .pos；不能把那个 span 当表格。
      const table = afterTotal && afterTotal.classList.contains('table') ? afterTotal : null;
      if (rank && total) groups.push({ pos, rank, total, table });
    });
    // ① 词性缩写 → 全称
    groups.forEach((g) => {
      const full = POS_FULL[g.pos.textContent.trim()];
      if (full) g.pos.textContent = full;
    });
    // ② 多词性按词频降序（高词频在前）
    groups.sort((a, b) =>
      (parseFloat(b.total.textContent) || 0) - (parseFloat(a.total.textContent) || 0)
    );
    // ② 按新顺序重排 DOM（.word 保持在最前）
    groups.forEach((g) => {
      coca.appendChild(g.pos);
      coca.appendChild(g.rank);
      coca.appendChild(g.total);
      if (g.table) coca.appendChild(g.table);
    });
    // ③ 词性行尾横向进度条（仅多词性时显示）
    const sumFreq = groups.reduce((s, g) => s + (parseFloat(g.total.textContent) || 0), 0);
    if (groups.length > 1 && sumFreq > 0) {
      groups.forEach((g) => {
        const pct = (parseFloat(g.total.textContent) || 0) / sumFreq;
        const posPercent = document.createElement('div');
        posPercent.className = 'pos-percent';
        const block = document.createElement('div');
        block.className = 'pos-percent-block';
        block.style.width = (pct * 6) + 'em';
        const text = document.createElement('div');
        text.className = 'pos-percent-text';
        text.textContent = (pct * 100).toFixed(1) + '%';
        posPercent.appendChild(block);
        posPercent.appendChild(text);
        g.total.insertAdjacentElement('afterend', posPercent);
      });
    }
    // ④ 每语域单元格柱状条
    groups.forEach((g) => {
      if (!g.table) return;
      const total = parseFloat(g.total.textContent) || 0;
      FIELDS.forEach(([cls, label]) => {
        const cell = g.table.querySelector('.' + cls);
        if (!cell || cell.querySelector('.title')) return; // 已填充
        const freqEl = cell.querySelector('.freq');
        const freq = freqEl ? parseFloat(freqEl.textContent) || 0 : 0;
        const title = document.createElement('div');
        title.className = 'title';
        title.textContent = label;
        const percent = document.createElement('div');
        percent.className = 'percent';
        const post = document.createElement('div');
        post.className = 'percent-post';
        post.style.height = (total > 0 ? (freq / total) * 3 : 0) + 'em';
        percent.appendChild(post);
        cell.insertBefore(percent, cell.firstChild);
        cell.insertBefore(title, cell.firstChild);
      });
    });
    for (const g of groups) {
      if (g.table) detailTables.set(g.pos.textContent.trim().toLowerCase(), g.table);
    }
    for (const g of groups) {
      if (g.table) continue;
      const source = detailTables.get(g.pos.textContent.trim().toLowerCase());
      if (!source) continue;
      const clone = source.cloneNode(true);
      clone.style.display = 'none';
      clone.style.top = '';
      coca.appendChild(clone);
      g.table = clone;
    }
    // ⑤ 词性列宽对齐（coca.js maxWidth(".pos")）
    let maxW = 0;
    groups.forEach((g) => { g.pos.style.width = ''; });
    groups.forEach((g) => {
      const w = g.pos.getBoundingClientRect().width;
      if (w > maxW) maxW = w;
    });
    if (maxW > 0) groups.forEach((g) => { g.pos.style.width = maxW + 'px'; });
    // ⑥ FREQ：桌面悬停显示细分词频；click 负责触屏固定/收起。
    const tools = groups.filter((g) => g.table).map((g) => {
      const position = getComputedStyle(g.table).position;
      const overlay = position === 'absolute' || position === 'fixed';
      g.table.classList.toggle('pd-coca-overlay', overlay);
      g.table.classList.toggle('pd-coca-flow', !overlay);
      return { ...g, overlay, pinned: false, timer: 0 };
    });
    const hide = (g) => {
      g.table.style.display = 'none';
      g.total.classList.remove('total-active');
    };
    const show = (g) => {
      for (const x of tools) {
        if (x === g) continue;
        x.pinned = false;
        clearTimeout(x.timer);
        hide(x);
      }
      if (g.overlay) {
        // TLD：.coca 是相对定位，表格以绝对定位浮层显示在当前 FREQ 行下方；
        // 沿用原版 fy.js 的语义（原版按行高*序号计算，这里直接量当前行底部）。
        const cocaRect = coca.getBoundingClientRect();
        const totalRect = g.total.getBoundingClientRect();
        const top = Math.max(0, Math.round(totalRect.bottom - cocaRect.top));
        g.table.style.top = `${top}px`;
      } else {
        // COCA：.table 原 CSS 已是 position:relative，显示后在正常文档流中紧跟
        // 当前行；清掉旧 inline top，避免相对偏移把表格推到下一词性上。
        g.table.style.removeProperty('top');
      }
      g.table.style.display = 'block';
      g.total.classList.add('total-active');
    };
    const scheduleHide = (g) => {
      clearTimeout(g.timer);
      g.timer = setTimeout(() => {
        const triggerHovered = g.rank.matches(':hover') || g.total.matches(':hover');
        // TLD 浮层是覆盖式提示，指针离开 FREQ 就可收起，即使此刻落在浮层上；
        // 否则浮层盖住触发区会让 :hover 永久保持，弹出层再也关不掉。
        if (!g.pinned && !triggerHovered && (g.overlay || !g.table.matches(':hover'))) hide(g);
      }, g.overlay ? 80 : 120);
    };
    tools.forEach((g) => {
      // 画面上的 “FREQ” 是 .rank::after 的内容，真正的数值在兄弟元素 .total。
      // 因此 RANK…FREQ 整块和数字都必须能触发/保持提示表。
      for (const trigger of [g.rank, g.total]) {
        // 用 aria-label 而非原生 title：长 title 的浏览器气泡会覆盖刚展开的明细表。
        trigger.setAttribute('aria-label', '查看 Spoken / Fiction / Magazine / Newspaper / Academic 细分词频');
        trigger.style.cursor = 'pointer';
        trigger.addEventListener('mouseenter', () => {
          clearTimeout(g.timer);
          show(g);
        });
        trigger.addEventListener('mouseleave', () => scheduleHide(g));
        trigger.addEventListener('click', () => {
          if (!g.pinned) {
            g.pinned = true;
            show(g);
          } else {
            g.pinned = false;
            hide(g);
          }
        });
      }
      // COCA 流式表格可移入查看/选择；TLD 的绝对定位浮层不承接 hover 保持。
      if (!g.overlay) {
        g.table.addEventListener('mouseenter', () => {
          clearTimeout(g.timer);
          show(g);
        });
        g.table.addEventListener('mouseleave', () => scheduleHide(g));
      }
    });
    // 词头独占一行（顶部），词性行各自换行：依赖词典 CSS 的
    // `.word{float:left;clear:left}` 与 `.pos{float:left;clear:left}`。
    // 不覆盖 clear，否则词头会与首词性挤在同一行（不匹配 goldendict-ng）。
    const word = coca.querySelector('.word');
    if (word) word.style.float = 'left';
  });
}
