import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const TESTS_DIR = path.dirname(fileURLToPath(import.meta.url));
const CRATE_DIR = path.resolve(TESTS_DIR, '..');
const UI_DIR = path.join(CRATE_DIR, 'ui');
const JS_DIR = path.join(UI_DIR, 'js');
const MAIN_PATH = path.join(UI_DIR, 'main.js');

// Git for Windows runners may check out CRLF. Static assertions look for exact
// source snippets, including newlines, so normalize line endings on read.
const read = (file) => fs.readFileSync(file, 'utf8').replace(/\r\n?/g, '\n');
const rel = (file) => path.relative(CRATE_DIR, file).split(path.sep).join('/');

function listJsFiles(dir) {
  const files = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) files.push(...listJsFiles(full));
    else if (entry.name.endsWith('.js')) files.push(full);
  }
  return files.sort();
}

const JS_FILES = [MAIN_PATH, ...listJsFiles(JS_DIR)];

/** 去掉 JS 注释（保留字符串/模板/正则字面量内容），供静态规则扫描。 */
function stripComments(source) {
  let out = '';
  let mode = 'code';
  let quote = '';
  for (let i = 0; i < source.length; i += 1) {
    const ch = source[i];
    const next = source[i + 1];
    if (mode === 'code') {
      if (ch === '/' && next === '/') { mode = 'line'; i += 1; continue; }
      if (ch === '/' && next === '*') { mode = 'block'; i += 1; continue; }
      if (ch === "'" || ch === '"' || ch === '`') { mode = 'string'; quote = ch; out += ch; continue; }
      out += ch;
      continue;
    }
    if (mode === 'line') {
      if (ch === '\n') { out += '\n'; mode = 'code'; }
      continue;
    }
    if (mode === 'block') {
      if (ch === '*' && next === '/') { mode = 'code'; i += 1; continue; }
      if (ch === '\n') out += '\n';
      continue;
    }
    // string / template literal
    if (ch === '\\') {
      out += ch;
      if (i + 1 < source.length) { out += source[i + 1]; i += 1; }
      continue;
    }
    if (ch === quote) mode = 'code';
    out += ch;
  }
  return out;
}

const CODE = new Map(JS_FILES.map((file) => [file, stripComments(read(file))]));

const IMPORT_RE = /\bimport\s+(?:[^'";]*?\s+from\s+)?['"]([^'"]+)['"]/g;

function buildGraph() {
  const graph = new Map();
  for (const file of JS_FILES) {
    const deps = [];
    for (const match of CODE.get(file).matchAll(IMPORT_RE)) {
      const specifier = match[1];
      assert.ok(
        specifier.startsWith('./') || specifier.startsWith('../'),
        `${rel(file)} 导入了非相对模块 "${specifier}"（禁止外部/运行时依赖）`,
      );
      const target = path.resolve(path.dirname(file), specifier);
      assert.ok(target.startsWith(UI_DIR + path.sep), `${rel(file)} 的导入越出 ui/: ${specifier}`);
      assert.ok(
        fs.existsSync(target) && fs.statSync(target).isFile(),
        `${rel(file)} 的导入目标不存在: ${specifier}`,
      );
      deps.push(target);
    }
    graph.set(file, deps);
  }
  return graph;
}

const EVENT_HANDLER_NAME =
  'on(?:abort|animationend|animationstart|blur|change|click|contextmenu|dblclick|error|focus|input|' +
  'keydown|keypress|keyup|load|mousedown|mouseenter|mouseleave|mousemove|mouseout|mouseover|mouseup|' +
  'reset|resize|scroll|select|submit|toggle|wheel)';
const INLINE_HANDLER_RE = new RegExp(`\\s${EVENT_HANDLER_NAME}\\s*=`, 'i');

test('main.js：入口足够薄且不超过 180 行', () => {
  const source = read(MAIN_PATH).replace(/\r\n/g, '\n').replace(/\n$/, '');
  const lineCount = source.split('\n').length;
  assert.ok(lineCount <= 180, `main.js 现有 ${lineCount} 行，应 <= 180`);

  const code = CODE.get(MAIN_PATH);
  assert.ok(!code.includes('innerHTML'), 'main.js 不应再包含内联 HTML/业务渲染');
  assert.ok(
    !/\b(?:attachDictInteractions|renderTrendChart|renderCoca|setupOald|hideTofuGlyphs|setupVocab|parseVocabArgs|parseVocabCommand)\b/.test(code),
    '词典业务逻辑不应回到 main.js',
  );
  const listeners = [...code.matchAll(/\.addEventListener\s*\(\s*['"]([^'"]+)['"]/g)].map((m) => m[1]);
  assert.deepEqual(listeners, ['click'], '入口只应保留导航切换的 click 监听，其余控件事件由各模块绑定');
  assert.ok(code.includes('.nav-btn'), '入口负责导航切换');
  assert.ok(code.includes("'settings'"), '导航切到设置页时刷新词典列表');
  assert.ok(code.includes("from './js/search.js'"));
  assert.ok(code.includes("from './js/window.js'"));
  assert.ok(code.includes("from './js/settings.js'"));
});

test('index.html：只加载 main.js 一个模块入口，无内联脚本/内联事件处理器', () => {
  const html = read(path.join(UI_DIR, 'index.html'));
  const scripts = [...html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script\s*>/gi)];
  assert.equal(scripts.length, 1, 'index.html 应只有一个 <script> 标签');
  const attrs = scripts[0][1];
  assert.match(attrs, /\btype\s*=\s*["']module["']/);
  assert.match(attrs, /\bsrc\s*=\s*["']\.?\/?main\.js["']/);
  assert.equal(scripts[0][2].trim(), '', '不应有内联脚本正文');

  for (const tag of html.matchAll(/<[a-z][^>]*>/gi)) {
    assert.doesNotMatch(tag[0], INLINE_HANDLER_RE, `HTML 标签不应含内联事件处理器: ${tag[0].slice(0, 100)}`);
  }
  assert.doesNotMatch(html, /\b(?:href|src)\s*=\s*["']\s*javascript:/i);
});

test("CSP：tauri.conf.json 仍为 script-src 'self'，未放开内联/远程脚本", () => {
  const conf = JSON.parse(read(path.join(CRATE_DIR, 'tauri.conf.json')));
  const csp = conf.app?.security?.csp;
  assert.equal(typeof csp, 'string', 'CSP 必须是字符串');
  const directives = csp.split(';').map((s) => s.trim()).filter(Boolean);
  assert.ok(directives.includes("script-src 'self'"), `script-src 被改动: ${csp}`);
  const scriptSrc = directives.find((d) => d.startsWith('script-src ')) || '';
  assert.doesNotMatch(scriptSrc, /unsafe-inline|unsafe-eval|https?:|data:|blob:/);
  assert.equal(conf.build?.frontendDist, 'ui');
});

test('ES Module 依赖：全部为本地相对导入、目标存在，且不使用动态 import', () => {
  const graph = buildGraph();
  for (const file of JS_FILES) {
    assert.ok(graph.has(file));
    assert.ok((graph.get(file) || []).length > 0 || file !== MAIN_PATH, 'main.js 应导入拆分后的模块');
    assert.doesNotMatch(CODE.get(file), /\bimport\s*\(/, `${rel(file)} 不应使用动态 import`);
  }
});

test('ES Module 依赖：模块图没有循环依赖', () => {
  const graph = buildGraph();
  const state = new Map();
  const trail = [];
  const visit = (file) => {
    const st = state.get(file);
    if (st === 'done') return;
    if (st === 'visiting') {
      const cycle = [...trail.slice(trail.indexOf(file)), file].map(rel).join(' -> ');
      assert.fail(`检测到循环依赖：${cycle}`);
    }
    state.set(file, 'visiting');
    trail.push(file);
    for (const dep of graph.get(file) || []) visit(dep);
    trail.pop();
    state.set(file, 'done');
  };
  for (const file of JS_FILES) visit(file);
});

test('ES Module 依赖：所有 ui/js 模块都能从 main.js 到达（没有孤立模块）', () => {
  const graph = buildGraph();
  const reachable = new Set();
  const queue = [MAIN_PATH];
  while (queue.length) {
    const file = queue.pop();
    if (reachable.has(file)) continue;
    reachable.add(file);
    for (const dep of graph.get(file) || []) queue.push(dep);
  }
  for (const file of JS_FILES) {
    assert.ok(reachable.has(file), `模块未被 main.js 引用: ${rel(file)}`);
  }
  assert.ok(JS_FILES.length >= 14, '拆分后的模块数量异常');
});

test('安全静态检查：无内联事件处理器、无远程脚本/JSONP、无全局 window.v0r', () => {
  for (const file of JS_FILES) {
    const raw = read(file);
    const code = CODE.get(file);
    const name = rel(file);
    assert.doesNotMatch(code, INLINE_HANDLER_RE, `${name} 不应出现内联事件处理器`);
    assert.doesNotMatch(code, /<script\b/i, `${name} 不应拼接 script 标签`);
    assert.doesNotMatch(code, /jsonp/i, `${name} 不应使用 JSONP`);
    assert.doesNotMatch(code, /\b(?:window|globalThis|self)\s*\.\s*v0r\b/, `${name} 不应挂载全局 window.v0r`);
    assert.doesNotMatch(code, /\bcreateElement\s*\(\s*['"`]script['"`]\s*\)/, `${name} 不应动态创建 script`);
    assert.doesNotMatch(raw, /\beval\s*\(/, `${name} 不应使用 eval`);
    assert.doesNotMatch(raw, /\bnew\s+Function\s*\(/, `${name} 不应使用 new Function`);
    assert.doesNotMatch(raw, /\bfetch\s*\(/, `${name} 不应发起 fetch / JSONP 类远程请求`);
    assert.doesNotMatch(raw, /\b(?:XMLHttpRequest|WebSocket|EventSource)\b/, `${name} 不应发起远程连接`);
    assert.doesNotMatch(raw, /\bsendBeacon\b/, `${name} 不应调用 sendBeacon`);
    assert.doesNotMatch(raw, /document\.write\s*\(/, `${name} 不应使用 document.write`);
    assert.doesNotMatch(raw, /\bwindow\.open\s*\(/, `${name} 不应调用 window.open`);
    assert.doesNotMatch(raw, /\bsetAttribute\s*\(\s*['"`]on[a-z]+['"`]/i, `${name} 不应 setAttribute 内联事件`);
  }
});

test('行为保持：Rust invoke 命令名与词典事件委托属性保持不变', () => {
  const allCode = [...CODE.values()].join('\n');
  const commands = [
    'list_dicts', 'lookup', 'suggest', 'sound_data', 'get_dict_root', 'get_demo_query',
    'list_roots', 'add_root', 'remove_root', 'rescan_dicts', 'is_scanning',
    'set_dict_enabled', 'reorder_dicts',
    'plugin:dialog|open',
    'plugin:window|minimize', 'plugin:window|close', 'plugin:window|maximize',
    'plugin:window|unmaximize', 'plugin:window|is_maximized',
  ];
  for (const cmd of commands) {
    assert.ok(allCode.includes(`'${cmd}'`), `缺少 invoke 命令名: ${cmd}`);
  }
  for (const token of [
    'data-pd-vocab-click', 'data-pd-pronounce', 'data-pd-dict-action', 'data-dict-index',
    'entry://', 'sound://', 'audio://', 'tts_button', '.trendChart', '.coca',
  ]) {
    assert.ok(allCode.includes(token), `缺少既有行为标记: ${token}`);
  }
  const interactions = CODE.get(path.join(JS_DIR, 'dict', 'interactions.js'));
  assert.ok(interactions.includes('parseVocabCommand('), '白名单解析应走 vocab.js 的 parseVocabCommand');
  assert.ok(interactions.includes('parseDictAction('), '固定交互应走 actions.js 的 parseDictAction');
  assert.ok(!interactions.includes("'h', 'o', 'b'"), 'VOCAB_METHODS 应只在 vocab.js 定义一份');
  assert.ok(interactions.includes('data-pd-pronounce'));
  assert.ok(interactions.includes('data-pd-vocab-click'));
  assert.ok(interactions.includes('data-pd-dict-action'));
});

test('package.json：private / type module / test 脚本正确，且没有任何 npm 依赖', () => {
  const pkg = JSON.parse(read(path.join(CRATE_DIR, 'package.json')));
  assert.equal(pkg.private, true);
  assert.equal(pkg.type, 'module');
  assert.equal(pkg.scripts?.test, 'node --test tests-js/*.test.mjs');
  for (const field of ['dependencies', 'devDependencies', 'peerDependencies', 'optionalDependencies']) {
    assert.equal(pkg[field], undefined, `不应声明 ${field}`);
  }
});

test('搜索框焦点：只保留外层圆角焦点环，输入框不叠加原生直角外框', () => {
  const css = read(path.join(UI_DIR, 'styles.css'));
  const inputRule = css.match(/#search-input:focus-visible\s*\{([^}]*)\}/);
  assert.ok(inputRule, '缺少 #search-input:focus-visible 规则');
  assert.match(inputRule[1], /outline\s*:\s*none/);
  const barRule = css.match(/\.search-bar:focus-within\s*\{([^}]*)\}/);
  assert.ok(barRule, '缺少 .search-bar:focus-within 规则');
  assert.match(barRule[1], /border-radius|border-color/);
});

test('词典链接兜底色不得覆盖词性色块等词典自带的 link 颜色', () => {
  const overrides = read(path.join(
    CRATE_DIR, 'src', 'render', 'assets', 'dictionary-overrides.css',
  ));
  assert.match(overrides, /:where\(a\[href\^="entry:\/\/"\]\)\s*\{/);
  assert.match(overrides, /:where\(a\[href\^="entry:\/\/"\]:hover\)\s*\{/);
  assert.doesNotMatch(overrides, /(^|\n)a\[href\^="entry:\/\/"\]\s*\{/);
  assert.doesNotMatch(overrides, /(^|\n)a\[href\^="entry:\/\/"\]:hover\s*\{/);
});

test('Collins 例句：整条 li（含 + 伪元素）可切换中文，喇叭不留原始 padding', () => {
  const interactions = CODE.get(path.join(JS_DIR, 'dict', 'interactions.js'));
  assert.ok(interactions.includes('li.addEventListener(\'click\''), '点击区域必须是 li，而不是仅 p');
  assert.ok(interactions.includes("li.classList.toggle('show_cn')"));
  const overrides = read(path.join(
    CRATE_DIR, 'src', 'render', 'assets', 'dictionary-overrides.css',
  ));
  assert.match(overrides, /\.collins_en_cn\.example li\.show_cn p\.collins-cn\{display:block;\}/);
  const ttsRule = overrides.match(/\.tts_button:before\{([^}]*)\}/);
  assert.ok(ttsRule);
  assert.match(ttsRule[1], /padding:0!important/);
  assert.match(ttsRule[1], /margin:0!important/);
  assert.match(ttsRule[1], /vertical-align:middle!important/);
});

test('OALD10：Homophones 等词典折叠块默认折叠，点击标题后展开', () => {
  const oald = CODE.get(path.join(JS_DIR, 'dict', 'oald.js'));
  assert.ok(oald.includes("title.getAttribute('data-pd-dict-action') === 'toggle-active'"));
  assert.ok(oald.includes('setOpen(false)'), '没有原 action 的兜底折叠块也应默认折叠');
  assert.ok(!oald.includes("unbox.classList.add('is-active')"), '不能预先把折叠块设为展开');
  assert.ok(oald.includes('title.style.cursor = \'pointer\''));
});

test('TLD FREQ：悬停显示细分词频、移入表格保持显示，并沿用原 CSS 流式定位', () => {
  const coca = CODE.get(path.join(JS_DIR, 'dict', 'coca.js'));
  assert.ok(coca.includes('for (const trigger of [g.rank, g.total])'));
  assert.ok(coca.includes("trigger.addEventListener('mouseenter'"));
  assert.ok(coca.includes("g.table.addEventListener('mouseenter'"));
  assert.ok(coca.includes("trigger.addEventListener('mouseleave'"));
  assert.ok(coca.includes("g.table.addEventListener('mouseleave'"));
  assert.ok(coca.includes('scheduleHide(g)'));
  assert.ok(coca.includes("g.table.style.removeProperty('top')"));
  assert.ok(coca.includes("position === 'absolute' || position === 'fixed'"));
  assert.ok(coca.includes("g.table.classList.toggle('pd-coca-overlay', overlay)"));
  assert.ok(coca.includes("g.table.classList.toggle('pd-coca-flow', !overlay)"));
  assert.ok(coca.includes('g.table.style.top = `${top}px`'));
  assert.ok(coca.includes('(g.overlay || !g.table.matches(\':hover\'))'));
  assert.ok(coca.includes('if (!g.overlay) {'));
  assert.ok(coca.includes("trigger.setAttribute('aria-label'"));
  assert.ok(!coca.includes('trigger.title ='));
  const css = read(path.join(CRATE_DIR, 'src', 'render', 'assets', 'dictionary-overrides.css'));
  assert.ok(css.includes('.coca > .table.pd-coca-flow{top:0!important;}'));
  assert.ok(coca.includes("g.rank.matches(':hover')"));
  assert.ok(coca.includes("g.total.matches(':hover')"));
  assert.ok(coca.includes('g.pinned'));
  assert.ok(coca.includes('const detailTables = new Map()'));
  assert.ok(coca.includes("afterTotal.classList.contains('table')"));
  assert.ok(coca.includes('const clone = source.cloneNode(true)'));
  assert.ok(coca.includes('g.table = clone'));
});

test('CDEPE：橙色折叠块（American Dictionary / Examples / Collocations）也使用原始默认折叠', () => {
  const cdepe = CODE.get(path.join(JS_DIR, 'dict', 'cdepe.js'));
  assert.ok(cdepe.includes('.dataset div.cpexamps .cpexamps-head'));
  assert.ok(cdepe.includes('div#dataset-example .c_h'));
  assert.ok(cdepe.includes('div.link .di-head'));
  assert.ok(cdepe.includes('.forEach(bindCollapse)'));
});

test('插图预览覆盖 CDEPE、剑桥、LDOCE5/6、Collins、MALDPE 和 OALDPE，且不抢占已有 action', () => {
  const preview = CODE.get(path.join(JS_DIR, 'dict', 'image-preview.js'));
  for (const selector of [
    '.ldoce-show-image[src]', ".dimg'", 'img.illustration', '.imgholder > img',
    '.word-image-small', '.entryimg', '#ox-enlarge:not([data-pd-dict-action])',
  ]) assert.ok(preview.includes(selector), selector);
  assert.ok(preview.includes("target.closest('.pd-zoomable, [data-pd-dict-action]')"));
  assert.ok(preview.includes("img.closest('[data-pd-dict-action], .pd-zoomable, .pd-image-overlay')"));
  assert.ok(preview.includes('naturalWidth < 120 || img.naturalHeight < 80'));
  assert.ok(preview.includes("overlay.className = 'pd-image-overlay'"));
  const interactions = CODE.get(path.join(JS_DIR, 'dict', 'interactions.js'));
  assert.ok(interactions.includes('setupImagePreview(shadow)'));
  assert.ok(!interactions.includes('setupLdoceImagePreview'));
});

test('剑桥第3版：See pictures 的常驻大图收进缩略图栏，点击仍由通用预览放大', () => {
  const module = CODE.get(path.join(JS_DIR, 'dict', 'cambridge4.js'));
  assert.ok(module.includes("el.textContent.trim().toLowerCase() === 'see pictures'"));
  assert.ok(module.includes("gallery.className = 'pd-cam4-pictures'"));
  assert.ok(module.includes("n.classList.add('pd-cam4-picture')"));
  assert.ok(module.includes("n.setAttribute('title', '点击查看大图')"));
  assert.ok(module.includes('setupCambridge4Pictures(shadow)'));
  const css = read(path.join(CRATE_DIR, 'src', 'render', 'assets', 'dictionary-overrides.css'));
  assert.ok(css.includes('.pd-cam4-pictures{display:flex;flex-wrap:wrap'));
  assert.ok(css.includes('.pd-cam4-picture{display:block!important;width:140px!important;height:140px!important'));
  assert.ok(css.includes('cursor:zoom-in!important'));
});

test('Collins Overhaul：Quotations 默认折叠开关已接入交互主流程', () => {
  const interactions = CODE.get(path.join(JS_DIR, 'dict', 'interactions.js'));
  assert.ok(interactions.includes("import { setupCollinsQuotations } from './collins-quotations.js'"));
  assert.ok(interactions.includes('setupCollinsQuotations(shadow)'));
  const module = CODE.get(path.join(JS_DIR, 'dict', 'collins-quotations.js'));
  assert.ok(module.includes("note.classList.add('pd-quotation-folded')"));
  assert.ok(module.includes("caption.setAttribute('aria-expanded', 'false')"));
});

test('ODE Living：例句/同义词按钮交互与 ode3img 插图入口已接入', () => {
  const interactions = CODE.get(path.join(JS_DIR, 'dict', 'interactions.js'));
  assert.ok(interactions.includes("import { setupOdeLiving } from './ode-living.js'"));
  assert.ok(interactions.includes('setupOdeLiving(shadow)'));
  const preview = CODE.get(path.join(JS_DIR, 'dict', 'image-preview.js'));
  assert.ok(preview.includes("'img.ode3img'"));
  const ode = CODE.get(path.join(JS_DIR, 'dict', 'ode-living.js'));
  assert.ok(ode.includes('setOpen(!isOpen())'));
  assert.ok(ode.includes("from './ode-living-assets.js'"));
  assert.ok(ode.includes('appendSvg(container, us ? ODE_LIVING_LOGO_US : ODE_LIVING_LOGO)'));
  assert.ok(ode.includes('appendSvg(el, ODE_LIVING_FREQUENCY)'));
  assert.ok(ode.includes('appendSvg(el, ODE_LIVING_SPEAKER)'));
  assert.ok(!ode.includes('pd-empty-logo'));
  const assets = CODE.get(path.join(JS_DIR, 'dict', 'ode-living-assets.js'));
  assert.ok(assets.includes('id=\\"logo_OELD\\"'));
  assert.ok(assets.includes('class=\\"svgFreq\\"'));
  assert.ok(assets.includes('class=\\"svgspeaker\\"'));
});

test('Chambers 11：主要义项保持展开，只默认折叠省略号后的派生词条', () => {
  const interactions = CODE.get(path.join(JS_DIR, 'dict', 'interactions.js'));
  assert.ok(interactions.includes("import { setupChambers } from './chambers.js'"));
  assert.ok(interactions.includes('setupChambers(shadow)'));
  const chambers = CODE.get(path.join(JS_DIR, 'dict', 'chambers.js'));
  assert.ok(chambers.includes("marker.classList.add('pd-chambers-more-toggle')"));
  assert.ok(chambers.includes("marker.setAttribute('aria-expanded', 'false')"));
  assert.ok(chambers.includes('body.appendChild(n)'));
  assert.ok(!chambers.includes('pd-chambers-pos'));
  assert.ok(chambers.includes("node.matches('style, link, script')"));
  const css = read(path.join(CRATE_DIR, 'src', 'render', 'assets', 'dictionary-overrides.css'));
  assert.ok(css.includes('font.pd-chambers-more-toggle{display:inline-block'));
  assert.ok(css.includes("font.pd-chambers-more-toggle::after{content:' ▸'"));
});

test('新牛津英汉双解：WFL 排名/频率控件已接入，明细可展开收起', () => {
  const interactions = CODE.get(path.join(JS_DIR, 'dict', 'interactions.js'));
  assert.ok(interactions.includes("import { setupOdecn } from './odecn.js'"));
  assert.ok(interactions.includes('setupOdecn(shadow)'));
  const module = CODE.get(path.join(JS_DIR, 'dict', 'odecn.js'));
  assert.ok(module.includes("shadow.querySelectorAll('.ODECN ranks')"));
  assert.ok(module.includes("detail.style.display = 'table'"));
  assert.ok(module.includes("ri.setAttribute('aria-expanded', 'false')"));
});

test('AHD 英汉双解：默认仅英文，点击英文或 trans 按钮显示中文', () => {
  const interactions = CODE.get(path.join(JS_DIR, 'dict', 'interactions.js'));
  assert.ok(interactions.includes("import { setupAhdBilingual } from './ahd-bilingual.js'"));
  assert.ok(interactions.includes('setupAhdBilingual(shadow)'));
  const module = CODE.get(path.join(JS_DIR, 'dict', 'ahd-bilingual.js'));
  assert.ok(module.includes("shadow.querySelectorAll('.ahd3e_chn')"));
  assert.ok(module.includes("chinese.forEach((el) => setShown(el, false))"));
  assert.ok(module.includes('button.classList.toggle(\'active\', open)'));
});

test('21世纪英汉汉英：旧式 font 配色映射为现代排版语义，不误伤普通词典', () => {
  const interactions = CODE.get(path.join(JS_DIR, 'dict', 'interactions.js'));
  assert.ok(interactions.includes("import { setupCentury21 } from './century21.js'"));
  assert.ok(interactions.includes('setupCentury21(shadow)'));
  const module = CODE.get(path.join(JS_DIR, 'dict', 'century21.js'));
  assert.ok(module.includes("'#FF0000': 'pd-21c-headword'"));
  assert.ok(module.includes("'#9933FF': 'pd-21c-example'"));
  assert.ok(module.includes('shadow.host.classList.add(\'pd-century21\')'));
  const css = read(path.join(CRATE_DIR, 'src', 'render', 'assets', 'dictionary-overrides.css'));
  assert.ok(css.includes(':host(.pd-century21) font.pd-21c-headword{'));
  assert.ok(css.includes(':host(.pd-century21) font.pd-21c-pos{'));
  assert.ok(css.includes(':host(.pd-century21) font.pd-21c-example{'));
});

test('Thesaurus.com：顶部词性 em 与释义 strong 之间补上可见间距', () => {
  const css = read(path.join(CRATE_DIR, 'src', 'render', 'assets', 'dictionary-overrides.css'));
  assert.ok(css.includes('.thes #tabbed-nav > ul > li > a > em{margin-right:.38em;}'));
});

test('Thesaurus / 新世纪汉英 / 麦克米伦：本地复刻脚本交互并统一接入', () => {
  const interactions = CODE.get(path.join(JS_DIR, 'dict', 'interactions.js'));
  for (const [importLine, call] of [
    ["import { setupThesaurus } from './thesaurus.js'", 'setupThesaurus(shadow)'],
    ["import { setupXsjhy } from './xsjhy.js'", 'setupXsjhy(shadow)'],
    ["import { setupMacmillan } from './macmillan.js'", 'setupMacmillan(shadow)'],
  ]) {
    assert.ok(interactions.includes(importLine), `缺少导入: ${importLine}`);
    assert.ok(interactions.includes(call), `主流程未调用: ${call}`);
  }

  const thesaurus = CODE.get(path.join(JS_DIR, 'dict', 'thesaurus.js'));
  assert.ok(thesaurus.includes(".thes > #tabbed-nav.tabbed-nav"));
  assert.ok(thesaurus.includes("'z-tabs-nav', 'z-tabs-desktop'"));
  assert.ok(thesaurus.includes("'z-container'"));
  assert.ok(thesaurus.includes("panel.classList.toggle('z-active'"));
  assert.ok(thesaurus.includes('activate(0);'));
  assert.doesNotMatch(thesaurus, /jQuery|\.zozoTabs\b|thes\.js/);

  const xsjhy = CODE.get(path.join(JS_DIR, 'dict', 'xsjhy.js'));
  assert.ok(xsjhy.includes('fontSize: 16,'));
  assert.ok(xsjhy.includes('tabHide: true,'));
  assert.ok(xsjhy.includes('transition: true,'));
  assert.ok(xsjhy.includes('mode: 2,'));
  assert.ok(xsjhy.includes("subsenseindicator: '❀'"));
  assert.ok(xsjhy.includes("root.classList.toggle('mode2'"));
  assert.ok(xsjhy.includes("setAttribute('indicator'"));
  assert.ok(xsjhy.includes("snhide"));
  assert.ok(xsjhy.includes("container.querySelector('.cizu_container')"));
  assert.doesNotMatch(xsjhy, /indexedDB|idbKeyval/);

  const macmillan = CODE.get(path.join(JS_DIR, 'dict', 'macmillan.js'));
  assert.ok(macmillan.includes('span.DEFINITION,span.SAMEAS'));
  assert.ok(macmillan.includes('span.CN-TRANS'));
  assert.ok(macmillan.includes('li.append(document.createTextNode'));
  assert.doesNotMatch(macmillan, /innerHTML|\.html\(/);
});

test('FreeDictionary-Idioms：章节内容统一缩进，例句圆点留在正文左侧悬挂槽内', () => {
  const css = read(path.join(CRATE_DIR, 'src', 'render', 'assets', 'dictionary-overrides.css'));
  assert.ok(css.includes('#Definition .ds-list{margin-left:1em;letter-spacing:.65px;}'));
  assert.ok(css.includes('#MainTxt #Definition > section{padding-left:1em;}'));
  assert.ok(css.includes('#MainTxt #Definition > section > h2{margin-left:-.833333em;}'));
  assert.ok(css.includes('#MainTxt #Definition > section .ds-list,'));
  assert.ok(css.includes('#MainTxt #Definition > section .ds-single{margin-left:0;letter-spacing:.65px;}'));
  assert.ok(css.includes('#MainTxt #Definition > section .illustration::before{'));
  assert.ok(css.includes('width:1.5em;'));
  assert.ok(css.includes('margin-left:-1.5em;'));
});

test('LDOCE6：尾部 COLLOCATIONS 模块默认折叠，点击标题展开收起', () => {
  const interactions = CODE.get(path.join(JS_DIR, 'dict', 'interactions.js'));
  assert.ok(interactions.includes("import { setupLdoce6Boxes } from './ldoce6.js'"));
  assert.ok(interactions.includes('setupLdoce6Boxes(shadow)'));
  const ldoce6 = CODE.get(path.join(JS_DIR, 'dict', 'ldoce6.js'));
  assert.ok(ldoce6.includes("shadow.querySelectorAll('.tail > .collobox')"));
  assert.ok(ldoce6.includes("box.classList.add('pd-collobox-collapsible', 'pd-collobox-folded')"));
  assert.ok(ldoce6.includes("head.setAttribute('aria-expanded', 'false')"));
  assert.ok(ldoce6.includes('event.stopPropagation()'));
  const css = read(path.join(CRATE_DIR, 'src', 'render', 'assets', 'dictionary-overrides.css'));
  assert.ok(css.includes('.collobox.pd-collobox-collapsible.pd-collobox-folded>:not(.heading){display:none!important;}'));
  assert.ok(css.includes(".collobox.pd-collobox-collapsible>.heading:first-child::before{content:'▸ '"));
});

test('发音失败兜底：词头音频缺失仍用词头兜底，例句音频改用整句兜底', () => {
  const interactions = CODE.get(path.join(JS_DIR, 'dict', 'interactions.js'));
  assert.ok(interactions.includes('function pronunciationFallback(shadow)'));
  assert.ok(interactions.includes("replace(/[·•‧]/g, '')"));
  assert.ok(interactions.includes('if (fallbackText && speakText(fallbackText))'));
  assert.ok(interactions.includes('fallback();'));
  assert.ok(interactions.includes('playSound(index, href, fallbackText);'));
  assert.ok(interactions.includes("playSound(index, a.getAttribute('href'), pronunciationFallback(shadow))"));
});

test('OALDPE 例句音频：失败时朗读整句而不是词头，在线占位按钮走本地句子朗读', () => {
  const interactions = CODE.get(path.join(JS_DIR, 'dict', 'interactions.js'));
  assert.ok(interactions.includes('function isExampleAudioAnchor(anchor)'));
  assert.ok(interactions.includes('function exampleSpeechText(anchor)'));
  assert.ok(interactions.includes("anchor.closest('example-audio, example-audio-ai')"));
  assert.ok(interactions.includes("clone.querySelectorAll('xt, chn, .unxt, .cf, .cn_txt')"));
  assert.ok(interactions.includes("const fallbackText = isExampleAudioAnchor(a)"));
  assert.ok(interactions.includes('? exampleSpeechText(a)'));
  assert.ok(interactions.includes(': pronunciationFallback(shadow)'));
  assert.ok(interactions.includes("if (a.closest('example-audio-ai'))"));
  assert.ok(interactions.includes('} else if (sentence) {'));
  assert.ok(interactions.includes('speakText(sentence);'));
});

test('插图预览使用透明背景并隔离词典 img 样式，不压暗整页、不触发图片选取', () => {
  const css = read(path.join(CRATE_DIR, 'src', 'render', 'assets', 'dictionary-overrides.css'));
  assert.match(css, /\.pd-image-overlay\{[^}]*background:transparent/);
  const imgRule = css.match(/\.pd-image-overlay img\{[^}]*\}/)?.[0] || '';
  assert.ok(imgRule.includes('pointer-events:none!important'));
  assert.ok(imgRule.includes('-webkit-user-drag:none!important'));
  assert.ok(imgRule.includes('user-select:none!important'));
  assert.ok(imgRule.includes('margin:0!important'));
});

test('同一部词典的多条记录归入一张卡片并显示真实命中条数', () => {
  const search = CODE.get(path.join(JS_DIR, 'search.js'));
  assert.ok(search.includes('groupLookupHitsByDictionary(hits)'));
  assert.ok(search.includes('命中 ${group.hits.length} 条'));
  assert.ok(!search.includes('命中 1 条'), '命中数不能继续写死');
  assert.ok(search.includes('group.hits.map(({ flatIndex })'));
  assert.ok(search.includes('data-idx="${flatIndex}"'));
  const css = read(path.join(UI_DIR, 'styles.css'));
  assert.ok(css.includes('.hit-body .dict-scope + .dict-scope {'));
});

test('字体优先级：只保留软件默认字体兜底，不再强制覆盖词典自带字体', () => {
  const css = read(path.join(CRATE_DIR, 'src', 'render', 'assets', 'dictionary-overrides.css'));
  assert.ok(css.includes('font-family:var(--pd-font-sans);'));
  assert.ok(!css.includes(':host(.pd-modern-type)'));
  assert.ok(!css.includes(':host(.pd-native-typography)'));
  assert.ok(!css.includes('font-family:var(--pd-font-reading)'));
  assert.ok(!css.includes('font-family:var(--pd-font-display)'));
  assert.ok(!css.includes('font-family:var(--pd-font-pron)'));
  assert.ok(!css.includes('font-family:Tahoma'));
  assert.ok(css.includes('.phon,.phon-gb,.phon-us,.pron,.type_uk,.type_us{font-weight:450;letter-spacing:.01em;}'));
  const typography = CODE.get(path.join(JS_DIR, 'dict', 'typography.js'));
  assert.ok(typography.includes('dictionaryRootFontFamily(shadow)'));
  assert.ok(typography.includes("setProperty('font-family', rootFont)"));
  assert.ok(!typography.includes("classList.add('pd-modern-type')"));
});

test('LDOCE5++：初始化清理 switchcross 背景动画，且保留隐藏义项的 display', () => {
  const ldoce5 = CODE.get(path.join(JS_DIR, 'dict', 'ldoce5.js'));
  assert.ok(ldoce5.includes('export function clearLdoce5SwitchAnimation(shadow)'));
  assert.ok(ldoce5.includes("shadow.querySelectorAll('.Sense.Subentry')"));
  assert.ok(ldoce5.includes("removeProperty('-webkit-animation')"));
  assert.ok(ldoce5.includes('/switchcross/i.test(animation)'));
  assert.ok(ldoce5.includes('clearLdoce5SwitchAnimation(shadow);'));
});

test('Collins Overhaul：释义中文默认隐藏，中按钮点击后显示再点隐藏', () => {
  const interactions = CODE.get(path.join(JS_DIR, 'dict', 'interactions.js'));
  assert.ok(interactions.includes("block.classList.add('pd-def-cn-off');"));
  assert.ok(interactions.includes("String(!hidden)"));
  assert.ok(interactions.includes("hidden ? '显示中文释义' : '隐藏中文释义'"));
  assert.ok(interactions.includes("block.classList.toggle('pd-def-cn-off');"));
  const css = read(path.join(CRATE_DIR, 'src', 'render', 'assets', 'dictionary-overrides.css'));
  assert.ok(css.includes('.collins_en_cn.pd-def-cn-off .def_cn:not(.cn_before){display:none!important;}'));
  assert.ok(css.includes('.collins_en_cn .def_cn:not(.cn_before),.note .def_cn:not(.cn_before){display:inline;}'));
  assert.ok(css.includes('.pd-def-cn-toggle[aria-pressed="false"]{opacity:.55;}'));
});

test('OALD10 V3 Verb Forms：展开时恢复两列表格，词形与英/美音标同行', () => {
  const css = read(path.join(CRATE_DIR, 'src', 'render', 'assets', 'dictionary-overrides.css'));
  assert.ok(css.includes('#entryContent.oald .is-active table.verb_forms_table{display:table;width:auto;border-collapse:collapse;border-spacing:0;}'));
  assert.ok(css.includes('#entryContent.oald .is-active table.verb_forms_table tr.verb_form{display:table-row;margin:0;}'));
  assert.ok(css.includes('#entryContent.oald .is-active table.verb_forms_table tr.verb_form td.verb_form,'));
  assert.ok(css.includes('td.verb_phons{display:table-cell;vertical-align:top;}'));
  assert.ok(css.includes('.verb_phons .phons_br,\n#entryContent.oald .is-active table.verb_forms_table .verb_phons .phons_n_am{display:inline-block;vertical-align:middle;margin:0 0 0 .35em;}'));
  assert.ok(!css.includes('\n#entryContent.oald table.verb_forms_table{display:table'));
});

test('内部链接：拆分词头/锚点、处理同页锚点，并在结果渲染后定位来源词典', () => {
  const utils = CODE.get(path.join(JS_DIR, 'utils.js'));
  assert.ok(utils.includes('export function splitEntryTarget'));
  assert.ok(utils.includes('export function entryLinkFallbackWords'));

  const interactions = CODE.get(path.join(JS_DIR, 'dict', 'interactions.js'));
  assert.ok(interactions.includes('splitEntryTarget(href.slice(8))'));
  assert.ok(interactions.includes("onEntrySearch(word, { anchor: hasAnchor ? anchor : '', hasAnchor, dictIndex: index })"));
  assert.ok(interactions.includes("if (href.startsWith('#'))"));
  assert.ok(interactions.includes('scrollToShadowAnchor(safeDecode(href.slice(1)))'));
  assert.ok(interactions.includes("node.tagName.toUpperCase() === 'XHTML:A'"));
  assert.ok(interactions.includes("host.closest('.hit-body') || host.closest('.hit')"));
  assert.ok(interactions.includes("group.querySelectorAll('.dict-scope')"));

  const search = CODE.get(path.join(JS_DIR, 'search.js'));
  assert.ok(search.includes('entryLinkFallbackWords'));
  assert.ok(search.includes('navigation.fromLink'));
  assert.ok(search.includes('lastRenderedWord = resolvedWord'));
  assert.ok(search.includes('if (navigation.hasAnchor) navigateToRenderedTarget(navigation)'));
  assert.ok(search.includes('preferred.concat(hosts.filter((host) => !preferred.includes(host)))'));

  const sanitize = read(path.join(CRATE_DIR, 'src', 'sanitize.rs'));
  assert.ok(sanitize.includes('prefix.eq_ignore_ascii_case("entry://")'));
  assert.ok(sanitize.includes("matches!(b, b'-' | b'.' | b'_' | b'~' | b'#')"));
});
