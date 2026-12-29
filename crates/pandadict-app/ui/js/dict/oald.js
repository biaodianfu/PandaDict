import { findAnchor } from '../utils.js';

/**
 * OALD 2024（精装牛津十）：复刻被流水线剔除的 `oaldpe.js` 交互。
 *
 * 词典 CSS 把折叠块正文默认设为 `display:none`，原版只由
 * `oald10.js` 的 `toggle_active(this)` 切换父级 `.is-active`。应用用
 * `data-pd-dict-action="toggle-active"` + 本地点击处理复刻它，并保留
 * 原词典「Homophones / Collocations / Extra Examples 等默认折叠」的初始状态。
 * ① `.oald`：CSS 只有 `:first-of-type` 显示，多词条并列时其余被隐藏 → 全部加 `.visible`；
 * ② `.collapse .unbox > .box_title`：Extra Examples / Oxford Collocations /
 *    Word Origin / Synonyms… 折叠块，切换 `.is-active`（⊕/⊖ 由 CSS 的
 *    `.unbox.is-active .box_title::before` 控制）；
 * ③ `.idioms` / `.phrasal_verb_links`：习语与短语动词板块，切换 `.expanded`；
 * ④ `.jumplink`：Shadow DOM 内裸锚点 `#id` 不生效 → 手动 scrollIntoView。
 */
export function setupOald(shadow) {
  // 新版 OALDPE 使用单独的导航/折叠实现，避免两套监听器重复切换。
  if (shadow.querySelector('.oaldpe')) return;
  // 守卫：非 OALD 词条直接返回（避免空跑 querySelectorAll）
  if (!shadow.querySelector('oaldpe, .oaldpe, .oald')) return;

  // ① 多词条并列：`.oald{display:none}` + `:first-of-type{display:block}`
  shadow.querySelectorAll('.oald').forEach((el) => el.classList.add('visible'));

  // ①.5 图片放大：词典 CSS 把 .fullsize / .thumb 都设成 display:none，
  // 原版 toggle_enlarger(this) 只有在点击后才让其中一张显示。这里先显示缩略图，
  // 让点击入口可见；点击后的 fullsize/thumb 切换由 data-pd-dict-action 委托处理。
  shadow.querySelectorAll('#ox-enlarge').forEach((box) => {
    const full = box.querySelector('.fullsize');
    const thumb = box.querySelector('.thumb');
    if (full && thumb) {
      full.style.display = 'none';
      thumb.style.display = 'block';
    }
  });

  // ② 折叠块 unbox（Extra Examples / Collocations / Word Origin …）
  shadow.querySelectorAll('.collapse .unbox > .box_title').forEach((title) => {
    const unbox = title.parentElement;
    const content = title.nextElementSibling;
    if (!content) return;
    // 词典标题自带 toggle_active(this) → 已被后端改写为 data-pd-dict-action="toggle-active"。
    // 该动作只切父级 .is-active，正文显隐由词典 CSS 负责。原词典默认没有
    // is-active，因此保持折叠，只需设置可点击指针并避免再绑一个 click 造成双重切换。
    if (title.getAttribute('data-pd-dict-action') === 'toggle-active') {
      title.style.cursor = 'pointer';
      return;
    }
    const setOpen = (open) => {
      content.style.display = open ? 'block' : 'none';
      unbox.classList.toggle('is-active', open);
    };
    setOpen(false); // 原词典默认折叠；点击标题后再展开
    title.style.cursor = 'pointer';
    title.addEventListener('click', (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      setOpen(content.style.display === 'none');
    });
  });

  // ③ 习语 / 短语动词板块（`.idioms .idioms_heading ~ *{display:none}`）
  shadow.querySelectorAll('.idioms, .phrasal_verb_links').forEach((sec) => {
    const heading = sec.classList.contains('idioms')
      ? sec.querySelector(':scope > .idioms_heading')
      : sec.querySelector(':scope > .unbox');
    if (!heading) return;
    const items = Array.from(sec.children).filter((c) => c !== heading);
    if (!items.length) return;
    const setOpen = (open) => {
      items.forEach((el) => { el.style.display = open ? 'block' : 'none'; });
      sec.classList.toggle('expanded', open);
    };
    setOpen(true);
    heading.style.cursor = 'pointer';
    heading.addEventListener('click', (ev) => {
      ev.stopPropagation();
      setOpen(items[0].style.display === 'none');
    });
  });

  // ④ 板块跳转（`.jumplink[name="Idioms"]` → `.idioms#apple_idmgs_1`）
  shadow.querySelectorAll('.jumplink').forEach((jl) => {
    const a = jl.closest('a[href^="#"]');
    const raw = (a && a.getAttribute('href')) || jl.getAttribute('href') || '';
    const id = raw.replace(/^#/, '');
    if (!id) return;
    jl.style.cursor = 'pointer';
    jl.addEventListener('click', (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      const target = findAnchor(shadow, id);
      if (target) target.scrollIntoView({ behavior: 'smooth', block: 'start' });
    });
  });
}
