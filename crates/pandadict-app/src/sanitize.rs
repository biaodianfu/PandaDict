//! 词条 HTML / CSS 的安全净化（白名单）。
//!
//! 词条内容来自第三方词典，必须当作不可信输入。净化分三步：
//!
//! 1. **预处理**（[`prepare_html`]）：按 HTML 标记/属性边界扫描，把词典自带的
//!    inline `onclick` 改写成静态 `data-pd-*` 属性：白名单内的 `v0r.*` 调用 →
//!    `data-pd-vocab-click`，明确发音类 handler/class → `data-pd-pronounce`，
//!    少量形状完全固定的词典交互（toggle / 图片放大 / 图片切换等）→
//!    `data-pd-dict-action="<固定 action 名>"`；其余 handler 一律丢弃。只保存
//!    白名单判断后的静态属性，绝不保存或执行任意命令字符串。同时把 `<style>`
//!    的文本交给 [`sanitize_css`] 净化，并把原文里已有的 `data-pd-*` 删掉
//!    （避免绕过 onclick 白名单判断直接注入）。
//! 2. **白名单重建**：交给 `ammonia`（html5ever）按白名单重建 DOM。不在白名单
//!    的标签（script / iframe / object / embed / form / link / meta / base …）
//!    与属性（所有 `on*`、`srcdoc`、`javascript:` URL …）都会被丢弃。允许的
//!    只有词典排版需要的标签/属性：样式类、id、链接、图片、表格、`<style>` 等。
//! 3. 调用方再追加应用自己的兜底 `<style>`（编译期常量）。
//!
//! CSS 净化只处理三类风险：`@import`（整条删除）、`url(...)` 里不安全的
//! scheme（整体替换为 `none`）、`<`（转义为 `\3c `，保证永远无法闭合
//! `<style>` 标签）。`<style>` 文本经 html5ever 以 raw text 方式原样输出，
//! 因此 CSS 里的 `>` 等字符不会被转义破坏。

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::OnceLock;

use ammonia::Builder;

/// 单条 inline onclick 命令字符串的长度上限。
const MAX_VOCAB_COMMAND_BYTES: usize = 512;
/// 单个 `<style>` 文本 / style 属性的大小上限；超过则整块丢弃。
const MAX_STYLE_BYTES: usize = 4 * 1024 * 1024;

/// v0r 白名单函数（与前端 `vocabRuntime` 的键保持一致）。
const VOCAB_FNS: [&str; 11] = ["h", "o", "b", "v", "l", "n", "p", "c", "e", "g", "x"];

/// 可以安全改写的词典固定交互命令（去空白 / 引号归一化 / 去尾分号后的精确匹配）。
/// 值就是后端写给前端的固定 action 名，前端只接受同一份白名单，不执行原命令。
const DICT_ACTION_COMMANDS: [(&str, &str); 13] = [
    ("toggle(this)", "toggle"),
    ("showAtLink(this)", "show-at-link"),
    ("toggleImg(this)", "toggle-image"),
    ("toggle_active(this)", "toggle-active"),
    ("toggle_enlarger(this)", "toggle-enlarger"),
    ("toggle_hide(this)", "toggle-hide"),
    ("toggle_infl(this)", "toggle-infl"),
    ("expand_big(this)", "expand-big"),
    ("expand_thumb(this)", "expand-thumb"),
    // 牛朗韦柯高阶 Tab 合集反查的四个词典 tab（原版 nlwk.js 的 js_display）。
    ("js_display(this,0)", "show-tab-0"),
    ("js_display(this,1)", "show-tab-1"),
    ("js_display(this,2)", "show-tab-2"),
    ("js_display(this,3)", "show-tab-3"),
];

/// OALD 8（精装 / 简体）图片切换：`this` 隐藏自己并显示兄弟图片。
/// 只接受下面四种固定形状（含 nextSibling.nextSibling / previousSibling.previousSibling，
/// 因为简体版的图片间存在空白文本节点），对应的 action 使用 element sibling。
const IMAGE_SIBLING_COMMANDS: [(&str, &str); 4] = [
    (
        "this.style.display='none';this.previousSibling.style.display='block'",
        "show-previous-image",
    ),
    (
        "this.style.display='none';this.previousSibling.previousSibling.style.display='block'",
        "show-previous-image",
    ),
    (
        "this.style.display='none';this.nextSibling.style.display='block'",
        "show-next-image",
    ),
    (
        "this.style.display='none';this.nextSibling.nextSibling.style.display='block'",
        "show-next-image",
    ),
];

/// 词典排版 / 语义标签：自定义标签没有主动行为（不是 script/iframe/form 等），
/// 但缺少它们会让词典 CSS 的标签选择器整块失效，或把语义分组变成散装文本。
/// 这里是真实 probe（OALD 8/9/10、LDOCE5++/6、Collins、Vocabulary、AHD、MW）
/// 中实际出现的标签；`link` / `script` / `iframe` / `object` / `embed` / `form`
/// 等主动标签仍然不在白名单。
const DICT_SEMANTIC_TAGS: [&str; 295] = [
    "a",
    "ai",
    "amp-accordion",
    "arrow",
    "at",
    "audio-ams-liju",
    "audio-brs-liju",
    "audio-gb",
    "audio-gbs-liju",
    "audio-us",
    "audio-uss-liju",
    "audio-wr",
    "b",
    "boxblock",
    "boxtag",
    "body-content",
    "br",
    "brelabel",
    "c",
    "cf",
    "cf-blk",
    "chn",
    "chnsep",
    "cl",
    "cl-blk",
    "closedt",
    "com",
    "cset",
    "ct",
    "dct",
    "def",
    "deft",
    "dh",
    "dh-blk",
    "dis-g",
    "dis-gt",
    "dr",
    "dr-blk",
    "dr-g",
    "dr-g-blk",
    "dr-gs",
    "drtri",
    "dtxt",
    "eb",
    "eb-blk",
    "ebi",
    "ei",
    "ei-blk",
    "ex",
    "exp",
    "fieldset",
    "font",
    "footer",
    "fthzindex",
    "fthzmark",
    "ftindex",
    "geo",
    "geo-blk",
    "gl",
    "gl-blk",
    "gram",
    "gram-blk",
    "gram-g",
    "h",
    "h-g",
    "h4t",
    "header",
    "hkey",
    "hr",
    "i",
    "id-g",
    "idm",
    "idm-blk",
    "idm-g",
    "idm-gs",
    "idm-gs-blk",
    "idm-l",
    "if",
    "if-blk",
    "if-g",
    "if-g-blk",
    "if-gs",
    "if-gs-blk",
    "ill",
    "ill-g",
    "img",
    "infl",
    "inlinelist",
    "input",
    "label",
    "label-g",
    "label-g-blk",
    "lal",
    "lar",
    "lbl",
    "lbr",
    "lcl",
    "lcr",
    "lct",
    "ldct",
    "legend",
    "licontent",
    "namelabel",
    "ndv",
    "o10",
    "or",
    "ot",
    "other",
    "phon",
    "phon-blk",
    "pos",
    "pos-blk",
    "pos-g",
    "pron",
    "pron-g",
    "pron-g-blk",
    "pron-gs",
    "pronform",
    "ptl",
    "pv",
    "pv-blk",
    "pv-g",
    "pv-g-blk",
    "pv-gs",
    "pv-gs-blk",
    "pv-l",
    "pvp-g",
    "pvp-g-blk",
    "reg",
    "reg-blk",
    "res-g",
    "rx-g",
    "sdsymb",
    "shcut",
    "shcut-blk",
    "shcutt",
    "sn-blk",
    "sn-blk-nolist",
    "sn-g",
    "sn-gs",
    "starr",
    "subentry-g",
    "subj",
    "subj-blk",
    "subjt",
    "sup",
    "symbol",
    "titled",
    "top-g",
    "topic",
    "u",
    "un",
    "unbox",
    "unbox_morelikethis",
    "unbox_wordfinder",
    "unboxt",
    "und",
    "undt",
    "unsyn",
    "unt",
    "unxt",
    "use",
    "use-blk",
    "uset",
    "utitle",
    "v",
    "v-blk",
    "v-g",
    "v-g-blk",
    "v-gs",
    "v-gs-blk",
    "vbar",
    "vp",
    "vp-g",
    "vp-gs",
    "vpform",
    "wdfd",
    "x",
    "x-g-blk",
    "x-gs",
    "x-wr",
    "xh",
    "xh-blk",
    "xhtml:a",
    "xhtml:br",
    "xhtml:li",
    "xhtml:ol",
    "xhtml:table",
    "xhtml:td",
    "xhtml:th",
    "xhtml:tr",
    "xpos",
    "xpos-blk",
    "xr-g",
    "xr-g-blk",
    "xr-gs",
    "xr-gs-inner",
    "xrhead",
    "xrlabel",
    "xs",
    "xs-blk",
    "xsymb",
    "xt",
    "xw-blk",
    "xwonly",
    "pd-symbol",
    "pd-use",
    "pd-exp",
    "pd-or",
    // LASD5（朗文活用词典第5版）的 XML 词条标签：样式、隐藏词形与栏目结构都依赖它们。
    "entry",
    "sense",
    "se_entryassets",
    "entryassets",
    "entryasset",
    "refs",
    "ref",
    "hwd",
    "hyphenation",
    "homnum",
    "proncodes",
    "amevarpron",
    "illustration",
    "tail",
    "lexubox",
    "lexunit",
    "collobox",
    "thesbox",
    "phrvbentry",
    "propform",
    "propformprep",
    "pasttense",
    "pastpart",
    "ptandpp",
    "prespart",
    "t3perssing",
    "deriv",
    "phrvbhwd",
    "lexvar",
    "refhwd",
    "refhomnum",
    "crossref",
    "runon",
    "opp",
    "signpost",
    "relatedwd",
    "suffix",
    "linkword",
    "expl",
    "errorbox",
    "goodcollo",
    "expr",
    "badcollo",
    "badexa",
    "lexref",
    "orthvar",
    "syn",
    "amequiv",
    "brequiv",
    "subsense",
    "thespropform",
    "gramexa",
    "grambox",
    "usagebox",
    "colloexa",
    "thesexa",
    "collocate",
    "collexa",
    "collgloss",
    "gloss",
    "defbold",
    "colloinexa",
    "secheading",
    "example",
    "inflx",
    "thesref",
    // OALDPE 第10版精装版的 XML 语义标签：音频控制、中文译文包裹、折叠标题等。
    "example-audio-ai",
    "example-audio",
    "oald",
    "unboxx",
    "leon",
    "ubx",
    "labelx",
    "dtxtx",
    "p-g",
    "phon_label",
    "phons_br",
    "phons_n_am",
    "phons_we",
    "pnc",
    "jumplink",
    "unx",
    "uset",
    "st",
    "z",
    "oaldpe",
];

/// 新牛津英汉双解大词典（ODECN）用这些无脚本行为的自定义标签绘制 WFL 词频条。
/// 丢掉标签会让词频数据变成 "N149427265flowerSpoken2067…" 这样的连续文本，
/// 词典 CSS 的 `ri:before{content:'WFL'}` / `ra:before{content:'RANK '}` 等也失效。
const ODECN_WIDGET_TAGS: [&str; 15] = [
    "cpt", "dp", "frq", "ib", "in", "it", "itb", "nl", "pd-in", "ra", "ranks", "ri", "sp", "t",
    "tt",
];

/// 牛津搭配词典第2版（ocd）的搭配分组/义项配色完全依赖这些自定义标签。
/// 白名单保留标签但没有脚本行为；词典 CSS 的 display、伪元素箭头、圆角分组
/// 背景与中英文着色才能继续生效。
const OCD_COLLOCATION_TAGS: [&str; 27] = [
    "alt-blk",
    "chn1",
    "cm",
    "cm-blk",
    "d",
    "dian",
    "etcnote",
    "h2",
    "h2-blk",
    "hcomma",
    "heading",
    "hm",
    "note",
    "note-blk",
    "p",
    "p-blk",
    "pvs-g",
    "sb-g",
    "shuzi",
    "sl-g",
    "sl-g-blk",
    "sl-g-head",
    "sl-g-hw",
    "sl-g-list",
    "sl-g-preview",
    "unboxlink",
    "x-blk",
];

/// ocd 搭配分组使用的纯数据属性（`sb-g[sb="g"]`、`note-blk[nt="etc"]`、
/// `sl-g-blk[sl="adj"]`）；无事件行为，仅保留原 DOM 语义供词典 CSS 使用。
const OCD_SEMANTIC_ATTRIBUTES: [&str; 3] = ["sb", "nt", "sl"];

/// 牛津搭配词典第2版（彩虹版）沿用 Oxford 双语/搭配系列的自定义排版标签，
/// `dict9.css` 用这些标签绘制蓝色句型标题、搭配分组、同义/反义、示例与提示框。
/// 都是无脚本行为的结构/排版元素，与 ocd 白名单取并集。
const RAINBOW_COLLOCATION_TAGS: [&str; 133] = [
    "ab",
    "ab-label",
    "alt",
    "althead",
    "ar",
    "arbd1",
    "arit1",
    "cc",
    "cl-g",
    "cl-header",
    "co",
    "colloc",
    "collsubhead",
    "dc",
    "dhb",
    "dre",
    "dst",
    "ei-g",
    "en",
    "eph",
    "eph-blk",
    "etym",
    "etym-blk",
    "ff",
    "fm",
    "g-blk",
    "gr",
    "gr-blk",
    "graylabel",
    "hawl",
    "he",
    "help",
    "help-blk",
    "hh",
    "highlight",
    "hs",
    "hsrch",
    "i-g",
    "i-g-nobrk",
    "id",
    "id-blk",
    "ifs-g",
    "ifs-g-nobrk",
    "igcm",
    "il",
    "il-blk",
    "langbanksubhead",
    "m-g",
    "midcletcnote",
    "mn-g",
    "morecolloc",
    "msd",
    "mxh",
    "mxp",
    "mxr",
    "mxs",
    "mxsd",
    "n-g",
    "n-num",
    "oalecd8",
    "obedec",
    "obedec-unbox",
    "olect",
    "para",
    "paragraph",
    "patterns",
    "phon-gb",
    "phon-gb-blk",
    "phon-us",
    "phon-us-blk",
    "piclink",
    "r",
    "r-blk",
    "rightarr",
    "rsh",
    "scale",
    "sd",
    "sd-blk",
    "sh",
    "sh-container",
    "sh-g",
    "side-g",
    "subhead",
    "subheada",
    "subheadb",
    "sym",
    "sym-label",
    "symb",
    "symbol_r",
    "syn-diamond",
    "syn-g",
    "synsep",
    "tarial",
    "tm",
    "typetitle",
    "ud",
    "unbox-list-item",
    "uncl",
    "uneb",
    "unebi",
    "unei",
    "unfm",
    "ungi",
    "ungl",
    "unwx",
    "unwxp",
    "unxh",
    "unxp",
    "uslabel",
    "ve",
    "vs",
    "vs-g-blk",
    "wf-g-blk",
    "wfh",
    "wfp",
    "wfw",
    "wx",
    "wx-blk",
    "xhm",
    "xmm",
    "xp",
    "xpg",
    "xr",
    "xr-item",
    "xr-list",
    "xr-seea-blk",
    "xr-seeae-blk",
    "xrarr",
    "xrbold",
    "xrtag",
    "xw",
    "y",
    "zd",
];

/// 彩虹版 CSS 的属性选择器（状态/样式）：`x-blk[status]`、`unbox[type]`、
/// `para[outdent]`、`img.thumb` 等。只涉及显示语义，均无脚本行为。
const RAINBOW_SEMANTIC_ATTRIBUTES: [&str; 8] = [
    "above",
    "defnafter",
    "highlight",
    "outdent",
    "skel",
    "status",
    "thumb",
    "xt",
];

/// 无害的词典语义属性（只供 CSS 属性选择器 / 前端按 DOM 关系取状态用）。
/// 不包含任何 `on*`、`srcdoc`、`formaction`、`target` 等属性；`href`/`src` 仍是
/// ammonia 认识的 URL 属性，会继续走 scheme / 远程加载过滤。
const DICT_SEMANTIC_ATTRIBUTES: [&str; 124] = [
    "htag",
    "hclass",
    "sensenum",
    "unbox",
    "bord",
    "wd",
    "geo",
    "sk",
    "cefr",
    "ox3000",
    "fkcefr",
    "fkox3000",
    "dup",
    "tofix",
    "new",
    "hlength",
    "sum",
    "idm_id",
    "random",
    "corpus_freq",
    "corpus_src",
    "opal_spoken",
    "opal_written",
    "subj",
    "q",
    "release",
    "idd",
    "un",
    "nattr",
    "ohref",
    "info",
    "ldoceid",
    "convert",
    "picfile",
    "pagetype",
    "newline",
    "addr",
    "para",
    "sid",
    "mid",
    "showid",
    "eid",
    "e_id",
    "e_inline",
    "status",
    "tranid",
    "tranidoupc",
    "localeuidoupc",
    "resource",
    "source",
    "targeteltid",
    "e_targeteltid",
    "noblk",
    "neh",
    "xt",
    "shcut",
    "context",
    "itemid",
    "word",
    "zp",
    "topic",
    "gr",
    "margined",
    "pos",
    "core",
    "display",
    "backup-class",
    "fk",
    "record",
    "partial",
    "reg",
    "firstinblock",
    "goto",
    "file",
    "recdate",
    "r",
    "form",
    "psg",
    "bookmark",
    "webref",
    "l1",
    "l2",
    "l3",
    "e",
    "gs",
    "contents",
    "encontext",
    "g",
    "sup",
    "outdent",
    "above",
    "webcore",
    "alpha_id",
    "cset",
    "thumb",
    "nobullet",
    "groupidoupc",
    "brackets",
    "check",
    "thumb_resource",
    "backup-height",
    "backup-width",
    "dummy",
    "dialog",
    "careful",
    "amedited",
    "freq",
    "parentclass",
    "rootuidoupc",
    "unidoupc",
    "quality",
    "ox3k",
    "il",
    "maxwidth",
    "fullpage",
    "headword",
    "level",
    "name",
    "navigate",
    "oid",
    "subref",
    "n",
    "s",
    "as_filter",
];

/// OALD9 的 `<xhtml:a href="d:word">` / `x:` 例句词链接、`help:` 帮助链接等
/// 使用的词典私有 scheme。它们不是可执行协议（javascript:/vbscript: 仍被拒绝），
/// 原样保留才能让词典 CSS 的 `[href="helpwfp:adj"]` 等选择器继续命中。
const DICT_URL_SCHEMES: [&str; 18] = [
    "d",
    "x",
    "l2",
    "help",
    "helpp",
    "helpgr",
    "helpil",
    "helpr",
    "helpxr",
    "helpg",
    "helpwfp",
    "addexample",
    "addpv",
    "addid",
    "adddr",
    "xp",
    "xi",
    "xid",
];

/// 词条 HTML 净化入口（只做 HTML 部分的净化，不含应用兜底样式）。
pub(crate) fn sanitize_fragment(html: &str) -> String {
    let prepared = prepare_html(html);
    let cleaned = sanitizer().clean(&prepared).to_string();
    restore_reserved_tag_names(cleaned)
}

/// 这几枚 OALD9 自定义标签名在 ammonia 的 SVG / MathML 保留名单里，直接白名单
/// 会被 ammonia 的命名空间防御整棵删除。净化前临时改名为 `pd-*` 保住内容，
/// 净化后再恢复原标签名：最终 HTML 由 WebView 按普通未知 HTML 元素解析（不在
/// SVG 命名空间里，没有主动行为），词典 CSS 的 `symbol[type=key]` 等选择器照常命中。
const RESERVED_TAG_ALIASES: [(&str, &str); 5] = [
    ("pd-symbol", "symbol"),
    ("pd-use", "use"),
    ("pd-exp", "exp"),
    ("pd-or", "or"),
    ("pd-in", "in"),
];

fn restore_reserved_tag_names(mut html: String) -> String {
    for (alias, original) in RESERVED_TAG_ALIASES {
        let open = format!("<{alias}");
        let original_open = format!("<{original}");
        let close = format!("</{alias}>");
        let original_close = format!("</{original}>");
        // 只可能是 sanitizer 序列化出的真实标签（文本/属性里的 `<` 已转义为 &lt;）。
        html = html
            .replace(&open, &original_open)
            .replace(&close, &original_close);
    }
    html
}

/// 白名单净化器（只构造一次）。
fn sanitizer() -> &'static Builder<'static> {
    static SANITIZER: OnceLock<Builder<'static>> = OnceLock::new();
    SANITIZER.get_or_init(|| {
        let mut b = Builder::default();
        // 在默认白名单基础上补充词典常用的排版标签（表单/嵌入类标签一律不加）。
        b.add_tags(&[
            "style", "font", "section", "main", "big", "audio", "video", "source", "track",
            "picture",
        ]);
        b.add_tags(&DICT_SEMANTIC_TAGS);
        b.add_tags(&ODECN_WIDGET_TAGS);
        b.add_tags(&OCD_COLLOCATION_TAGS);
        b.add_generic_attributes(&OCD_SEMANTIC_ATTRIBUTES);
        b.add_tags(&RAINBOW_COLLOCATION_TAGS);
        b.add_generic_attributes(&RAINBOW_SEMANTIC_ATTRIBUTES);
        // `<style>` 的文本内容要保留（CSS 已由 prepare_html/sanitize_css 净化）。
        b.rm_clean_content_tags(&["style"]);
        b.add_generic_attributes(&[
            "class",
            "id",
            "style",
            "align",
            "valign",
            "width",
            "height",
            "border",
            "cellpadding",
            "cellspacing",
            "bgcolor",
            "color",
            "face",
            "size",
            "role",
            "aria-hidden",
            "aria-label",
            "hidden",
            "open",
            "expanded",
            "value",
            "type",
            "colspan",
            "rowspan",
            "scope",
            "span",
            "media",
            "start",
            "clear",
            "nowrap",
            "controls",
            "preload",
            "loop",
            "muted",
            "poster",
            "data-pd-vocab-click",
            "data-pd-pronounce",
            "data-pd-dict-action",
        ]);
        b.add_generic_attributes(&DICT_SEMANTIC_ATTRIBUTES);
        // 保留词典自带的 data-*（多数是给 CSS 用的）；`data-pd-*` 已在预处理里
        // 删除原文中的副本，只有由安全 onclick 改写出来的会留下。
        b.generic_attribute_prefixes(HashSet::from(["data-"]));
        b.add_tag_attributes("style", ["media", "type"]);
        b.add_tag_attributes("a", ["name", "showid", "src"]);
        b.add_tag_attributes("xhtml:a", ["href"]);
        b.add_tag_attributes("label", ["for"]);
        // 只有无害的 checkbox 才允许存在（prepare_html 会整体丢弃其它 input，
        // 这里再在属性过滤里做一次类型的纵深校验）。
        b.add_tag_attributes("input", ["checked", "disabled"]);
        b.add_tag_attributes("img", ["hspace", "vspace", "loading", "decoding"]);
        b.add_tag_attributes("audio", ["src", "autoplay"]);
        b.add_tag_attributes("video", ["src", "autoplay", "playsinline"]);
        b.add_tag_attributes("source", ["src", "type", "media", "srcset", "sizes"]);
        b.add_tag_attributes("track", ["src", "kind", "srclang", "label", "default"]);
        // 只允许无脚本风险的 URL scheme：相对路径（#anchor 等）走默认的 PassThrough。
        // 关键：没有 javascript: / vbscript: / file:。
        let mut schemes = HashSet::from([
            "http", "https", "mailto", "tel", "data", "entry", "sound", "audio",
        ]);
        schemes.extend(DICT_URL_SCHEMES);
        b.url_schemes(schemes);
        // style 属性里的声明式 CSS 也要走同一套 CSS 净化。
        // 另外：图片/音频等「加载型」URL 属性不允许远程 http(s)（CSP 只放行
        // 'self' data: blob:）；`<a href>` 仍保留，点击由前端事件委托 + 导航
        // 守卫拦截，不会真的把 WebView 导航走。
        b.attribute_filter(|element, attribute, value| {
            if element == "input" && attribute == "type" {
                // 纵深防御：非 checkbox 类型不输出（正常在 prepare_html 已整标签丢弃）。
                if value.trim().eq_ignore_ascii_case("checkbox") {
                    Some(Cow::Borrowed("checkbox"))
                } else {
                    None
                }
            } else if attribute == "href" && element != "xhtml:a" && has_dict_url_scheme(value) {
                // 词典私有 scheme 只给 OALD9 的非激活 `<xhtml:a>` 用；真实 <a> 上丢弃，
                // 避免把 d:/x:/help: 等交给浏览器/系统协议处理器。
                None
            } else if matches!(attribute, "src" | "srcset" | "poster") && has_dict_url_scheme(value)
            {
                None
            } else if attribute == "style" {
                let cleaned = sanitize_css(value);
                if cleaned.trim().is_empty() {
                    None
                } else {
                    Some(Cow::Owned(cleaned))
                }
            } else if matches!(attribute, "src" | "srcset" | "poster") && is_remote_http_url(value)
            {
                None
            } else {
                Some(Cow::Borrowed(value))
            }
        });
        b
    })
}

/// 整段命令是否属于可安全改写为 `data-pd-vocab-click` 的 v0r 调用。
///
/// 只做**字符串形状**检查：`v0r.<白名单函数>(参数...)`，函数名必须在白名单内，
/// 参数只允许 `this` / 数字 / 引号字符串（镜像前端 `parseVocabArgs` 的语法）。
/// 后端只保存原命令字符串，绝不执行它。
fn vocab_command_method(cmd: &str) -> Option<&str> {
    if cmd.is_empty() || cmd.len() > MAX_VOCAB_COMMAND_BYTES {
        return None;
    }
    if cmd.chars().any(char::is_control) {
        return None;
    }
    let rest = cmd.strip_prefix("v0r.")?;
    let open = rest.find('(')?;
    let func = &rest[..open];
    if !VOCAB_FNS.contains(&func) {
        return None;
    }
    let tail = &rest[open..];
    if tail.len() < 2 || !tail.ends_with(')') {
        return None;
    }
    // 镜像前端 parseVocabArgs 的参数语法：this / 数字 / 引号字符串（空白或逗号分隔）。
    // 这样 `v0r.h(this,0);alert(1)` 之类夹带代码的字符串在后端就被拒绝转换。
    vocab_args_valid(&tail[1..tail.len() - 1]).then_some(func)
}

/// 固定词典交互命令 → 固定 action 名。只做“去空白 + 引号归一化 + 去尾分号”
/// 后的精确字符串匹配，不接受参数表达式、拼接或尾随语句。
fn dict_action_for(cmd: &str) -> Option<&'static str> {
    if cmd.is_empty() || cmd.len() > MAX_VOCAB_COMMAND_BYTES {
        return None;
    }
    if cmd.chars().any(char::is_control) {
        return None;
    }
    let normalized = cmd
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if c == '"' { '\'' } else { c })
        .collect::<String>();
    let trimmed = normalized.trim_end_matches(';');
    for (command, action) in DICT_ACTION_COMMANDS {
        if trimmed == command {
            return Some(action);
        }
    }
    for (command, action) in IMAGE_SIBLING_COMMANDS {
        if trimmed == command {
            return Some(action);
        }
    }
    None
}

/// 是否是一个形状严格（函数名 + 仅 this/数字/引号字符串参数）的发音类 handler。
/// 只用来打静态 `data-pd-pronounce` 标记，不会保存/执行原命令。
fn is_pronunciation_handler(cmd: &str) -> bool {
    // 有些词典写成 `playSound(1);`，只忽略调用后的分号/空白，仍拒绝任何额外语句。
    let cmd = cmd.trim_end_matches(|c: char| c == ';' || c.is_whitespace());
    if cmd.is_empty() || cmd.len() > MAX_VOCAB_COMMAND_BYTES {
        return false;
    }
    if cmd.chars().any(char::is_control) {
        return false;
    }
    let Some(open) = cmd.find('(') else {
        return false;
    };
    let name = &cmd[..open];
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_' || first == '$') {
        return false;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$') {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    // js_display 的 "display" 含有 "play" 子串，但它只切换词典 tab，与发音无关。
    // 未在白名单内的 js_display 形式也不得被误标成发音点击。
    if lower == "js_display" {
        return false;
    }
    if !["play", "sound", "pron", "speak"]
        .iter()
        .any(|keyword| lower.contains(keyword))
    {
        return false;
    }
    let tail = &cmd[open..];
    if tail.len() < 2 || !tail.ends_with(')') {
        return false;
    }
    vocab_args_valid(&tail[1..tail.len() - 1])
}

/// 参数列表是否只由 `this`、数字、单/双引号字符串（可带反斜杠转义）组成。
fn vocab_args_valid(src: &str) -> bool {
    let b = src.as_bytes();
    let mut i = 0usize;
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b',') {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        if src[i..].starts_with("this") {
            let after = i + 4;
            let boundary_ok = after >= b.len()
                || !(b[after].is_ascii_alphanumeric() || b[after] == b'_' || b[after] == b'$');
            if boundary_ok {
                i = after;
                continue;
            }
        }
        if let Some(len) = number_len(&src[i..]) {
            i += len;
            continue;
        }
        let quote = b[i];
        if quote == b'\'' || quote == b'"' {
            i += 1;
            let mut closed = false;
            while i < b.len() {
                let c = b[i];
                if c == b'\\' {
                    i = (i + 2).min(b.len());
                    continue;
                }
                if c == quote {
                    i += 1;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return false;
            }
            continue;
        }
        return false;
    }
    true
}

/// 匹配 JS 数字字面量前缀 `-?\d+(\.\d+)?`，返回匹配长度。
fn number_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0usize;
    if i < b.len() && b[i] == b'-' {
        i += 1;
    }
    let start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i == start {
        return None;
    }
    if i + 1 < b.len() && b[i] == b'.' && b[i + 1].is_ascii_digit() {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
    }
    Some(i)
}

// ────────────────────────────────────────────────────────────
// 预处理：onclick → data-pd-*；<style> 内容净化
// ────────────────────────────────────────────────────────────

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

fn is_raw_text_tag(name: &str) -> bool {
    matches!(
        name,
        "script"
            | "style"
            | "textarea"
            | "title"
            | "xmp"
            | "iframe"
            | "noembed"
            | "noframes"
            | "plaintext"
    )
}

/// 从 `s`（以 `<` 开头）找到起始标签的结束位置（返回 `>` 之后的下标，包含 `>`）。
/// 会跳过引号里的 `>`。
fn find_tag_end(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 1usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let c = bytes[i];
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
            }
            None => {
                if c == b'"' || c == b'\'' {
                    quote = Some(c);
                } else if c == b'>' {
                    return Some(i + 1);
                }
            }
        }
        i += 1;
    }
    None
}

/// 取起始标签名（小写）。`tag` 形如 `<span class="x">`。
fn tag_name(tag: &str) -> String {
    let t = tag
        .trim_start_matches('<')
        .trim_start_matches('/')
        .trim_start();
    let end = t
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .unwrap_or(t.len());
    t[..end].to_ascii_lowercase()
}

/// 在 `html[from..]` 中寻找 `</name` 且其后是合法结束符（空白 / `/` / `>`）的位置。
fn find_raw_close(html: &str, from: usize, name: &str) -> Option<usize> {
    let bytes = html.as_bytes();
    let needle = name.as_bytes();
    let mut i = from;
    while i + 2 + needle.len() <= bytes.len() {
        if bytes[i] == b'<' && bytes[i + 1] == b'/' {
            let start = i + 2;
            let end = start + needle.len();
            if bytes[start..end].eq_ignore_ascii_case(needle) {
                let delim_ok = match bytes.get(end) {
                    Some(b'>') | Some(b'/') => true,
                    Some(b) if is_ws(*b) => true,
                    _ => false,
                };
                if delim_ok {
                    return Some(i);
                }
            }
        }
        i += 1;
    }
    None
}

/// 转义为 HTML 属性值（双引号包裹）。
fn escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\u{0}' => {}
            _ => out.push(c),
        }
    }
    out
}

/// 解码属性值里常见的字符引用（数字 + amp/lt/gt/quot/apos/nbsp）。
///
/// 只用于**判断** onclick 值是否等于白名单命令；无法识别的引用保持原样
/// （最坏情况是该 onclick 不被改写、随后被 ammonia 丢弃——偏安全）。
fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let mut decoded = None;
        let mut consumed = None;
        if let Some(semi) = after.find(';') {
            let ent = &after[..semi];
            if !ent.is_empty()
                && ent.len() <= 12
                && ent.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'#')
            {
                decoded = match ent {
                    "amp" => Some("&".to_owned()),
                    "lt" => Some("<".to_owned()),
                    "gt" => Some(">".to_owned()),
                    "quot" => Some("\"".to_owned()),
                    "apos" => Some("'".to_owned()),
                    "nbsp" => Some("\u{a0}".to_owned()),
                    _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                        u32::from_str_radix(&ent[2..], 16)
                            .ok()
                            .and_then(char::from_u32)
                            .map(|c| c.to_string())
                    }
                    _ if ent.starts_with('#') => ent[1..]
                        .parse::<u32>()
                        .ok()
                        .and_then(char::from_u32)
                        .map(|c| c.to_string()),
                    _ => None,
                };
                if decoded.is_some() {
                    consumed = Some(semi);
                }
            }
        }
        match (decoded, consumed) {
            (Some(d), Some(semi)) => {
                out.push_str(&d);
                rest = &after[semi + 1..];
            }
            _ => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// 读取一个起始标签里某个属性的（已解码实体）值，可重复出现。
fn tag_attr_values(tag: &str, wanted: &str) -> Vec<String> {
    let bytes = tag.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 1usize;
    while i < len && !is_ws(bytes[i]) && bytes[i] != b'/' && bytes[i] != b'>' {
        i += 1;
    }
    loop {
        while i < len && is_ws(bytes[i]) {
            i += 1;
        }
        if i >= len || bytes[i] == b'>' {
            break;
        }
        if bytes[i] == b'/' {
            i += 1;
            continue;
        }
        let name_start = i;
        while i < len
            && !is_ws(bytes[i])
            && bytes[i] != b'='
            && bytes[i] != b'>'
            && bytes[i] != b'/'
        {
            i += 1;
        }
        if i == name_start {
            i += 1;
            continue;
        }
        let raw_name = &tag[name_start..i];
        while i < len && is_ws(bytes[i]) {
            i += 1;
        }
        let mut value_inner: Option<&str> = None;
        if i < len && bytes[i] == b'=' {
            i += 1;
            while i < len && is_ws(bytes[i]) {
                i += 1;
            }
            if i < len && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                let start = i;
                while i < len && bytes[i] != quote {
                    i += 1;
                }
                value_inner = Some(&tag[start..i]);
                if i < len {
                    i += 1;
                }
            } else {
                let start = i;
                while i < len && !is_ws(bytes[i]) && bytes[i] != b'>' {
                    i += 1;
                }
                value_inner = Some(&tag[start..i]);
            }
        }
        if raw_name.eq_ignore_ascii_case(wanted) {
            if let Some(value) = value_inner {
                out.push(decode_entities(value));
            }
        }
    }
    out
}

/// 是否只有 checkbox 类型的 `<input>` 才允许进入白名单。
fn is_checkbox_input(tag: &str) -> bool {
    tag_attr_values(tag, "type")
        .iter()
        .any(|value| value.trim().eq_ignore_ascii_case("checkbox"))
}

/// 少数 OALD9 自定义标签的名字恰好在 ammonia 的 SVG / MathML 保留名单里
/// （`symbol` / `use` / `exp` / `or`），在 HTML 命名空间下会被 ammonia 整棵子树丢弃。
/// 预处理时临时改名为 `pd-*` 自定义标签保住子树，净化后再恢复原名（见
/// [`restore_reserved_tag_names`]），这样词典 CSS 的标签选择器仍然命中。
fn normalized_tag_alias(name: &str) -> Option<&'static str> {
    match name {
        "symbol" => Some("pd-symbol"),
        "use" => Some("pd-use"),
        "exp" => Some("pd-exp"),
        "or" => Some("pd-or"),
        // ODECN 的词频柱状条用 `<in>`，直接交给 ammonia 会被整棵丢掉，先别名保护。
        "in" => Some("pd-in"),
        _ => None,
    }
}

fn with_leading_tag_name(tag: &str, prefix_len: usize, alias: &str) -> String {
    let bytes = tag.as_bytes();
    let mut i = prefix_len;
    while i < bytes.len() && !is_ws(bytes[i]) && bytes[i] != b'/' && bytes[i] != b'>' {
        i += 1;
    }
    let mut out = String::with_capacity(tag.len() + alias.len());
    out.push_str(&tag[..prefix_len]);
    out.push_str(alias);
    out.push_str(&tag[i..]);
    out
}

/// class 中是否出现明确的“发音”词（按 -/_/. 分词，避免 `display` 命中 `play`）。
fn has_pronunciation_class(tag: &str) -> bool {
    const WORDS: [&str; 12] = [
        "play",
        "plays",
        "sound",
        "sounds",
        "pron",
        "pronounce",
        "pronunciation",
        "speak",
        "speaker",
        "speaking",
        "audio",
        "voice",
    ];
    tag_attr_values(tag, "class").iter().any(|classes| {
        classes.split_whitespace().any(|token| {
            let token = token.to_ascii_lowercase();
            token
                .split(['-', '_', '.'])
                .any(|word| WORDS.contains(&word))
        })
    })
}

/// 把 `entry://` 后的目标规范成 URL 可接受的形式。
///
/// 许多旧词典的条目键含空格、`&`、引号或中文（如 Cambridge 的
/// `entry://&000_Flowers - general words`）。这些字符在 URL authority 中非法，
/// ammonia 会把整个 href 删掉。这里对非 unreserved 字节做百分号编码，并保留
/// 已有的 `%HH` 转义，前端 `safeDecode` 后仍是原始词条键。
///
/// 原始 `#` 必须保留：它是 `entry://词#锚点` 的锚点分隔符。原文如果写成
/// `%23`，则仍表示词条键里的字面 `#`，前端会在解码前完成拆分。
fn encode_entry_href_target(target: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let bytes = target.as_bytes();
    let mut out = String::with_capacity(bytes.len() + 16);
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'#') {
            out.push(b as char);
            i += 1;
        } else if b == b'%'
            && i + 2 < bytes.len()
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
        {
            // 保留已有的合法转义，避免把 %20 二次编码成 %2520。
            out.push('%');
            out.push(bytes[i + 1] as char);
            out.push(bytes[i + 2] as char);
            i += 3;
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
            i += 1;
        }
    }
    out
}

/// 改写一个起始标签：删掉原有 data-pd-*，把 onclick 换成静态 data 属性。
fn rewrite_tag(tag: &str, lower_name: &str) -> String {
    let bytes = tag.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len + 16);
    let mut j = 1usize;
    // 标签名（原样保留大小写，直到名后第一个分隔符）
    while j < len && !is_ws(bytes[j]) && bytes[j] != b'/' && bytes[j] != b'>' {
        j += 1;
    }
    out.push_str(&tag[..j.min(len)]);

    loop {
        while j < len && is_ws(bytes[j]) {
            j += 1;
        }
        if j >= len || bytes[j] == b'>' {
            break;
        }
        if bytes[j] == b'/' {
            j += 1;
            continue;
        }
        let name_start = j;
        while j < len
            && !is_ws(bytes[j])
            && bytes[j] != b'='
            && bytes[j] != b'>'
            && bytes[j] != b'/'
        {
            j += 1;
        }
        let name_end = j;
        if name_end == name_start {
            // 异常字符（比如孤立的 `=`）：跳过，避免死循环
            j += 1;
            continue;
        }
        let raw_name = &tag[name_start..name_end];
        let mut value_inner: Option<&str> = None;
        let mut value_raw: Option<&str> = None;
        while j < len && is_ws(bytes[j]) {
            j += 1;
        }
        if j < len && bytes[j] == b'=' {
            j += 1;
            while j < len && is_ws(bytes[j]) {
                j += 1;
            }
            if j < len && (bytes[j] == b'"' || bytes[j] == b'\'') {
                let quote = bytes[j];
                let raw_start = j;
                j += 1;
                let vs = j;
                while j < len && bytes[j] != quote {
                    j += 1;
                }
                value_inner = Some(&tag[vs..j]);
                if j < len {
                    j += 1;
                }
                value_raw = Some(&tag[raw_start..j]);
            } else {
                let vs = j;
                while j < len && !is_ws(bytes[j]) && bytes[j] != b'>' {
                    j += 1;
                }
                value_inner = Some(&tag[vs..j]);
                value_raw = Some(&tag[vs..j]);
            }
        }

        let lower = raw_name.to_ascii_lowercase();
        if lower == "onclick" {
            let decoded = decode_entities(value_inner.unwrap_or(""));
            let cmd = decoded.trim();
            match vocab_command_method(cmd) {
                // v0r.v 是明确的图片发音入口：只保留“发音”语义，不再当普通插图点击。
                Some("v") => out.push_str(" data-pd-pronounce=\"1\""),
                Some(_) => {
                    out.push_str(" data-pd-vocab-click=\"");
                    out.push_str(&escape_attr(cmd));
                    out.push('"');
                }
                None => {
                    if let Some(action) = dict_action_for(cmd) {
                        out.push_str(" data-pd-dict-action=\"");
                        out.push_str(action);
                        out.push('"');
                    } else if is_pronunciation_handler(cmd) || has_pronunciation_class(tag) {
                        out.push_str(" data-pd-pronounce=\"1\"");
                    }
                    // 其它未知 handler 一律丢弃（尤其是 <img onclick> 不再默认当发音键）。
                }
            }
            // onclick 本身永远不输出
            continue;
        }
        if lower.starts_with("data-pd-") {
            // 词典原文直接写的 data-pd-* 不可信，只保留由 onclick 改写来的。
            continue;
        }
        if lower_name == "input" && lower == "type" {
            let is_checkbox = decode_entities(value_inner.unwrap_or(""))
                .trim()
                .eq_ignore_ascii_case("checkbox");
            if !is_checkbox {
                continue;
            }
        }
        if lower == "href" {
            let decoded = decode_entities(value_inner.unwrap_or(""));
            let value = decoded.trim();
            if value
                .get(..8)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("entry://"))
            {
                out.push_str(" href=\"entry://");
                out.push_str(&encode_entry_href_target(&value[8..]));
                out.push('"');
                continue;
            }
        }
        out.push(' ');
        out.push_str(raw_name);
        if let Some(raw) = value_raw {
            out.push('=');
            out.push_str(raw);
        }
    }
    out.push('>');
    out
}

/// 预处理整份 HTML：改写 onclick、净化 `<style>` 内容，其余内容原样保留。
fn prepare_html(html: &str) -> String {
    let bytes = html.as_bytes();
    let mut out = String::with_capacity(html.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let Some(rel) = html[i..].find('<') else {
            out.push_str(&html[i..]);
            break;
        };
        let lt = i + rel;
        out.push_str(&html[i..lt]);
        let rest = &html[lt..];

        if rest.starts_with("<!--") {
            let end = rest.find("-->").map_or(rest.len(), |e| e + 3);
            out.push_str(&rest[..end]);
            i = lt + end;
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            let end = rest.find('>').map_or(rest.len(), |e| e + 1);
            out.push_str(&rest[..end]);
            i = lt + end;
            continue;
        }
        if rest.starts_with("</") {
            let end = rest.find('>').map_or(rest.len(), |e| e + 1);
            let closing = &rest[..end];
            let close_name = tag_name(closing);
            if let Some(alias) = normalized_tag_alias(&close_name) {
                out.push_str(&with_leading_tag_name(closing, 2, alias));
            } else {
                out.push_str(closing);
            }
            i = lt + end;
            continue;
        }
        // 只有 `<` 后紧跟 ASCII 字母才是起始标签；`< 3`、`< div>` 之类是文本。
        if !rest
            .as_bytes()
            .get(1)
            .is_some_and(|b| b.is_ascii_alphabetic())
        {
            out.push('<');
            i = lt + 1;
            continue;
        }
        let Some(end) = find_tag_end(rest) else {
            out.push_str(rest);
            break;
        };
        let tag = &rest[..end];
        let name = tag_name(tag);
        // 只允许无害的 checkbox；其它 input（text / button / image / file …）整标签丢弃。
        if name == "input" && !is_checkbox_input(tag) {
            i = lt + end;
            continue;
        }
        // 彩虹版搭配词典的 `<xhtml:br/>` 是自闭合换行；若保留为未知元素，
        // HTML 解析器会把它当作容器而包住后面的中文。只把自闭合形式转成 <br>，
        // OALD 等既有词典的 `<xhtml:br>` 配对写法保持原样。
        let self_closing_br =
            name == "xhtml:br" && tag.trim_end_matches('>').trim_end().ends_with('/');
        let rewritten = match if self_closing_br {
            Some("br")
        } else {
            normalized_tag_alias(&name)
        } {
            Some(alias) => rewrite_tag(&with_leading_tag_name(tag, 1, alias), &name),
            None => rewrite_tag(tag, &name),
        };
        out.push_str(&rewritten);
        i = lt + end;

        // raw text / RCDATA 元素的内容不会被浏览器当成标签解析；这里原样跳过
        // （`<style>` 的内容先净化）。注意：HTML 对 `<script/>` 这类自闭合写法
        // 同样按 raw text 处理——斜杠被忽略，所以不能靠 `/>` 跳过。
        if is_raw_text_tag(&name) {
            match find_raw_close(html, i, &name) {
                Some(close) => {
                    if name == "style" {
                        out.push_str(&sanitize_css(&html[i..close]));
                    } else {
                        out.push_str(&html[i..close]);
                    }
                    i = close;
                }
                None => {
                    if name == "style" {
                        out.push_str(&sanitize_css(&html[i..]));
                    } else {
                        out.push_str(&html[i..]);
                    }
                    break;
                }
            }
        }
    }
    out
}

// ────────────────────────────────────────────────────────────
// CSS 净化
// ────────────────────────────────────────────────────────────

fn is_css_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'-' || b == b'\\' || b >= 0x80
}

/// 读一个 CSS 标识符并解码转义（`\69 mport` → `import`）。返回 (解码后的名字, 结束位置)。
fn read_css_ident(s: &str, start: usize) -> (String, usize) {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = start;
    let mut out = String::new();
    while i < len {
        let c = bytes[i];
        if c == b'\\' && i + 1 < len {
            let mut j = i + 1;
            let mut hex = String::new();
            while j < len && hex.len() < 6 && bytes[j].is_ascii_hexdigit() {
                hex.push(bytes[j] as char);
                j += 1;
            }
            if !hex.is_empty() {
                if j < len && is_ws(bytes[j]) {
                    j += 1;
                }
                if let Ok(cp) = u32::from_str_radix(&hex, 16) {
                    if let Some(ch) = char::from_u32(cp) {
                        out.push(ch);
                    }
                }
                i = j;
                continue;
            }
            if let Some(ch) = s[i + 1..].chars().next() {
                out.push(ch);
                i += 1 + ch.len_utf8();
                continue;
            }
            i += 1;
            continue;
        }
        if c.is_ascii_alphanumeric() || c == b'-' || c == b'_' || c >= 0x80 {
            if let Some(ch) = s[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
        } else {
            break;
        }
    }
    (out, i)
}

/// 跳过一条 at-rule（`@import ...;`），返回后续内容位置。
fn skip_at_rule(css: &str, from: usize) -> usize {
    let bytes = css.as_bytes();
    let len = bytes.len();
    let mut j = from.min(len);
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    while j < len {
        let c = bytes[j];
        if let Some(q) = quote {
            if c == b'\\' {
                j += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            j += 1;
            continue;
        }
        match c {
            b'"' | b'\'' => {
                quote = Some(c);
                j += 1;
            }
            b'(' => {
                depth += 1;
                j += 1;
            }
            b')' => {
                depth -= 1;
                j += 1;
            }
            b';' if depth <= 0 => return j + 1,
            b'{' | b'}' if depth <= 0 => return j,
            _ => j += 1,
        }
    }
    len
}

fn trim_matching_quotes(s: &str) -> &str {
    for q in ['"', '\''] {
        if let Some(inner) = s.strip_prefix(q) {
            return inner.strip_suffix(q).unwrap_or(inner);
        }
    }
    s
}

/// 解码 CSS 转义并去掉所有空白/控制字符，用于 scheme 判断。
fn normalize_css_url(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::with_capacity(chars.len());
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            let mut j = i + 1;
            let mut hex = String::new();
            while j < chars.len() && hex.len() < 6 && chars[j].is_ascii_hexdigit() {
                hex.push(chars[j]);
                j += 1;
            }
            if !hex.is_empty() {
                if j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                if let Ok(cp) = u32::from_str_radix(&hex, 16) {
                    if let Some(ch) = char::from_u32(cp) {
                        out.push(ch);
                    }
                }
                i = j;
                continue;
            }
            out.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if !c.is_whitespace() && !c.is_control() {
            out.push(c);
        }
        i += 1;
    }
    out
}

fn is_safe_data_url(rest: &str) -> bool {
    let mime = rest
        .split([',', ';'])
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    mime.starts_with("image/")
        || mime.starts_with("font/")
        || mime.starts_with("audio/")
        || mime.starts_with("video/")
        || matches!(
            mime.as_str(),
            "application/octet-stream"
                | "application/font-woff"
                | "application/vnd.ms-fontobject"
                | "application/x-font-ttf"
                | "application/x-font-opentype"
                | "application/x-font-woff"
        )
}

/// 属性值是否是远程 http(s) URL（加载型属性用，直接丢弃）。
fn is_remote_http_url(value: &str) -> bool {
    // 去掉前导空白/控制字符后判断 scheme（浏览器会忽略 URL 前的空白）。
    let trimmed: String = value
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .take(8)
        .collect::<String>()
        .to_ascii_lowercase();
    trimmed.starts_with("http://") || trimmed.starts_with("https://") || trimmed.starts_with("//")
}

/// 是否是上面那批只给 OALD9 `<xhtml:a>` 放行的词典私有 scheme。
fn has_dict_url_scheme(value: &str) -> bool {
    let trimmed = value.trim_start_matches(|c: char| c.is_whitespace() || c.is_control());
    let Some((scheme, _)) = trimmed.split_once(':') else {
        return false;
    };
    DICT_URL_SCHEMES.contains(&scheme.to_ascii_lowercase().as_str())
}

/// CSS `url(...)` 的内容是否可以保留。
///
/// 安全边界：只允许 `data:`（安全 MIME）、相对 URL / `#fragment`。
/// 远程 http(s)、javascript:、vbscript:、file:、blob: 等一律替换为 `none`
/// （CSP 的 img-src 也仅 'self' data: blob:，与这里保持一致）。
fn is_safe_css_url(raw: &str) -> bool {
    let norm = normalize_css_url(raw);
    let lower = norm.to_ascii_lowercase();
    if lower.is_empty() || lower.starts_with('#') {
        return true;
    }
    if lower.starts_with("//") {
        // 协议相对 URL 也是远程地址
        return false;
    }
    if let Some(colon) = lower.find(':') {
        let before = &lower[..colon];
        if !before.contains('/') && !before.contains('?') && !before.contains('#') {
            return match before {
                "data" => is_safe_data_url(&lower[colon + 1..]),
                // javascript: / vbscript: / file: / blob: / http: / https: … 一律拒绝
                _ => false,
            };
        }
    }
    // 没有 scheme 的相对 URL 按原样保留（解析到应用 origin，受 CSP 'self' 约束）。
    true
}

/// 净化一段 CSS（`<style>` 文本或 `style` 属性值）。
///
/// * 删除注释（替换为空格，避免 `@im/**/port` 拼接出 at-rule）；
/// * 删除整条 `@import`（含 CSS 转义混淆）；
/// * `url(...)` 中不安全的 scheme 替换为 `none`；
/// * 所有 `<` 转义为 `\3c `，让 CSS 文本永远无法闭合 `<style>`。
pub(crate) fn sanitize_css(css: &str) -> String {
    if css.len() > MAX_STYLE_BYTES {
        return String::new();
    }
    // 词典 CSS 常从外部样式表原样搬来，开头可能带 BOM 与 @charset。
    // 内嵌 <style> 中的 @charset 不是合法的文档级编码声明，且会让紧随其后的
    // 第一条规则（常为 margin/padding reset）被浏览器丢弃，导致整段异常留白。
    let css = css.strip_prefix('\u{feff}').unwrap_or(css);
    let bytes = css.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len + 16);
    let mut i = 0usize;
    while i < len {
        let b = bytes[i];
        // 注释 → 单个空格
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            match css[i + 2..].find("*/") {
                Some(e) => {
                    i = i + 2 + e + 2;
                    out.push(' ');
                }
                None => break,
            }
            continue;
        }
        // 字符串原样复制（字符串里的 javascript: 不是 URL 请求）
        if b == b'"' || b == b'\'' {
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b {
                    i += 1;
                    break;
                }
                i += 1;
            }
            let stop = i.min(len);
            out.push_str(&css[start..stop]);
            continue;
        }
        if b == b'@' {
            let (name, next) = read_css_ident(css, i + 1);
            if name.eq_ignore_ascii_case("import") || name.eq_ignore_ascii_case("charset") {
                i = skip_at_rule(css, next);
                continue;
            }
            out.push('@');
            i += 1;
            continue;
        }
        if is_css_ident_start(b) {
            let (name, next) = read_css_ident(css, i);
            if next < len && bytes[next] == b'(' && name.eq_ignore_ascii_case("url") {
                let mut j = next + 1;
                let mut quote: Option<u8> = None;
                while j < len {
                    let c = bytes[j];
                    if let Some(q) = quote {
                        if c == b'\\' {
                            j += 2;
                            continue;
                        }
                        if c == q {
                            quote = None;
                        }
                        j += 1;
                        continue;
                    }
                    if c == b'"' || c == b'\'' {
                        quote = Some(c);
                        j += 1;
                        continue;
                    }
                    if c == b')' {
                        j += 1;
                        break;
                    }
                    j += 1;
                }
                let end = j.min(len);
                let inner_end = if end > next + 1 && bytes[end - 1] == b')' {
                    end - 1
                } else {
                    end
                };
                let inner = css[next + 1..inner_end].trim();
                let inner = trim_matching_quotes(inner);
                if is_safe_css_url(inner) {
                    out.push_str(&css[i..end]);
                } else {
                    out.push_str("none");
                }
                i = end;
                continue;
            }
            let stop = next.min(len);
            if stop <= i {
                if let Some(ch) = css[i..].chars().next() {
                    out.push(ch);
                    i += ch.len_utf8();
                } else {
                    break;
                }
            } else {
                out.push_str(&css[i..stop]);
                i = stop;
            }
            continue;
        }
        match css[i..].chars().next() {
            Some(ch) => {
                out.push(ch);
                i += ch.len_utf8();
            }
            None => break,
        }
    }
    // 防 `</style>` 逃逸：CSS 里所有 `<` 都改写成转义序列（渲染结果不变）。
    out.replace('<', "\\3c ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(html: &str) -> String {
        sanitize_fragment(html)
    }

    fn is_safe_vocab_command(cmd: &str) -> bool {
        vocab_command_method(cmd).is_some()
    }

    #[test]
    fn strips_scripts_handlers_and_dangerous_tags() {
        let html = r#"<p onclick="alert(1)">hi</p><script>alert('x')</script><img src="x.png" onerror="alert(2)"><iframe src="https://evil.example"></iframe><object data="x"></object><embed src="x"><form action="https://evil.example"><input name="q"><button formaction="javascript:alert(1)">go</button></form><a href="javascript:alert(3)">bad</a><div srcdoc="<script>alert(4)</script>">d</div><svg onload="alert(5)"></svg><p onmouseover="alert(6)">m</p>"#;
        let out = clean(html);
        for forbidden in [
            "<script",
            "alert(",
            "onerror",
            "onload",
            "onmouseover",
            "onclick",
            "javascript:",
            "<iframe",
            "<object",
            "<embed",
            "<form",
            "<input",
            "srcdoc",
            "<svg",
        ] {
            assert!(!out.contains(forbidden), "不应包含 {forbidden:?}：{out}");
        }
        assert!(out.contains("hi"), "正文保留：{out}");
        assert!(out.contains("bad"), "链接文本保留：{out}");
    }

    #[test]
    fn preserves_dict_markup_classes_ids_links_images_tables() {
        let html = r##"<div id="entry-1" class="entry h"><a href="entry://flower">flower</a><a href="#top">top</a><img src="data:image/png;base64,AA==" alt="pic" width="16" height="16"><table class="t"><tr class="r"><td colspan="2" style="color: red">cell</td></tr></table><span class="phon-gb">/ˈflaʊəʳ/</span></div>"##;
        let out = clean(html);
        assert!(out.contains(r#"id="entry-1""#), "{out}");
        assert!(out.contains("class=\"entry h\""), "{out}");
        assert!(out.contains(r#"href="entry://flower""#), "{out}");
        assert!(out.contains(r##"href="#top""##), "{out}");
        assert!(out.contains("data:image/png;base64,AA=="), "{out}");
        assert!(out.contains("<table"), "{out}");
        assert!(out.contains("<td"), "{out}");
        assert!(out.contains("colspan=\"2\""), "{out}");
        assert!(
            out.contains("color: red") || out.contains("color:red"),
            "{out}"
        );
        assert!(out.contains("phon-gb"), "{out}");
    }

    #[test]
    fn preserves_entry_links_with_spaces_ampersands_and_unicode() {
        let html = r##"<a href="entry://&000_Flowers - general words">thesaurus</a><a href="entry://in the flower of somebody's youth">idiom</a><a href="entry://flower%20of%20something">already encoded</a><a href="entry://中文 词">unicode</a><a href="entry://rose#rose__2__a">fragment</a><a href="entry://word%23literal">encoded hash</a><a href="ENTRY://Flower#Top">case</a>"##;
        let out = clean(html);
        assert!(
            out.contains(r#"href="entry://%26000_Flowers%20-%20general%20words""#),
            "{out}"
        );
        assert!(
            out.contains(r#"href="entry://in%20the%20flower%20of%20somebody%27s%20youth""#),
            "{out}"
        );
        assert!(
            out.contains(r#"href="entry://flower%20of%20something""#),
            "已编码的 %20 不应二次编码：{out}"
        );
        assert!(
            out.contains(r#"href="entry://%E4%B8%AD%E6%96%87%20%E8%AF%8D""#),
            "{out}"
        );
        assert!(
            out.contains(r#"href="entry://rose#rose__2__a""#),
            "原始 # 应保留为锚点分隔符：{out}"
        );
        assert!(
            out.contains(r#"href="entry://word%23literal""#),
            "已编码的 %23 应继续表示字面 #：{out}"
        );
        assert!(
            out.contains(r#"href="entry://Flower#Top""#),
            "大小写不规范的 entry scheme 应规范为小写：{out}"
        );
        assert!(out.contains(">thesaurus</a>"), "链接文字保留：{out}");
        assert_eq!(
            encode_entry_href_target("flower%20of%20something"),
            "flower%20of%20something"
        );
        assert_eq!(
            encode_entry_href_target("100% done & more"),
            "100%25%20done%20%26%20more"
        );
        assert_eq!(
            encode_entry_href_target("rose#rose__2__a"),
            "rose#rose__2__a"
        );
        assert_eq!(encode_entry_href_target("word%23literal"), "word%23literal");
    }

    #[test]
    fn preserves_odecn_wfl_rank_frequency_widget() {
        let html = r#"<div class="ODECN"><ranks><ri onclick='this.nextSibling.style.display="block"'><sp>N</sp><ra>1494</ra><frq>27265</frq></ri><dp onclick='this.style.display="none"'><cpt>flower</cpt><t><h>Spoken</h><itb><it><in style="height:9.1%;">.</in></it></itb><ib>2067</ib></t></dp></ranks></div>"#;
        let out = clean(html);
        for tag in [
            "ranks", "ri", "sp", "ra", "frq", "dp", "cpt", "t", "h", "itb", "it", "in", "ib",
        ] {
            assert!(
                out.contains(&format!("<{tag}")),
                "应保留 <{tag}> 标签：{out}"
            );
        }
        assert!(out.contains("<ra>1494</ra>"), "{out}");
        assert!(out.contains("<frq>27265</frq>"), "{out}");
        assert!(out.contains("<ib>2067</ib>"), "{out}");
        assert!(!out.contains("onclick"), "原内联事件不应进入 DOM：{out}");
    }

    #[test]
    fn preserves_ocd_collocation_group_and_punctuation_tags() {
        for tag in OCD_COLLOCATION_TAGS {
            let out = clean(&format!("<div><{tag}>x</{tag}></div>"));
            assert!(
                out.contains(&format!("<{tag}")),
                "牛津搭配词典自定义标签 <{tag}> 不应被拆掉：{out}"
            );
        }
        let html = r#"<entry class="ocd"><h>flower</h><p-blk><p>noun</p></p-blk><sl-g-list><sl-g-preview>ADJECTIVE</sl-g-preview><sl-g-hw>FLOWERS</sl-g-hw></sl-g-list><sl-g-blk><sl-g-head>ADJECTIVE</sl-g-head><sl-g><sb-g sb="a"><cl><SHUZI>➤</SHUZI>bright<note-blk nt="etc">, <etcnote>etc.</etcnote></note-blk><chn1>鲜艳的</chn1></cl></sb-g><sb-g sb="g"><dian>▸</dian><x-blk><x>What beautiful flowers!<chn>多美的花儿呀！</chn></x></x-blk></sb-g></sl-g></sl-g-blk></entry>"#;
        let out = clean(html);
        for fragment in [
            "<sl-g-list>",
            "<sl-g-blk",
            "<sl-g-head>ADJECTIVE</sl-g-head>",
            "<sb-g sb=\"g\">",
            "<note-blk nt=\"etc\">",
            "<etcnote>etc.</etcnote>",
            "<chn1>鲜艳的</chn1>",
            "<dian>▸</dian>",
            "<x-blk>",
            "<x>What beautiful flowers!",
            "<chn>多美的花儿呀！</chn>",
        ] {
            assert!(out.contains(fragment), "搭配结构应保留 {fragment:?}：{out}");
        }
    }

    #[test]
    fn preserves_rainbow_collocation_structure_and_xhtml_break() {
        for tag in RAINBOW_COLLOCATION_TAGS {
            let out = clean(&format!("<div><{tag}>x</{tag}></div>"));
            assert!(
                out.contains(&format!("<{tag}")),
                "彩虹版搭配词典标签 <{tag}> 不应被拆掉：{out}"
            );
        }
        for attr in RAINBOW_SEMANTIC_ATTRIBUTES {
            let out = clean(&format!(r#"<div {attr}="y">x</div>"#));
            assert!(
                out.contains(&format!(r#"{attr}="y""#)),
                "彩虹版 CSS 属性 {attr} 不应被丢弃：{out}"
            );
        }
        let html = r#"<sl-g-blk sl="adj"><id-g><sl-g-head>ADJECTIVE</sl-g-head><sl-g><sb-g sb="a"><cl><shuzi>➤</shuzi>beautiful<chn1>美丽的花</chn1></cl><x-blk eid="x29"><xsymb>◇</xsymb><x eid="x29">What beautiful flowers!<xhtml:br/><chn>多美的花儿呀！</chn></x></x-blk></sb-g></sl-g></id-g></sl-g-blk>"#;
        let out = clean(html);
        assert!(out.contains("<sl-g-blk sl=\"adj\">"), "{out}");
        assert!(out.contains("<sl-g-head>ADJECTIVE</sl-g-head>"), "{out}");
        assert!(out.contains("<sb-g sb=\"a\">"), "{out}");
        assert!(out.contains("<shuzi>➤</shuzi>beautiful"), "{out}");
        assert!(out.contains("<chn1>美丽的花</chn1>"), "{out}");
        assert!(out.contains("<x-blk eid=\"x29\">"), "{out}");
        assert!(out.contains("<xsymb>◇</xsymb>"), "{out}");
        assert!(
            !out.contains("xhtml:br"),
            "命名空间换行必须转成普通 <br>：{out}"
        );
        assert!(
            out.contains("What beautiful flowers!<br><chn>多美的花儿呀！</chn>"),
            "{out}"
        );
    }

    #[test]
    fn keeps_style_content_and_safe_urls() {
        let html = r#"<style>.a > .b { color: red; background: url("data:image/png;base64,AA=="); }</style><span class="a">x</span>"#;
        let out = clean(html);
        assert!(out.contains("<style>"), "{out}");
        assert!(
            out.contains(".a > .b"),
            "style 里的 > 不应被转义破坏：{out}"
        );
        assert!(out.contains("color: red"), "{out}");
        assert!(out.contains("data:image/png;base64,AA=="), "{out}");
    }

    #[test]
    fn strips_import_and_dangerous_css_urls() {
        let css = "@import url('https://evil.example/x.css'); @import \"//evil.example/y.css\"; .a { color: red; background: url(javascript:alert(1)); mask: url(  'vbscript:foo'  ); } .b { background-image: url(data:text/html,<script>alert(2)</script>); } .c { color: blue; }";
        let out = sanitize_css(css);
        assert!(!out.to_ascii_lowercase().contains("@import"), "{out}");
        assert!(!out.contains("javascript:"), "{out}");
        assert!(!out.contains("vbscript:"), "{out}");
        assert!(!out.contains("text/html"), "{out}");
        assert!(!out.contains("evil.example"), "{out}");
        assert!(out.contains("color: red"), "{out}");
        assert!(out.contains("color: blue"), "{out}");
    }

    #[test]
    fn import_obfuscated_with_escape_or_comment_is_neutralized() {
        // 转义混淆仍会被识别为 @import 并删除
        let esc = "@\\69 mport url(https://evil.example/a.css); .a{color:red}";
        let out = sanitize_css(esc);
        assert!(!out.to_ascii_lowercase().contains("import"), "{out}");
        assert!(!out.contains("evil.example"), "{out}");
        assert!(out.contains("color:red"), "{out}");
        // 注释把 at-keyword 拆开：注释替换为空格，不能拼回 @import
        let commented = "@im/**/port url(https://evil.example/a.css); .a{color:red}";
        let out2 = sanitize_css(commented);
        assert!(!out2.to_ascii_lowercase().contains("@import"), "{out2}");
        assert!(out2.contains("color:red"), "{out2}");
        // 转义混淆的 url( 也会被识别
        let url_esc = ".a{background:url(\\6a avascript:alert(1))}";
        let out3 = sanitize_css(url_esc);
        assert!(!out3.to_ascii_lowercase().contains("javascript:"), "{out3}");
    }

    #[test]
    fn style_text_cannot_close_its_element() {
        // 直接尝试闭合 style 并注入脚本：HTML 解析上 </style> 会是真正的结束标签，
        // 后面的 <script> 被 ammonia 丢弃。
        let html = "<style>.a{color:red}</style><script>alert(1)</script><p>ok</p>";
        let out = clean(html);
        assert!(!out.contains("<script"), "{out}");
        assert!(!out.contains("alert(1)"), "{out}");
        assert!(out.contains("color:red"), "{out}");
        assert!(out.contains("ok"), "{out}");

        // 在 CSS 字符串里放 </style>…：sanitize_css 会把 `<` 转义，输出里绝不存在
        // 位于 <style> 内部的字面 `</style`。
        let tricky =
            "<style>p{background:url(\"x</style><script>alert(1)</script>\")}</style><p>ok</p>";
        let out2 = clean(tricky);
        assert!(!out2.contains("<script"), "{out2}");
        assert!(!out2.contains("alert(1)"), "{out2}");
        if let Some(start) = out2.find("<style>") {
            if let Some(end) = out2[start..].find("</style>") {
                let inner = &out2[start + 7..start + end];
                assert!(
                    !inner.contains("</style"),
                    "style 内部不能出现闭合标签：{inner}"
                );
            }
        }
        assert!(out2.contains("ok"), "{out2}");
    }

    #[test]
    fn unsafe_style_attr_is_filtered() {
        let out = clean(
            r#"<span style="color:red; background:url(javascript:alert(1)); behavior:url(x.htc); expression(alert(2))">x</span>"#,
        );
        assert!(out.contains("color:red"), "{out}");
        assert!(!out.contains("javascript:"), "{out}");
        assert!(!out.contains("alert(1)"), "{out}");
    }

    #[test]
    fn converts_safe_vocab_onclick_to_data_attribute() {
        let out = clean(
            r#"<span class="h" onclick="v0r.h(this,0)">head</span><a onclick="v0r.l(this,'F/a b')">l</a><img src="p.png" onclick="v0r.v(this,'F/x')">"#,
        );
        assert!(
            out.contains(r#"data-pd-vocab-click="v0r.h(this,0)""#),
            "{out}"
        );
        assert!(
            out.contains(r#"data-pd-vocab-click="v0r.l(this,'F/a b')""#),
            "{out}"
        );
        // v0r.v 是明确的发音入口：不再作为通用 vocab-click，改为静态发音标记。
        assert!(out.contains(r#"data-pd-pronounce="1""#), "{out}");
        assert!(!out.contains("v0r.v("), "{out}");
        assert!(!out.contains("onclick"), "{out}");
        for name in ["o", "b", "l", "n", "p", "c", "e", "g", "x"] {
            let html = format!(r#"<span onclick="v0r.{name}(this,0)">x</span>"#);
            let out = clean(&html);
            assert!(
                out.contains(&format!(r#"data-pd-vocab-click="v0r.{name}(this,0)""#)),
                "{name}: {out}"
            );
        }
        // 单引号属性写法与实体编码也能识别
        let out2 = clean("<span onclick='v0r.h(this,0)'>x</span>");
        assert!(
            out2.contains(r#"data-pd-vocab-click="v0r.h(this,0)""#),
            "{out2}"
        );
        let out3 = clean(r#"<span onclick="v0r.h(this,&quot;x&quot;)">x</span>"#);
        assert!(out3.contains("data-pd-vocab-click="), "{out3}");
        assert!(!out3.contains("onclick"), "{out3}");
    }

    #[test]
    fn img_onclick_only_pronounces_for_explicit_handlers_and_unknown_is_dropped() {
        let out = clean(
            r#"<img src="p.png" onclick="playSound(1)"><img src="q.png" onclick="v0r.zz(this)"><div onclick="alert(1)">d</div><span onclick="v0r.h(this,0);alert(1)">s</span><span onclick="v0r.z(this)">z</span><img src="r.png" onclick="doSomething()">"#,
        );
        assert!(out.contains(r#"data-pd-pronounce="1""#), "{out}");
        assert!(!out.contains("onclick"), "{out}");
        assert!(!out.contains("playSound"), "{out}");
        assert!(!out.contains("alert("), "{out}");
        assert!(!out.contains("v0r.zz"), "{out}");
        assert!(!out.contains("v0r.z("), "{out}");
        assert!(!out.contains("doSomething"), "{out}");
        assert!(
            !out.contains("data-pd-vocab-click"),
            "非白名单命令不应转换：{out}"
        );
        // 只有明确发音 handler 的 p.png 会得到发音标记；未知 handler 不再误判。
        assert_eq!(out.matches("data-pd-pronounce").count(), 1, "{out}");
        assert!(out.contains("<img src=\"r.png\""), "图片本身应保留：{out}");
    }

    #[test]
    fn img_onclick_distinguishes_pronunciation_vocab_and_dict_actions() {
        let out = clean(
            r#"<img src="a.png" onclick="v0r.v(this,'F/x')"><img src="b.png" onclick="v0r.x(this)" class="i_"><img src="c.png" onclick="toggleImg(this)"><img src="d.png" onclick="this.style.display='none';this.previousSibling.style.display='block'"><img src="e.png" onclick="this.style.display=&quot;none&quot;;this.nextSibling.nextSibling.style.display=&quot;block&quot;;"><span class="h" onclick="v0r.h(this,0)">h</span>"#,
        );
        assert_eq!(out.matches(r#"data-pd-pronounce="1""#).count(), 1, "{out}");
        assert!(
            out.contains(r#"data-pd-vocab-click="v0r.x(this)""#),
            "{out}"
        );
        assert!(
            out.contains(r#"data-pd-vocab-click="v0r.h(this,0)""#),
            "{out}"
        );
        assert!(
            out.contains(r#"data-pd-dict-action="toggle-image""#),
            "{out}"
        );
        assert!(
            out.contains(r#"data-pd-dict-action="show-previous-image""#),
            "{out}"
        );
        assert!(
            out.contains(r#"data-pd-dict-action="show-next-image""#),
            "{out}"
        );
        assert!(!out.contains("onclick"), "{out}");
    }

    #[test]
    fn pronunciation_hint_only_marks_explicit_handler_or_class_tokens() {
        let out = clean(
            r#"<img class="icon-speak-uk" src="a.png" onclick="unknownFn(this)"><img class="display" src="b.png" onclick="unknownFn(this)"><img src="c.png" onclick="speakWord(this);"><span class="pron" src="d.png" onclick="unknownFn(this)">p</span>"#,
        );
        assert_eq!(out.matches(r#"data-pd-pronounce="1""#).count(), 3, "{out}");
        assert!(out.contains("class=\"display\""), "{out}");
        assert!(!out.contains("unknownFn"), "{out}");
        assert!(!out.contains("speakWord"), "{out}");
        assert!(!out.contains("onclick"), "{out}");
    }

    #[test]
    fn svg_mathml_reserved_names_are_safely_aliased_without_losing_text() {
        let out = clean(
            r#"<symbol type="key">🔑</symbol><use>u</use><exp>~</exp><or>either</or><PdOr>not-aliased</PdOr>"#,
        );
        assert!(out.contains(r#"<symbol type="key">🔑</symbol>"#), "{out}");
        assert!(out.contains("<use>u</use>"), "{out}");
        assert!(out.contains("<exp>~</exp>"), "{out}");
        assert!(out.contains("<or>either</or>"), "{out}");
        for gone in ["<pd-symbol", "<pd-use", "<pd-exp", "<pd-or"] {
            assert!(
                !out.contains(gone),
                "临时别名不应出现在最终 HTML：{gone}: {out}"
            );
        }
        assert!(!out.contains("<pdor"), "其它自定义标签仍被丢弃：{out}");
        assert!(out.contains("not-aliased"), "{out}");
    }

    #[test]
    fn fixed_dict_action_commands_are_mapped_to_static_action_names() {
        let cases = [
            ("toggle(this)", "toggle"),
            ("showAtLink(this)", "show-at-link"),
            ("toggleImg(this)", "toggle-image"),
            ("toggle_active(this);", "toggle-active"),
            ("toggle_enlarger(this);", "toggle-enlarger"),
            ("toggle_hide(this)", "toggle-hide"),
            ("toggle_infl(this)", "toggle-infl"),
            ("expand_big(this)", "expand-big"),
            ("expand_thumb(this)", "expand-thumb"),
            ("js_display(this,0)", "show-tab-0"),
            ("js_display(this,1)", "show-tab-1"),
            ("js_display(this,2)", "show-tab-2"),
            ("js_display(this,3)", "show-tab-3"),
        ];
        for (command, action) in cases {
            let html = format!(r#"<span onclick="{command}">x</span>"#);
            let out = clean(&html);
            assert!(
                out.contains(&format!(r#"data-pd-dict-action="{action}""#)),
                "{command}: {out}"
            );
            assert!(!out.contains("onclick"), "{command}: {out}");
        }
        // 未知命令、拼接语句、大小写/前缀变化都不能被猜成 action。
        for bad in [
            "toggle(this);alert(1)",
            "showAtLink(this) + 1",
            "toggleImg()",
            "toggle_other(this)",
            "window.toggle(this)",
            "v0r.toggle(this)",
            "js_display(this,4)",
            "js_display(this,0);alert(1)",
            "js_display(other,0)",
        ] {
            let html = format!(r#"<img src="x.png" onclick="{bad}">"#);
            let out = clean(&html);
            assert!(!out.contains("data-pd-dict-action"), "{bad}: {out}");
            assert!(!out.contains("data-pd-pronounce"), "{bad}: {out}");
            assert!(!out.contains("data-pd-vocab-click"), "{bad}: {out}");
            assert!(!out.contains("onclick"), "{bad}: {out}");
        }
    }

    #[test]
    fn safe_semantic_tags_and_attributes_survive() {
        let out = clean(
            r#"<span onclick="toggle_enlarger(this);"><div id="ox-enlarge" onclick="toggle_active(this);"><a class="topic"><img class="fullsize" src="data:image/png;base64,AA=="><img class="thumb" src="data:image/png;base64,AA=="></a></div></span><defT><chn>苹果</chn></defT><xT><chn>例句翻译</chn></xT><audio-wr><audio-gb></audio-gb><audio-us></audio-us></audio-wr><O10></O10><x-g-blk><x-wr></x-wr><x>an <xhtml:a href="x:apple">apple</xhtml:a><xhtml:br><chn>苹果</chn></x></x-g-blk><x-gs></x-gs><top-g><pos onclick="toggle_infl(this)">verb</pos><xhtml:ol start="1"><xhtml:li>one</xhtml:li></xhtml:ol></top-g><starr>example</starr><fieldset class="a"><legend>CHOOSE</legend><label for="switch_cn"><input id="switch_cn" type="checkbox"><span class="slider round"></span></label><input type="text" id="bad"><input type="submit" id="bad2"></fieldset><div class="word" idd="1" unbox="extra_examples" htag="ul" xt="see" showid="img1"><span id="x" nattr="at-link" hclass="h">x</span><a class="ldoce-show-image" src="data:image/png;base64,AA==" showid="img1">show</a><unbox type="colloc"><ex>example</ex><com>compare</com><c>c</c></unbox></div>"#,
        );
        for tag in [
            "<chn",
            "<deft",
            "<xt",
            "<audio-wr",
            "<audio-gb",
            "<audio-us",
            "<o10",
            "<x-g-blk",
            "<x-gs",
            "<x-wr",
            "<x>",
            "<xhtml:a",
            "<xhtml:br",
            "<xhtml:ol",
            "<top-g",
            "<pos",
            "<starr",
            "<fieldset",
            "<legend",
            "<label",
            "<input",
            "<unbox",
            "<ex",
            "<com",
            "<c>",
        ] {
            assert!(out.contains(tag), "应保留标签 {tag:?}：{out}");
        }
        for attr in [
            "idd=\"1\"",
            "unbox=\"extra_examples\"",
            "htag=\"ul\"",
            "xt=\"see\"",
            "showid=\"img1\"",
            "nattr=\"at-link\"",
            "hclass=\"h\"",
            "type=\"checkbox\"",
        ] {
            assert!(out.contains(attr), "应保留属性 {attr}：{out}");
        }
        assert!(out.contains(r#"href="x:apple""#), "{out}");
        assert!(out.contains("苹果"), "{out}");
        assert!(out.contains("例句翻译"), "{out}");
        assert!(
            out.contains(r#"data-pd-dict-action="toggle-enlarger""#),
            "{out}"
        );
        assert!(
            out.contains(r#"data-pd-dict-action="toggle-active""#),
            "{out}"
        );
        assert!(
            out.contains(r#"data-pd-dict-action="toggle-infl""#),
            "{out}"
        );
        // 非 checkbox 的 input 整标签丢弃，合法 checkbox 保留。
        assert!(!out.contains("id=\"bad\""), "{out}");
        assert!(!out.contains("id=\"bad2\""), "{out}");
        assert_eq!(out.matches("<input").count(), 1, "{out}");
    }

    #[test]
    fn reverse_lookup_table_group_tags_survive_without_reviving_inline_markers() {
        let out = clean(
            r#"<span class="hw">花<hw></span><span class="cx">noun<cx></span><ct><span class="en"><a href="entry://flower">flower</a><en></span><span class="cn">花；开花植物<cn></span></ct><dct><span class="en">spend<en></span><span class="cn"><span class="lya"><lal>【</lal>植物<lar>】</lar><lya></span>花<span class="abc">花<abc></span><cn></span></dct><span class="lhw">花<lhw></span><lct><span class="lcn">极小的<span class="hla">花<hla></span><lcn></span><span class="len">a tiny flower<len></span></lct>"#,
        );
        for tag in ["ct", "dct", "lct", "lal", "lar"] {
            assert!(
                out.contains(&format!("<{tag}")),
                "缺少分组标签 {tag}: {out}"
            );
            assert!(
                out.contains(&format!("</{tag}>")),
                "分组标签 {tag} 没有正确闭合: {out}"
            );
        }
        // 这些只是词典内联标记（实际靠 class 命中样式），不能变成额外元素。
        for marker in ["hw", "cx", "cn", "lya", "abc", "hla", "lcn", "len"] {
            assert!(
                !out.contains(&format!("<{marker}>")),
                "内联标记 {marker} 不应保留为元素: {out}"
            );
        }
        assert!(out.contains("class=\"en\""), "{out}");
        assert!(out.contains("class=\"abc\""), "{out}");
        assert!(out.contains("【") && out.contains("植物"), "{out}");
    }

    #[test]
    fn cdepe_layout_wrappers_and_accordion_state_survive_without_scripts() {
        let out = clean(
            r#"<body-content class="cdepe"><amp-accordion disable-session-states><section expanded><header class="ca_h daccord_h">More examples</header><div class="ca_b"><span class="zh">更多例句</span></div></section></amp-accordion><script src="cdepe.js"></script></body-content>"#,
        );
        assert!(out.contains(r#"<body-content class="cdepe">"#), "{out}");
        assert!(out.contains("<amp-accordion"), "{out}");
        assert!(out.contains("<section expanded"), "{out}");
        assert!(out.contains(r#"class="ca_b""#), "{out}");
        assert!(out.contains("更多例句"), "{out}");
        assert!(!out.contains("<script"), "{out}");
        assert!(!out.contains("cdepe.js"), "{out}");
    }

    #[test]
    fn lasd5_semantic_tags_and_css_attribute_survive() {
        let out = clean(
            r#"<div class="LASD A1 ox"><Entry><Head><HWD><BASE>flower</BASE><INFLX>flowers</INFLX></HWD><HYPHENATION>flower</HYPHENATION><HOMNUM>1</HOMNUM><PronCodes><PRON>ˈflaʊə</PRON><AMEVARPRON>-ər</AMEVARPRON></PronCodes><ILLUSTRATION height="400" width="400"></ILLUSTRATION><EXAMPLE as_filter="|3|"><BASE>a tree</BASE><span class="ch_exa LASD4">一棵树</span></EXAMPLE></Head><Sense><def as_filter="|2|">a plant</def><collocate>wild flowers</collocate><collexa>example sentence</collexa><collgloss>wild</collgloss><defbold>bold</defbold></Sense><tail><collobox><secheading>COLLOCATIONS</secheading><colloexa>example</colloexa></collobox><lexubox>usage</lexubox><thesbox><thesexa>thesaurus</thesexa><thesref>ref</thesref></thesbox></tail></Entry><script>alert(1)</script></div>"#,
        );
        for tag in [
            "<entry>",
            "<hwd>",
            "<inflx>",
            "<hyphenation>",
            "<homnum>",
            "<proncodes>",
            "<amevarpron>",
            "<illustration",
            "<example",
            "<sense>",
            "<tail>",
            "<collobox>",
            "<secheading>",
            "<colloexa>",
            "<lexubox>",
            "<thesbox>",
            "<thesexa>",
            "<thesref>",
            "<collocate>",
            "<collexa>",
            "<collgloss>",
            "<defbold>",
        ] {
            assert!(out.contains(tag), "应保留 {tag}：{out}");
        }
        assert!(out.contains(r#"as_filter="|3|""#), "{out}");
        assert!(out.contains(r#"as_filter="|2|""#), "{out}");
        assert!(!out.contains("<script"), "{out}");
        assert!(!out.contains("alert(1)"), "{out}");
    }

    #[test]
    fn oaldpe_semantic_tags_preserve_audio_chinese_and_collapsible_markup() {
        let out = clean(
            r#"<body-content class="oaldpe"><div class="oald"><span class="box_title"><div class="text_title">Homophones</div><unboxx><chn class="simple">同音词</chn><chn class="traditional">同音詞</chn></unboxx><span class="closed">flour | flower</span></span><span class="body"><span class="unx">a sentence<oald>中文</oald><leon>译名</leon></span><ubx><chn class="simple">词源</chn></ubx><labelx><chn class="simple">标签</chn></labelx><dtxtx><chn class="simple">说明</chn></dtxtx></span></div><example-audio><a class="audio_uk" href="sound://x.ogg"></a></example-audio><example-audio-ai><a class="audio_us" href="placeholder"></a></example-audio-ai><pnc class="heading">说明</pnc><p-g><p>usage</p></p-g><phon_label>label</phon_label><phons_br>phon</phons_br><phons_n_am>phon</phons_n_am><phons_we>phon</phons_we><jumplink>Idioms</jumplink><uset>use</uset><st>stress</st><z>note</z></div><script>alert(1)</script></body-content>"#,
        );
        for tag in [
            "<example-audio>",
            "<example-audio-ai>",
            "<oald>",
            "<unboxx>",
            "<leon>",
            "<ubx>",
            "<labelx>",
            "<dtxtx>",
            "<p-g>",
            "<phon_label>",
            "<phons_br>",
            "<phons_n_am>",
            "<phons_we>",
            "<pnc",
            "<jumplink>",
            "<uset>",
            "<st>",
            "<z>",
        ] {
            assert!(out.contains(tag), "应保留 {tag}：{out}");
        }
        assert!(out.contains(r#"<body-content class="oaldpe">"#), "{out}");
        assert!(out.contains(r#"<div class="oald">"#), "{out}");
        assert!(out.contains("同音词"), "{out}");
        assert!(out.contains(r#"href="sound://x.ogg""#), "{out}");
        assert!(!out.contains("<script"), "{out}");
        assert!(!out.contains("alert(1)"), "{out}");
    }

    #[test]
    fn oaldpe_1110_root_custom_element_survives_sanitization() {
        let out = clean(
            r#"<oaldpe class="oaldpe"><div class="oald oald-entry-root"><span class="headword">flower</span></div><script>alert(1)</script></oaldpe>"#,
        );
        assert!(out.contains(r#"<oaldpe class="oaldpe">"#), "{out}");
        assert!(
            out.contains(r#"<div class="oald oald-entry-root">"#),
            "{out}"
        );
        assert!(!out.contains("<script"), "{out}");
        assert!(!out.contains("alert(1)"), "{out}");
    }

    #[test]
    fn new_semantic_tags_do_not_open_xss_or_form_boundaries() {
        let out = clean(
            r#"<defT onclick="alert(1)">x<script>alert(2)</script></defT><chn onmouseover="alert(3)">y</chn><xhtml:a href="javascript:alert(4)">bad</xhtml:a><xhtml:a href="d:word">word</xhtml:a><input type="checkbox" onclick="alert(5)" onchange="alert(6)" formaction="javascript:alert(7)" autofocus><input type="text" onfocus="alert(8)"><label for="x" onclick="alert(9)"><span>label</span></label><iframe src="https://evil.example"></iframe><object data="x"></object><embed src="x"><form action="https://evil.example"><button formaction="javascript:alert(10)">go</button></form><style>@import url(javascript:alert(11));</style><img src="data:image/png;base64,AA==" onerror="alert(12)">"#,
        );
        for forbidden in [
            "<script",
            "alert(",
            "onclick",
            "onmouseover",
            "onchange",
            "onfocus",
            "onerror",
            "javascript:",
            "autofocus",
            "formaction",
            "<iframe",
            "<object",
            "<embed",
            "<form",
            "<button",
            "type=\"text\"",
            "@import",
        ] {
            assert!(!out.contains(forbidden), "不应包含 {forbidden:?}：{out}");
        }
        assert!(out.contains("<deft"), "{out}");
        assert!(out.contains("<chn"), "{out}");
        assert!(out.contains(r#"href="d:word""#), "{out}");
        assert!(out.contains(r#"type="checkbox""#), "{out}");
        assert!(out.contains("<label"), "{out}");
        assert!(out.contains("<img"), "{out}");
        let only_xhtml = clean(
            r#"<a href="help:foo">a</a><img src="d:x.png"><xhtml:a href="help:foo">x</xhtml:a>"#,
        );
        assert!(
            !only_xhtml.contains(r#"<a href="help:foo""#),
            "{only_xhtml}"
        );
        assert!(!only_xhtml.contains(r#"src="d:x.png""#), "{only_xhtml}");
        assert!(
            only_xhtml.contains(r#"<xhtml:a href="help:foo">"#),
            "{only_xhtml}"
        );
    }

    #[test]
    fn direct_data_pd_attributes_from_dictionary_are_dropped() {
        let out = clean(
            r#"<span data-pd-vocab-click="v0r.h(this,0)" data-pd-pronounce="1" data-pd-dict-action="toggle-image">x</span><img src="p.png" onclick="v0r.h(this,0)" data-pd-vocab-click="v0r.o(this)" data-pd-dict-action="expand-big">"#,
        );
        // 原文直接写的副本被删除，只留下由 onclick 改写来的
        assert_eq!(out.matches("data-pd-vocab-click").count(), 1, "{out}");
        assert!(
            out.contains(r#"data-pd-vocab-click="v0r.h(this,0)""#),
            "{out}"
        );
        assert!(!out.contains("v0r.o(this)"), "{out}");
        assert!(!out.contains("data-pd-pronounce"), "{out}");
        assert!(!out.contains("data-pd-dict-action"), "{out}");
        assert!(!out.contains("toggle-image"), "{out}");
        assert!(!out.contains("expand-big"), "{out}");
    }

    #[test]
    fn onclick_inside_style_or_comment_is_not_rewritten_into_live_markup() {
        let html = r#"<!-- <span onclick="v0r.h(this,0)">x</span> --><style>/* <img onclick="v0r.h(this,0)"> */</style><p>t</p>"#;
        let out = clean(html);
        assert!(!out.contains("data-pd-vocab-click"), "{out}");
        assert!(!out.contains("onclick"), "{out}");
        assert!(!out.contains("<!--"), "注释应被 ammonia 去掉：{out}");
        assert!(out.contains("<p>t</p>"), "{out}");
    }

    #[test]
    fn onclick_in_attribute_value_or_text_is_not_a_real_attribute() {
        let html = r#"<div title="onclick='v0r.h(this,0)'">onclick="v0r.h(this,0)"</div>"#;
        let out = clean(html);
        assert!(out.contains("title="), "{out}");
        assert!(!out.contains("data-pd-vocab-click"), "{out}");
        assert!(
            out.contains("onclick="),
            "文本内容里的 onclick= 是纯文本：{out}"
        );
    }

    #[test]
    fn raw_text_handling_does_not_treat_script_content_as_tags() {
        let html = r#"<script>var a = "<img onclick='v0r.h(this,0)'>";</script><p>ok</p>"#;
        let out = clean(html);
        assert!(!out.contains("<script"), "{out}");
        assert!(!out.contains("data-pd-vocab-click"), "{out}");
        assert!(out.contains("<p>ok</p>"), "{out}");
    }

    #[test]
    fn keeps_font_tag_and_unicode_text() {
        let out = clean(r#"<font color="red" face="Arial">flower 花朵 /ˈflaʊəʳ/</font>"#);
        assert!(out.contains("<font"), "{out}");
        assert!(out.contains("color=\"red\""), "{out}");
        assert!(out.contains("花朵"), "{out}");
        assert!(out.contains("/ˈflaʊəʳ/"), "{out}");
    }

    #[test]
    fn target_blank_and_untrusted_extra_tags_are_dropped() {
        let out = clean(r#"<a href="https://example.com" target="_blank">x</a>"#);
        assert!(!out.contains("target="), "{out}");
        assert!(out.contains("href=\"https://example.com\""), "{out}");
        let out2 = clean("<marquee>m</marquee><base href=\"https://evil.example/\"><meta http-equiv=\"refresh\" content=\"0;url=https://evil.example\">");
        for bad in ["<marquee", "<base", "<meta", "http-equiv", "evil.example"] {
            assert!(!out2.contains(bad), "{bad}: {out2}");
        }
    }

    #[test]
    fn vocab_command_classifier_is_strict() {
        assert!(is_safe_vocab_command("v0r.h(this,0)"));
        assert!(is_safe_vocab_command("v0r.n(this)"));
        assert!(is_safe_vocab_command("v0r.x(this)"));
        assert!(is_safe_vocab_command("v0r.x()"));
        for bad in [
            "",
            "alert(1)",
            "v0r.h(this,0);alert(1)",
            "v0r.h (this,0)",
            "v0r.h(this,0",
            "v0r.h\nalert(1)",
            "window.v0r.h(this)",
            " v0r.h(this,0)",
        ] {
            assert!(!is_safe_vocab_command(bad), "应拒绝 {bad:?}");
        }
        assert!(!is_safe_vocab_command(&format!(
            "v0r.h(this,'{}')",
            "a".repeat(MAX_VOCAB_COMMAND_BYTES)
        )));
    }

    #[test]
    fn css_keeps_font_face_and_safe_relative_urls() {
        let css = "@font-face{font-family:icomoon;src:url(data:font/woff2;base64,AA==) format('woff2')} .a{background:url(images/x.png)} .b{background:url(https://cdn.example/x.png)} .c{background:url(#frag)} .d{background:url(//cdn.example/y.png)}";
        let out = sanitize_css(css);
        assert!(out.contains("@font-face"), "{out}");
        assert!(out.contains("data:font/woff2;base64,AA=="), "{out}");
        assert!(out.contains("url(images/x.png)"), "{out}");
        assert!(!out.contains("https://cdn.example/x.png"), "{out}");
        assert!(
            !out.contains("cdn.example"),
            "远程 URL 应被替换为 none：{out}"
        );
        assert!(out.contains("url(#frag)"), "{out}");
    }

    #[test]
    fn remote_image_sources_are_dropped_but_links_stay() {
        let out = clean(
            r#"<img src="https://cdn.example/x.png" alt="remote"><img src="//cdn.example/y.png"><img src="data:image/png;base64,AA=="><img src="local.png"><a href="https://example.com/page">link</a><video poster="https://cdn.example/p.jpg" src="https://cdn.example/v.mp4"></video><audio src="https://cdn.example/a.mp3"></audio>"#,
        );
        assert!(
            !out.contains("cdn.example"),
            "远程加载型 URL 应被剥离：{out}"
        );
        assert!(!out.contains("https://cdn.example"), "{out}");
        assert!(out.contains("data:image/png;base64,AA=="), "{out}");
        assert!(out.contains("local.png"), "相对(应用内)图片保留：{out}");
        assert!(
            out.contains(r#"href="https://example.com/page""#),
            "超链接保留：{out}"
        );
        assert!(out.contains("alt=\"remote\""), "{out}");
    }

    #[test]
    fn css_comments_are_replaced_not_deleted() {
        let out = sanitize_css(
            ".a{color:/* note */red} .b{background:/*x*/url(javascript:alert(1))} .c{background:url( javascript:alert(1) )}",
        );
        assert!(out.contains("color: red"), "{out}");
        assert!(!out.to_ascii_lowercase().contains("javascript:"), "{out}");
        // 注释把 at-keyword 拆开时不能在替换后拼回 @import
        let out2 = sanitize_css("@im/*x*/port url(https://evil.example/a.css); .a{color:red}");
        assert!(!out2.to_ascii_lowercase().contains("@import"), "{out2}");
        assert!(out2.contains("color:red"), "{out2}");
    }

    #[test]
    fn inline_style_bom_and_charset_are_removed_without_losing_first_rule() {
        let css = "\u{feff}@charset \"utf-8\";\np{margin:0;padding:0}.x{color:red}";
        let out = sanitize_css(css);
        assert!(!out.contains('\u{feff}'), "{out:?}");
        assert!(!out.to_ascii_lowercase().contains("@charset"), "{out:?}");
        assert!(out.contains("p{margin:0;padding:0}"), "{out:?}");
        assert!(out.contains(".x{color:red}"), "{out:?}");
        let html = clean(&format!("<style>{css}</style><p class=\"x\">ok</p>"));
        assert!(!html.contains("@charset"), "{html}");
        assert!(html.contains("p{margin:0;padding:0}"), "{html}");
        assert!(html.contains("<p class=\"x\">ok</p>"), "{html}");
    }

    #[test]
    fn css_escapes_less_than_in_all_positions() {
        let out = sanitize_css(".a{content:'</style><script>alert(1)</script>'}");
        assert!(!out.contains('<'), "{out}");
        assert!(!out.to_ascii_lowercase().contains("</style"), "{out}");
        assert!(out.contains("\\3c "), "{out}");
    }

    #[test]
    fn oversized_style_is_dropped() {
        let big = format!(".a{{content:'{}'}}", "x".repeat(MAX_STYLE_BYTES + 10));
        assert_eq!(sanitize_css(&big), "");
        let html = format!("<style>{big}</style><p>ok</p>");
        let out = clean(&html);
        assert!(out.contains("<p>ok</p>"), "{out}");
        assert!(!out.contains("content"), "{out}");
    }
}
