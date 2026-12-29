import { invoke } from '../api.js';
import { findAnchor, safeDecode, splitEntryTarget } from '../utils.js';
import { renderCoca } from './coca.js';
import { setupOald } from './oald.js';
import { setupOald9 } from './oald9.js';
import { setupLasd5 } from './lasd5.js';
import { setupChambers } from './chambers.js';
import { setupOaldpe } from './oaldpe.js';
import { setupMaldpe } from './maldpe.js';
import { setupLdoce5Boxes } from './ldoce5.js';
import { setupLdoce6Boxes } from './ldoce6.js';
import { hideTofuGlyphs } from './tofu.js';
import { renderTrendChart } from './trend.js';
import { setupTld } from './tld.js';
import { setupThesaurus } from './thesaurus.js';
import { setupXsjhy } from './xsjhy.js';
import { setupMacmillan } from './macmillan.js';
import { setupCdepe } from './cdepe.js';
import { setupCambridge4 } from './cambridge4.js';
import { setupImagePreview } from './image-preview.js';
import { setupOdeLiving } from './ode-living.js';
import { setupOdecn } from './odecn.js';
import { setupAhdBilingual } from './ahd-bilingual.js';
import { setupCentury21 } from './century21.js';
import { setupCollinsQuotations } from './collins-quotations.js';
import { normalizeDictionaryTypography } from './typography.js';
import { parseVocabCommand, setupVocab } from './vocab.js';
import { isElementHidden, parseDictAction, runDictAction } from './actions.js';
import { speakText } from './speech.js';

// ────────────────────────────────────────────────────────────
// 词条交互：发音播放 / 例句显隐中文 / 模块折叠 / 相关词跳转
// 词典自带的 <script> 在流水线中被剔除（避免注入任意脚本），
// 这里用轻量 JS 复刻柯林斯等词典的常见交互（对齐 goldendict-ng 使用体验）
// ────────────────────────────────────────────────────────────

/** 从词典当前词头提取可朗读的文本（AHD 等旧词典的词头可能带 · 分隔符）。 */
function pronunciationFallback(shadow) {
  const selectors = [
    'HEADER b.pd-word', '.headword', '.hw', '.word_key', '.b.t', '.word-head',
  ];
  for (const selector of selectors) {
    const el = shadow.querySelector(selector);
    const text = el ? el.textContent.replace(/[·•‧]/g, '').replace(/\s+/g, ' ').trim() : '';
    if (text) return text;
  }
  return '';
}

/** 判断一个发音链接是否属于例句，而不是词头发音。 */
function isExampleAudioAnchor(anchor) {
  if (!anchor) return false;
  if (anchor.closest('example-audio, example-audio-ai')) return true;
  const item = anchor.closest('li');
  return !!(item && item.querySelector('.exText') && anchor.closest('.examples'));
}

/**
 * 从例句块提取适合本地 TTS 的英文文本：去掉中文、搭配标签和括号注释；
 * 用 " or " 连接斜杠备选，避免把 speaking/uttering 读成 “slash”。
 */
function exampleSpeechText(anchor) {
  if (!anchor) return '';
  const item = anchor.closest('li');
  const audioBox = anchor.closest('example-audio, example-audio-ai');
  let box = item ? item.querySelector('.exText') : null;
  if (!box && audioBox) {
    const previous = audioBox.previousElementSibling;
    if (previous && previous.classList && previous.classList.contains('exText')) box = previous;
  }
  if (!box) return '';
  const clone = box.cloneNode(true);
  clone.querySelectorAll('xt, chn, .unxt, .cf, .cn_txt').forEach((el) => el.remove());
  let text = String(clone.textContent || '')
    .replace(/\u200B/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
  if (!text) return '';
  text = text
    .replace(/\([^)]*\)/g, ' ')
    .replace(/\s*\/\s*/g, ' or ')
    .replace(/\b(?:or\s+){2,}or\b/gi, 'or')
    .replace(/\s+/g, ' ')
    .replace(/\s+,/g, ',')
    .trim();
  return text;
}

/**
 * 播放第 index 部词典里 key 指向的声音（懒加载，点击时为有效用户手势）。
 * 词典包缺少录音（如 AHD4 的 MDD 只有图片）或不支持该音频时，用系统 TTS
 * 朗读词头兜底，而不是静默失败。
 */
export async function playSound(index, ref, fallbackText = '') {
  if (!ref) return;
  const fallback = () => {
    if (fallbackText && speakText(fallbackText)) {
      console.warn('词典音频不可用，已回退到系统朗读：', fallbackText);
      return true;
    }
    return false;
  };
  try {
    const url = await invoke('sound_data', { index, key: ref });
    const audio = new Audio(url);
    audio.play().catch((e) => {
      console.error('发音播放失败:', e);
      fallback();
    });
  } catch (e) {
    console.error('sound_data 失败:', e);
    fallback();
  }
}

/**
 * 给一个词典结果的 Shadow DOM 挂接交互：
 * 1. 例句块：第二个 <p>（中文翻译）打标并默认隐藏，点击例句/标题切换；
 * 2. 所有 addon 模块（语法/搭配/Trends…）：点击标题切换 `.folded`（折叠/展开）；
 * 3. `entry://xxx` 相关词链接：拦截点击 → 转查该词；`entry://词#锚点` 查询后
 *    定位锚点，`entry://#锚点` 与普通 `#锚点` 在当前词条内滚动；
 * 4. `sound://` 链接、喇叭图标：点击播放发音；例句 `tts_button` 无音频引用时
 *    用 speechSynthesis 朗读该例句英文（绝不回退成播放单词音）。
 * @param {{ onEntrySearch?: (word: string) => void }} [options] 词条跳转回调（search.js 注入，避免循环依赖）
 */
export function attachDictInteractions(shadow, index, { onEntrySearch } = {}) {
  // 先按浏览器计算出的真实字体保护图标，再统一正文与标题字体。
  normalizeDictionaryTypography(shadow);
  // COCA Frequency 等：语域分布柱状图 + 点击展开（复刻 coca.js）
  renderCoca(shadow);
  // The Little Dict：恢复 p.css 默认隐藏、由 fy.js 点亮的发音来源图标行
  setupTld(shadow);
  // Thesaurus.com：恢复 thes.js 的标签页初始化与原配置默认可见性。
  setupThesaurus(shadow);
  // 新世纪汉英大词典：读音上下文切换、折叠、字号/过渡等阅读设置。
  setupXsjhy(shadow);
  // 麦克米伦：多词条菜单的短中文提示（mbe.js）。
  setupMacmillan(shadow);
  // CDEPE：显示被原 CSS 隐藏的根节点，并恢复导航栏、折叠块与中文开关
  setupCdepe(shadow);
  // 剑桥高阶英语词典第4版：More examples / Idiom(s) / Phrasal verbs 折叠。
  setupCambridge4(shadow);
  // OALD 2024：折叠块 / 习语板块 / 词条框架（复刻 oaldpe.js）
  setupOaldpe(shadow);
  // 韦氏高阶 MALDPE：原 CSS 默认隐藏整部词典，由 maldpe.js 显示并生成导航。
  setupMaldpe(shadow);
  setupOald(shadow);
  // OALD9：Collocations 词语搭配默认折叠，点击标题展开。
  setupOald9(shadow);
  // LASD5：ColloBox（COLLOCATIONS）默认折叠，点击词语搭配标题展开。
  setupLasd5(shadow);
  // Chambers 11：主要义项保持展开，`• • •` 后的派生词条默认折叠。
  setupChambers(shadow);
  // Vocabulary.com：Syn/Hypo/Hyper 切换 + 发音 + WORD FAMILY（复刻 j.js）
  const vocabRuntime = setupVocab(shadow);
  // 以下为词典特有、但只通过严格白名单 data-pd-* / class 切换的交互。
  setupCollinsDefCn(shadow);
  setupLongman5Switches(shadow);
  setupLdoce5Boxes(shadow);
  // LDOCE6：尾部 COLLOCATIONS 模块默认折叠，顶部 Collocations 弹层保持原交互。
  setupLdoce6Boxes(shadow);
  setupOald8Chinese(shadow);
  setupImagePreview(shadow);
  // ODE Living：Example sentences / Synonyms 展开、空 logo 占位清理。
  setupOdeLiving(shadow);
  // 新牛津英汉双解：恢复 WFL 排名/频率的展开、收起交互。
  setupOdecn(shadow);
  // American Heritage 英汉双解：默认仅英文，点击英文或 trans 按钮显示对应中文。
  setupAhdBilingual(shadow);
  // 21世纪英汉汉英：识别旧式 <font color> 的语义并应用专用排版。
  setupCentury21(shadow);
  // 字典字体加载是异步的，等一拍（元素已渲染触发字体解码）再判缺字形
  setTimeout(() => hideTofuGlyphs(shadow), 400);

  // AHD 4th 等旧式 HTML：`<HEADER>` 未闭合、词头是其中的第一个 <b>，
  // 但多同形异义词条（bear¹/bear²）开头是罗马数字 `<b>I.</b>`/`<b>II.</b>`，
  // 不能简单 `hd.querySelector('b')` 取第一个 —— 否则 `I.` 会被当成 1.7em
  // 大词头加绿下划线，真正的词头却没样式（实测 bear 词条典型异常）。
  // 规则：紧跟 `<sup>` 或 `<a href="sound://">` 的 `<b>` 才是词头；
  // 文本匹配 I./II./III./IV./V./.../X. 的当作同形异义板块标记（.pd-homograph）。
  const ROMAN = /^(I|II|III|IV|V|VI|VII|VIII|IX|X)\.$/;
  const hd = shadow.querySelector('HEADER');
  if (hd) {
    const bs = Array.from(hd.querySelectorAll('b'));
    const isHeadword = (b) => {
      let n = b.nextElementSibling;
      if (n && n.tagName === 'SUP') n = n.nextElementSibling;
      return !!n && n.tagName === 'A' && (n.getAttribute('href') || '').startsWith('sound://');
    };
    let heads = bs.filter(isHeadword);
    // 兜底：极少数条目无 sound:// 链接时，按"非罗马数字的首个 <b>"认领
    if (!heads.length) heads = bs.filter((b) => !ROMAN.test((b.textContent || '').trim())).slice(0, 1);
    heads.forEach((b) => b.classList.add('pd-word'));
    bs.forEach((b) => {
      if (ROMAN.test((b.textContent || '').trim())) b.classList.add('pd-homograph');
    });
  }

  // Collins Overhaul：例句的中文是 li 内第二个 p。点击整个 li（包括 ::before 的 +）
  // 切换该条例句的 show_cn，既让最左侧 + 成为真正的点击区域，也保持逐条展示。
  shadow.querySelectorAll('.collins_en_cn.example').forEach((block) => {
    const items = [];
    block.querySelectorAll('li').forEach((li) => {
      const ps = li.querySelectorAll('p');
      if (ps.length > 1) {
        ps[1].classList.add('collins-cn');
        items.push(li);
        li.addEventListener('click', (event) => {
          if (event.target instanceof Element
            && event.target.closest('a, button, .tts_button, [data-pd-pronounce]')) return;
          li.classList.toggle('show_cn');
        });
      }
    });
    const cap = block.querySelector(':scope > .caption');
    if (cap) {
      cap.addEventListener('click', (e) => {
        e.preventDefault();
        const show = !block.classList.contains('panda-show-cn');
        block.classList.toggle('panda-show-cn', show);
        items.forEach((li) => li.classList.toggle('show_cn', show));
      });
    }
  });
  // 注意例句 li 的 p 点击会自动切换到中文，无需额外绑定

  // 后端把非 v0r 的词典发音点击改写为 data-pd-pronounce，事件处理器不再执行。
  shadow.querySelectorAll('[data-pd-pronounce]').forEach((el) => {
    el.addEventListener('click', (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      const head = shadow.querySelector('HEADER, .b.t, .word-head');
      const word = head ? head.textContent.trim().split(/\s+/)[0] : '';
      if (!speakText(word)) {
        console.warn('发音按钮无可用音频源');
      }
    });
  });

  // 所有 addon 模块折叠（语法 grammarInfo / Trends / 搭配等：点击标题或 ▸ 键切换）
  shadow.querySelectorAll('.collins_en_cn > .caption, .cc_addon_foldButton').forEach((el) => {
    el.addEventListener('click', () => {
      const mod = el.closest('.collins_en_cn');
      if (mod) mod.classList.toggle('folded');
    });
  });
  // Collins Overhaul：Quotations 长引用块默认折叠，点击标题展开。
  setupCollinsQuotations(shadow);

  // Trends 板块：渲染趋势折线图 + select 切换年份范围
  shadow.querySelectorAll('.trendChart').forEach((chart) => {
    renderTrendChart(chart);
    const mod = chart.closest('.collins_en_cn.trend');
    if (mod) {
      mod.querySelectorAll('.select').forEach((s) => {
        s.addEventListener('click', (ev) => {
          ev.preventDefault();
          s.parentElement.querySelectorAll('.select').forEach((o) => o.classList.remove('selected'));
          s.classList.add('selected');
          renderTrendChart(chart);
        });
      });
    }
  });

  // 同一词典的多条记录会渲染为多个 Shadow DOM；锚点允许落在同组另一条记录里。
  const shadowScopes = () => {
    const host = shadow.host;
    if (!host || typeof host.closest !== 'function') return [shadow];
    const group = host.closest('.hit-body') || host.closest('.hit');
    if (!group) return [shadow];
    const scopes = Array.from(group.querySelectorAll('.dict-scope'))
      .map((el) => el.shadowRoot)
      .filter(Boolean);
    return scopes.length ? scopes : [shadow];
  };

  // 内部锚点：普通 #锚点、entry://#锚点，以及 entry://词#锚点 查询完成后的目标定位。
  const scrollToShadowAnchor = (anchor) => {
    if (anchor) {
      const scopes = shadowScopes();
      const ordered = scopes.includes(shadow)
        ? [shadow, ...scopes.filter((scope) => scope !== shadow)]
        : [shadow, ...scopes];
      for (const scope of ordered) {
        const target = findAnchor(scope, anchor);
        if (target) {
          target.scrollIntoView({ behavior: 'smooth', block: 'start' });
          return true;
        }
      }
      return false;
    }
    const host = shadow.host;
    if (host && typeof host.scrollIntoView === 'function') {
      host.scrollIntoView({ behavior: 'smooth', block: 'start' });
      return true;
    }
    return false;
  };

  // 发音 + 相关词（委托）
  shadow.addEventListener('click', (ev) => {
    // 词典固定交互：后端只改写白名单内的固定命令，前端只执行固定动作名。
    const actionEl = ev.target instanceof Element ? ev.target.closest('[data-pd-dict-action]') : null;
    if (actionEl) {
      const action = parseDictAction(actionEl.getAttribute('data-pd-dict-action') || '');
      if (action) {
        ev.preventDefault();
        ev.stopPropagation();
        runDictAction(action, actionEl);
        return;
      }
    }
    const vocabEl = ev.target instanceof Element ? ev.target.closest('[data-pd-vocab-click]') : null;
    if (vocabEl && vocabRuntime) {
      const command = parseVocabCommand(vocabEl.getAttribute('data-pd-vocab-click') || '');
      if (command) {
        ev.preventDefault();
        ev.stopPropagation();
        command.args[0] = command.args[0] === 'this' ? vocabEl : command.args[0];
        const fn = vocabRuntime[command.method];
        if (typeof fn === 'function') fn.apply(vocabRuntime, command.args);
        return;
      }
    }
    let a = ev.target instanceof Element ? ev.target.closest('a') : null;
    if (!a && ev.target instanceof Element) {
      // OALD9 等旧词典使用 <xhtml:a href=...> 自定义标签，closest('a') 匹配不到。
      for (let node = ev.target; node && node !== shadow; node = node.parentElement) {
        if (node.tagName && node.tagName.toUpperCase() === 'XHTML:A') {
          a = node;
          break;
        }
      }
    }
    if (!a) return;
    const href = (a.getAttribute('href') || '').trim();
    if (a.closest('example-audio-ai')) {
      ev.preventDefault();
      const sentence = exampleSpeechText(a);
      if (/^(?:sound|audio):\/\//i.test(href)) {
        playSound(index, href, sentence);
      } else if (sentence) {
        speakText(sentence);
      }
      return;
    }
    if (href.toLowerCase().startsWith('entry://')) {
      ev.preventDefault();
      const { word, anchor, hasAnchor } = splitEntryTarget(href.slice(8));
      if (!word) {
        // 词条内部锚点（如 `entry://#H1` 的 ⇑TOP）：滚动到对应锚点，不查词。
        if (hasAnchor) scrollToShadowAnchor(anchor);
        return;
      }
      if (typeof onEntrySearch === 'function') {
        // 查询控件属于 search.js；由它注入的回调完成「写入搜索框 + 查询」，
        // 带锚点时在目标结果渲染后定位锚点。
        onEntrySearch(word, { anchor: hasAnchor ? anchor : '', hasAnchor, dictIndex: index });
      }
      return;
    }
    if (href.startsWith('#')) {
      ev.preventDefault();
      // 普通同页锚点也必须走当前 Shadow DOM，不能交给浏览器的文档级片段导航。
      scrollToShadowAnchor(safeDecode(href.slice(1)));
      return;
    }
    if (href.toLowerCase().startsWith('sound://') || href.toLowerCase().startsWith('audio://')) {
      ev.preventDefault();
      // 例句音频资源缺失时朗读例句本身，绝不把例句播放器回退成朗读词头。
      const fallbackText = isExampleAudioAnchor(a)
        ? exampleSpeechText(a)
        : pronunciationFallback(shadow);
      playSound(index, href, fallbackText);
      return;
    }
    // 不允许词典链接把整个应用 WebView 导航到外部页面。
    if (href && !href.startsWith('#')) {
      ev.preventDefault();
    }
  });
  // 喇叭图标（音标行等，通常已包在 <a href="sound://..."> 里）：播放最近引用的发音。
  // 例句 .tts_button 若是空壳（无 href），绝不回退成播放单词音——改为用
  // speechSynthesis 朗读该例句的英文文本（柯林斯等词典未提供例句音频）。
  shadow.querySelectorAll('.tts_button, [class*="icon-speak"]').forEach((el) => {
    el.addEventListener('click', (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      const a = ev.target instanceof Element ? ev.target.closest('a[href^="sound://"], a[href^="audio://"]') : null;
      if (a) {
        playSound(index, a.getAttribute('href'), pronunciationFallback(shadow));
        return;
      }
      if (el.classList.contains('tts_button')) {
        const li = el.closest('li');
        const p = li ? li.querySelector('p:first-child') : null;
        const text = p ? p.textContent : '';
        if (!speakText(text)) {
          // 无合成能力且确实没有音频引用：静默（不播放单词音）
          console.warn('tts_button 无音频引用且不支持合成朗读');
        }
      }
    });
  });
}

/** 按显隐状态设置元素；显示时优先撤掉内联 display，让词典 CSS 的 inline/block 生效。 */
function setVisible(el, visible) {
  if (!el || !el.style) return;
  if (!visible) {
    el.style.display = 'none';
    return;
  }
  el.style.removeProperty('display');
  if (isElementHidden(el)) el.style.display = 'block';
}

function toggleVisible(el) {
  if (el) setVisible(el, isElementHidden(el));
}

/**
 * Collins：`colcobuildstyle_switch.css` 把 `.def_cn` 永久隐藏。给每个含
 * `.def_cn` 的释义块标题注入一个小按钮 `.pd-def-cn-toggle`。与原版一致，
 * 中文释义默认隐藏（初始加 `.pd-def-cn-off`），点击按钮显示，再次点击隐藏。
 * 按钮点击 stopPropagation，不触发标题的例句中文切换。
 */
function setupCollinsDefCn(shadow) {
  shadow.querySelectorAll('.collins_en_cn.example').forEach((block) => {
    if (!block.querySelector('.def_cn')) return;
    const caption = block.querySelector(':scope > .caption');
    if (!caption || caption.querySelector('.pd-def-cn-toggle')) return;
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'pd-def-cn-toggle';
    btn.textContent = '中';
    block.classList.add('pd-def-cn-off');
    const sync = () => {
      // aria-pressed=true 表示当前显示中文释义；默认 hidden 时是 false。
      const hidden = block.classList.contains('pd-def-cn-off');
      btn.title = hidden ? '显示中文释义' : '隐藏中文释义';
      btn.setAttribute('aria-label', btn.title);
      btn.setAttribute('aria-pressed', String(!hidden));
    };
    sync();
    btn.addEventListener('click', (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      block.classList.toggle('pd-def-cn-off');
      sync();
    });
    caption.insertBefore(btn, caption.firstChild);
  });
}

/**
 * LDOCE5++：恢复原版 `#switch_cn` 复选框、逐条 `.LDOCE_switch_lang` 点击、
 * 以及 #switch_syllable / #switch_corpus。只切显示，不执行词典脚本。
 */
function setupLongman5Switches(shadow) {
  const cnTexts = Array.from(shadow.querySelectorAll('.cn_txt'));

  const switchCn = shadow.querySelector('#switch_cn');
  if (switchCn && cnTexts.length && switchCn.matches('input[type="checkbox"]')) {
    // 原版 menuSetup：checked = 中文默认是否可见。词典 show 样式让 .cn_txt 默认可见。
    switchCn.checked = cnTexts.some((el) => !isElementHidden(el));
    switchCn.addEventListener('change', () => {
      const show = switchCn.checked;
      cnTexts.forEach((el) => setVisible(el, show));
    });
  }

  shadow.querySelectorAll(
    '.LDOCE_switch_lang.switch_children, .LDOCE_switch_lang.switch_siblings',
  ).forEach((el) => {
    if (!el.querySelector('.cn_txt')) return;
    el.addEventListener('click', (ev) => {
      // 释义/例句里的 entry://、sound:// 链接仍然走原来的链接委托。
      if (ev.target instanceof Element && ev.target.closest('a[href]')) return;
      ev.preventDefault();
      ev.stopPropagation();
      // 原版 switchChinese：switch_siblings 同时切兄弟元素的 .cn_txt；switch_children
      // 还切 .en_txt > .cn_txt。
      if (el.classList.contains('switch_siblings')) {
        const parent = el.parentElement;
        if (parent) {
          for (const sib of parent.children) {
            if (sib === el) continue;
            for (const child of sib.children) {
              if (child.classList.contains('cn_txt')) toggleVisible(child);
            }
          }
        }
      }
      for (const child of el.children) {
        if (child.classList.contains('cn_txt')) toggleVisible(child);
      }
      if (!el.classList.contains('switch_siblings')) {
        el.querySelectorAll('.en_txt > .cn_txt').forEach(toggleVisible);
      }
    });
  });

  // 同一菜单的另外两个复选框（原版 switchSyllable / toggleCorpus）。
  const switchSyllable = shadow.querySelector('#switch_syllable');
  if (switchSyllable && switchSyllable.matches('input[type="checkbox"]')) {
    const hyps = Array.from(shadow.querySelectorAll('.HWD .HYP'));
    if (hyps.length) {
      switchSyllable.checked = hyps.some((el) => !isElementHidden(el));
      switchSyllable.addEventListener('change', () => {
        const show = switchSyllable.checked;
        hyps.forEach((el) => setVisible(el, show));
      });
    }
  }
  const switchCorpus = shadow.querySelector('#switch_corpus');
  if (switchCorpus && switchCorpus.matches('input[type="checkbox"]')) {
    const corpora = Array.from(shadow.querySelectorAll('.corpus'));
    if (corpora.length) {
      switchCorpus.checked = corpora.some((el) => !isElementHidden(el));
      switchCorpus.addEventListener('change', () => {
        const show = switchCorpus.checked;
        corpora.forEach((el) => setVisible(el, show));
      });
    }
  }
}

/**
 * OALD8（精装 / 简体）：原 `oalecd8e.js` 的 switchChinese / switchChineseAll。
 * 默认保持中文可见（不模仿原版在 load 时先全部 hide），点击
 * `.oalecd8e_switch_lang.switch_children/.switch_siblings` 切换对应 `.oalecd8e_chn`，
 * `.oalecd8e_show_all` 一次切换全部。
 */
function setupOald8Chinese(shadow) {
  shadow.querySelectorAll(
    '.oalecd8e_switch_lang.switch_children, .oalecd8e_switch_lang.switch_siblings',
  ).forEach((el) => {
    const own = Array.from(el.children).filter((c) => c.classList.contains('oalecd8e_chn'));
    const siblings = el.classList.contains('switch_siblings') && el.parentElement
      ? Array.from(el.parentElement.children)
        .filter((c) => c !== el && c.classList.contains('oalecd8e_chn'))
      : [];
    if (!own.length && !siblings.length) return;
    el.addEventListener('click', (ev) => {
      if (ev.target instanceof Element && ev.target.closest('a[href]')) return;
      ev.preventDefault();
      ev.stopPropagation();
      siblings.forEach(toggleVisible);
      own.forEach(toggleVisible);
    });
  });

  const showAll = shadow.querySelector('.oalecd8e_show_all');
  if (!showAll) return;
  const texts = Array.from(shadow.querySelectorAll('.oalecd8e_chn'));
  if (!texts.length) return;
  showAll.addEventListener('click', (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    const show = texts.some((el) => isElementHidden(el));
    texts.forEach((el) => setVisible(el, show));
    showAll.classList.toggle('active', show);
  });
}
