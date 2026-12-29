<p align="center">
  <img src="crates/pandadict-app/icons/128x128.png" width="112" height="112" alt="PandaDict 图标">
</p>

<h1 align="center">PandaDict · 熊猫词典</h1>

<p align="center">
  <strong>把多本 MDX 词典，装进一个安静、可靠、像它们原本样子的桌面阅读器。</strong>
</p>

<p align="center">
  <a href="#许可"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg" alt="MIT OR Apache-2.0"></a>
  <a href="#桌面应用"><img src="https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D4.svg" alt="Windows 10 / 11"></a>
  <a href="#桌面应用"><img src="https://img.shields.io/badge/Tauri-2-24C8DB.svg" alt="Tauri 2"></a>
  <a href="#开发与验证"><img src="https://img.shields.io/badge/Rust-1.85%2B-000000.svg" alt="Rust 1.85+"></a>
</p>

<p align="center">
  <a href="#核心能力">核心能力</a> ·
  <a href="#界面预览">界面预览</a> ·
  <a href="#词典测试与当前启用">词典清单</a> ·
  <a href="#快速开始">快速开始</a> ·
  <a href="#组成">技术文档</a> ·
  <a href="docs/vibe-coding-pandadict.md">开发复盘</a>
</p>

![PandaDict 查询与联想界面](docs/images/search.png)

PandaDict 是一个本地优先的多词典桌面阅读器。它内置 Rust 实现的 MDX/MDD 解析器，在隔离的 Shadow DOM 中还原每本词典的样式与交互；图片、样式和字体会被安全处理后内联，发音音频按需从本地 MDD 懒加载。它不捆绑任何词典数据，也不依赖远程脚本来运行。

如果只需要“能查到释义”，很多工具都能做到。PandaDict 更在意三件常被忽略的事：同一本词典放到桌面端后是否仍像它自己；多部词典能否真正一起工作；以及词典里的外部 HTML 能否被安全、干净地呈现。

项目由 Rust 泛型字典库、MDict 解析器、Tauri 2 + WebView2 桌面应用、原生 HTML/CSS/ES Module 前端、命令行程序和自研 Windows 安装器组成。核心库默认不引入第三方依赖，全部使用安全 Rust（`#![forbid(unsafe_code)]`）。

## 核心能力

- **多词典，一起工作**：支持多个词典目录、启用/关闭与拖动排序；结果按你的词典顺序排列，同一词条可以一次比较 TLD、OALDPE、LDOCE5++ 等不同来源。
- **保留原生排版与交互**：用 Shadow DOM 隔离词典 CSS；词性标签切换、例句音频、同义词分组、折叠块、中英释义切换、插图放大等交互，按每本词典原本的方式恢复。
- **联想不只是第一本词典的头几个词**：先汇总所有启用词典的候选，合并大小写、空格和连字符变体，再按多词典共识、自然写法与简洁度排序。
- **MDX/MDD 解析**：支持 MDX 1.x/2.x、zlib/LZO1X、常见旧编码、多卷 MDD、索引缓存，以及大小写、变音符号与标点归一化回退。
- **本地优先，安全呈现**：词典 HTML 与 CSS 一律作为不可信输入；白名单净化、严格 CSP、导航守卫、资源上限，默认不加载远程脚本、图片与字体。
- **完整的交付链**：桌面端、CLI、示例和安装器由同一仓库构建；发布流程确保安装器内嵌的桌面端、说明与哈希一致。

## 界面预览

### 每本词典，仍像它自己

![OALDPE 原版排版、例句音频、折叠模块与插图](docs/images/dictionary-layout.png)

仍然是熟悉的 OALDPE：词性标签、发音按钮、例句音频、同音词与搭配折叠、语法标签和插图，不用被统一成同一种“简洁模板”。

### 词典，由你安排

![PandaDict 设置页：词典列表、启用开关、排序与解析状态](docs/images/settings.png)

添加多个词典根目录，启用或关闭词典，拖动调整查询结果顺序，并一眼看到词条数量与解析状态。根目录与启用顺序会保存到本地配置。

## 词典测试与当前启用

以下两份清单来自项目实际使用的本地词典库 `E:\英语词典\01_英语词典`，用于区分“已纳入测试的词典”和“当前参与查询的精选组合”。

### 当前启用的精选组合（7 部）

截至 2026-12-29，本机应用按以下查询顺序启用 7 部词典：

| 类别 | 词典 |
|---|---|
| 英汉双解学习 | The Little Dict（完整精装版） |
| 英汉双解学习 | 牛津高阶英语词典 第10版（英汉双解·OALDPE V2024.09.16） |
| 英汉双解学习 | 朗文当代高级英语辞典 第5版（英汉双解·LDOCE5++ V2.15） |
| 同义词与反义词 | Thesaurus.com 近反义词词典 |
| 词源与词根词缀 | 优词英语词源词典（美化重排版） |
| 用法与辨析 | 有道词语辨析 |
| 英汉汉英综合 | 新世纪汉英大词典 |

这组启用状态来自当前本机配置，可随时在应用的“设置”页中调整。

### 已测试词典（85 部）

测试库目录下共收录 85 部 MDX 词典。以下按目录分类列出，点击分类即可展开完整名称；每项前的 ✅ 表示已纳入项目测试库。

> 测试范围以主词条解析、排版渲染与基础交互为主；不同词典包的词库完整度、字体与媒体资源可能存在差异。

<details>
<summary><strong>01 英汉双解学习词典（14 部）</strong></summary>

- ✅ The Little Dict（完整精装版）
- ✅ The Little Dict（精简版·Android）
- ✅ 剑桥高阶英汉双解词典（CDEPE V2024.10.2）
- ✅ 剑桥高阶英语词典 第4版（英汉双解）
- ✅ 剑桥高阶英语词典（英汉双解·精装完美版）
- ✅ 剑桥高阶英语词典（英汉双解·精装版2）
- ✅ 朗文当代高级英语辞典 第5版（英汉双解·LDOCE5++ V2.15）
- ✅ 朗文活用英语词典 第5版（英汉双解·LASD5）
- ✅ 柯林斯COBUILD高阶英汉双解学习词典（彩虹版）
- ✅ 柯林斯COBUILD高阶英语词典（Overhaul V2.30·英英双解切换版）
- ✅ 牛津高阶英汉双解词典 第10版（V3·完美版2）
- ✅ 牛津高阶英语词典 第10版（英汉双解·OALDPE V2024.09.16）
- ✅ 韦氏高阶英汉双解词典（2019·精装完美版）
- ✅ 麦克米伦高阶英语词典 第2版（英汉双解·精装完美版）

</details>

<details>
<summary><strong>02 英英原版词典（9 部）</strong></summary>

- ✅ 美国传统英语词典 第4版（American Heritage Dictionary 4th）
- ✅ 钱伯斯英语词典 第11版（Chambers Dictionary 11th）
- ✅ 剑桥高阶英语词典 第3版（英英·CALD3 v1.4）
- ✅ 朗文当代英语词典 第6版（英英·LDOCE6）
- ✅ 柯林斯COBUILD高阶英语词典 第3版（英英）
- ✅ ODE Living Online（新牛津在线英语词典）
- ✅ 新牛津英语词典 第2版（Oxford Dictionary of English 2nd）
- ✅ 韦氏大学英语词典 第11版（带图音版 Pic&Sound）
- ✅ 麦克米伦高阶英语词典 第2版（英英·含同义词 MEDAL 1.6）

</details>

<details>
<summary><strong>03 专项英语词典（39 部）</strong></summary>

- ✅ BBI英语搭配词典
- ✅ 朗文搭配词典（Longman Collocations Dictionary and Thesaurus）
- ✅ 牛津搭配词典 第2版（英汉双解·ocd版）
- ✅ 牛津搭配词典 第2版（英英·Oxford Collocations Dictionary）
- ✅ 牛津英语搭配词典 第2版（英汉双解·彩虹版）
- ✅ 牛津英语搭配词典（英汉双解）
- ✅ Oxford American Writer's Thesaurus 第2版（牛津美式写作同义词词典）
- ✅ Oxford Learner's Thesaurus（牛津学习者同义词词典）
- ✅ Thesaurus.com 近反义词词典
- ✅ 新牛津英语同义词词典
- ✅ 柯林斯英语同义词词典（Collins Thesaurus）
- ✅ 牛津英语同义词学习词典（英汉双解·彩虹版）
- ✅ 钱伯斯同义词词典（Chambers Thesaurus）
- ✅ 优词英语词源词典（美化重排版）
- ✅ 优词词根（18677词）
- ✅ 英语词根词缀词典
- ✅ 英语象形助记词典
- ✅ 词根词缀词频词典
- ✅ 有道词语辨析
- ✅ 朗文常见错误用法词典
- ✅ 柯林斯COBUILD英语用法词典
- ✅ 正确运用词汇（USE THE RIGHT WORD）
- ✅ 英语常用词疑难用法手册
- ✅ 葛传椝英语惯用法词典
- ✅ COCA Frequency 60000（美国当代英语语料库词频）
- ✅ Vocabulary.com Dictionary（2018-04-17修改版）
- ✅ FreeDictionary 英语习语词典（Idioms）
- ✅ 剑桥英语习语词典
- ✅ 剑桥英语动词短语词典
- ✅ 牛津短语动词词典 第1版（英汉双解）
- ✅ 朗文英语写作活用词典（英汉双解）
- ✅ 朗文英语写作活用词典（英英）
- ✅ 牛津商务英语词典 第2版（英汉双解·彩虹版）
- ✅ Black's Law Dictionary（布莱克法律词典）
- ✅ 斯泰德曼医学词典（Stedman's Medical Dictionary）
- ✅ 英汉百科知识辞典
- ✅ 新牛津图解词典（New Oxford Picture Dictionary）
- ✅ 柯林斯COBUILD发音词典（Collins Cobuild Audio）
- ✅ Urban Dictionary 2023.12（英语俚语词典）

</details>

<details>
<summary><strong>04 英汉汉英综合词典（8 部）</strong></summary>

- ✅ 21世纪英汉汉英双向词典
- ✅ 新世纪汉英大词典
- ✅ 新世纪英汉大词典（全量提取词组版）
- ✅ 新牛津英汉双解大词典 第2版
- ✅ 汉英大词典（吴光华）
- ✅ 牛朗剑柯四合一词典（OLCC·英汉）
- ✅ 美国传统英汉词典（American Heritage English-Chinese Dictionary）
- ✅ 英汉大词典 第2版（陆谷孙）

</details>

<details>
<summary><strong>05 反查与联想词典（15 部）</strong></summary>

- ✅ 剑桥高阶英汉双解词典（汉英+同义词+例句反查）V5_0
- ✅ 文馨当代英汉词典（汉英+同义词+例句反查）V3_0
- ✅ 新时代颜氏美语大辞典（汉英+同义词+例句反查）V3_0
- ✅ 新牛津英汉双解大词典（第2版 汉英+同义词+例句反查）
- ✅ 牛津外研社英汉词典（汉英+同义词+例句反查）
- ✅ 牛津现代英汉双解词典（汉英+同义词+例句反查）
- ✅ 牛津高阶英汉双解词典（汉英+同义词+例句反查）V5_0
- ✅ 牛津高阶英汉双解词典（第4版 汉英+同义词+例句反查）
- ✅ 英华大词典（汉英+同义词+例句反查）V5_0
- ✅ 远流英汉词典（汉英+同义词+例句反查）
- ✅ 麦克米伦高阶英汉双解词典（汉英+同义词+例句反查）V5_0
- ✅ 朗文当代反向词典（第5版·汉英+同义词反查）
- ✅ 牛朗韦柯高阶Tab合集反查
- ✅ 牛津英语搭配词典 第2版（汉英反查）
- ✅ 牛津高阶英汉双解词典 第9版（汉英+同义词+例句反查）

</details>

## 快速开始

### 直接使用

下载 [pandadict-setup.exe](dist/pandadict-setup.exe) 并运行。安装器写入当前用户目录，不需要管理员权限；也可以直接运行仓库中的 [dist/pandadict-app.exe](dist/pandadict-app.exe)。

桌面端需要 **WebView2 Runtime**（Windows 11 默认提供，Windows 10 可通过系统更新安装）。首次启动后进入“设置”，添加存放 `.mdx` / `.mdd` 的目录并启用想看的词典。

> 本项目不包含任何词典数据。请准备并仅使用你有权使用的本地词典文件；具体显示效果取决于该词典的格式兼容性和内嵌资源。

### 从源码运行

需要 Rust 1.85+ 和 WebView2；Node.js 仅用于前端测试：

```powershell
cargo build --release -p pandadict-app
```

更完整的开发、测试与安装器构建说明见 [开发与验证](#开发与验证) 和 [构建发布产物](#构建发布产物)。

## 组成

| 部分 | 位置 | 说明 |
|---|---|---|
| 泛型字典核心 | `src/{map,ordered,entry,iter,error,traits,algo}.rs` | `Dict<K, V, S>`、`OrderedDict<K, V>`、`Dictionary` trait、Entry API 与常用算法 |
| MDict 解析 | `src/mdict/`（`mdict` feature） | MDX 1.x / 2.x、zlib / LZO1X、`Encrypted=2` 索引混淆、多卷 MDD、索引缓存 |
| 命令行 | `src/bin/pandadict.rs` | 交互式字典演示程序 `pandadict.exe` |
| 桌面应用 | `crates/pandadict-app/` | Tauri 2 + WebView2 + 原生 HTML/CSS/ES Module 前端 |
| 安装器 | `crates/pandadict-setup/` | 独立 crate 的自研 Windows 安装/卸载程序，内嵌 `dist/` 发布产物 |
| 发布产物 | `dist/` | 可执行文件与发布说明，见 [dist/README.md](dist/README.md) |

## 核心库快速上手

```rust
use panda_dict::{Dict, DictError, DictResult};

let mut scores: Dict<&str, i32> = Dict::new();
assert_eq!(scores.insert("rust", 95), None);
assert_eq!(scores.get("rust"), Some(&95));

let missing: DictResult<&i32> = scores.try_get("cobol");
assert!(matches!(missing, Err(DictError::KeyNotFound { .. })));
```

### 两种字典实现

| 类型 | 键约束 | 查找 | 插入 | 遍历顺序 | 适用场景 |
|---|---|---|---|---|---|
| `Dict<K, V, S>` | `Eq + Hash` | 均摊 O(1) | 均摊 O(1) | 不确定 | 通用增删改查、大字典、自定义哈希器 |
| `OrderedDict<K, V>` | `Ord` | O(log n) | O(n) | 键升序 | 区间查询、最值、排名、小字典高频遍历 |

```rust
use panda_dict::{Dict, OrderedDict};

let freq: Dict<&str, usize> = Dict::from([("the", 4), ("panda", 2)]);

let mut ranking: OrderedDict<i32, &str> = OrderedDict::new();
ranking.insert(300, "alice");
ranking.insert(100, "bob");
assert_eq!(ranking.max().unwrap(), (&300, &"alice"));
assert_eq!(ranking.range(150..=300).len(), 1);
```

### 常用操作

| 方法 | 返回 | 说明 |
|---|---|---|
| `insert(k, v)` | `Option<V>` | 插入或覆盖，返回旧值 |
| `try_insert(k, v)` | `DictResult<&mut V>` | 仅当键不存在时插入 |
| `get(&k)` / `get_mut(&k)` | `Option<&V>` / `Option<&mut V>` | 常规查找，支持 `Borrow` 查询 |
| `try_get(&k)` / `try_get_mut(&k)` | `DictResult<&V>` / `DictResult<&mut V>` | 带错误上下文的查找 |
| `remove(&k)` / `remove_entry(&k)` | `Option<V>` / `Option<(K, V)>` | 删除 |
| `take(&k)` | `DictResult<V>` | 删除，键不存在时报错 |
| `replace(&k, v)` | `DictResult<V>` | 只替换已存在的键 |
| `update(&k, f)` | `DictResult<()>` | 闭包就地更新，键缺失时报错 |
| `entry(k)` | `Entry<'_, K, V>` | 一次查找完成读改写 |
| `dict[&k]` | `&V` | 键缺失时 panic |

辅助方法包括 `len`、`is_empty`、`iter`、`iter_mut`、`into_iter`、`keys`、`values`、`values_mut`、`drain`、`retain`、`clear`、`reserve`、`capacity`、`shrink_to_fit`。其中：

- `Dict::drain` 与 `std::collections::HashMap::drain` 一致：清空条目但保留已分配容量以便复用。
- `OrderedDict::from_vec` 适合从大量键值对批量构建有序索引，避免逐条 `insert` 的 O(n²) 开销；重复键保留最后一次出现的值，与 `insert` / `Extend` / `FromIterator` / `append` 一致。

### Entry API

```rust
use panda_dict::Dict;

let words = ["a", "b", "a", "c", "a"];
let mut counter: Dict<&str, usize> = Dict::new();
for w in words {
    *counter.entry(w).or_insert(0) += 1;
}
counter.entry("a").and_modify(|v| *v += 100).or_insert(1);
assert_eq!(counter["a"], 103);
```

### 错误处理

可能失败的操作返回 `DictResult<T>`，错误类型包括：

| 变体 | 触发场景 |
|---|---|
| `KeyNotFound { key, len }` | `try_get` / `take` / `update` / `replace` 命中缺失键 |
| `KeyAlreadyExists { key }` | `try_insert` 撞上已有键 |
| `EmptyDict { operation }` | 对空字典调用 `min` / `max` |
| `IndexOutOfBounds { index, len }` | `OrderedDict::get_index` 越界 |
| `CapacityOverflow { requested, max }` | `reserve` 计算的容量超过上限 |

### 泛型与 trait 抽象

键、值、哈希器均为泛型参数，值类型没有约束。`Dictionary` trait 用 GAT 暴露迭代器，业务代码可同时接受 `Dict` 与 `OrderedDict`：

```rust
use panda_dict::{Dict, Dictionary, OrderedDict};

fn total<K, D: Dictionary<K, i32>>(dict: &D) -> i32 {
    dict.iter().map(|(_, v)| *v).sum()
}

let hash: Dict<&str, i32> = Dict::from([("a", 1), ("b", 2)]);
let ordered: OrderedDict<&str, i32> = OrderedDict::from([("a", 1), ("b", 2)]);
assert_eq!(total(&hash), total(&ordered));
```

`algo` 模块提供 `merge`、`invert`、`invert_unique`、`count_where`、`keys_of`、`assert_same` 等通用函数。

## MDict 支持

启用 `mdict` feature 后，库提供 `panda_dict::mdict`：

- **格式**：MDX 1.x 与 2.x（按版本使用 4 / 8 字节字段宽度）。
- **压缩**：zlib 与 LZO1X。
- **加密**：`Encrypted=0` 与 `Encrypted=2`（key 索引混淆，无需注册码）。
- **编码**：UTF-8、UTF-16LE/BE、GB18030（兼容 GBK/GB2312）、Big5、Shift_JIS、EUC-JP、EUC-KR、Windows-1252 等。
- **查词**：同一词头的多条记录全部保留并按顺序展示（不再只取第一条）；支持大小写、变音符号及标点/空白归一化回退，精确原文优先。
- **资源**：MDD 支持 V1/V2 与多卷（固定主包 → `.1` → `.2`… 顺序）；CSS、图片、字体优先读取词典同目录本地文件，再回退 MDD；单次词条内和跨词条的受限资源缓存会复用 data URL。
- **模板与元数据**：解析并应用 Header 的 `StyleSheet` 成对前后缀模板，保留 `KeyCaseSensitive` 设置。
- **缓存**：`index_cache` 将词条索引保存到磁盘，并用文件大小、纳秒级修改时间及文件头尾指纹校验；损坏或版本不符的缓存会回退为重新索引。
- **解析边界**：`Mdx::open` / `Mdd::open` 对长度字段、条目数、块数量和解压输出做上限校验，并拒绝不支持的文本编码或畸形输入，避免把损坏文件当作合法词典分配巨额内存。

当前限制：

- `Encrypted=1` / `3`（需要注册码）尚未实现。
- 极少数未知编码或 Encrypted=1/3 需要注册码的词典仍会明确返回不支持；无内置字体的 IPA 字符可能依赖系统字体。
- IPA 与私有区图标字形依赖词典内嵌字体或系统字体；缺字体时可能显示为方框。
- 桌面端对词条 HTML 做白名单净化、对 CSS 做安全过滤，并配置严格 CSP、导航守卫和最小 Tauri 权限；字典内容仍属于外部输入，建议只加载可信来源的 `.mdx` / `.mdd` 文件。

## 桌面应用

`crates/pandadict-app/` 是独立 workspace crate，采用 Tauri 2 + WebView2：

- **查询页**：输入词头后回车或点击“查询”，结果显示在 Shadow DOM 中，隔离词典 CSS 与页面样式。
- **设置页**：支持多个词典根目录、启用/禁用词典、拖动调整结果顺序、显示解析状态；配置保存为 `config.json`。
- **渲染与资源**：词条 HTML 经白名单净化后在 Shadow DOM 中显示；资源限制大小并内联为 data URL，MDD 懒加载，支持点击发音、重定向跟随、结果折叠与相关词跳转。
- **多词典交互**：在保持 CSP 与无 inline JS 的前提下，复刻 OALD8/9/10 折叠与图片放大、LDOCE5++ 中英文/图片弹层、LDOCE6 例证与词源展开、Collins 中英释义切换、Vocabulary.com 长文收起与 AHD/Fieldset 等语义标签。
- **启动扫描**：后台线程执行，不阻塞窗口创建；可复用磁盘索引缓存。
- **自动化入口（仅 debug 构建）**：环境变量 `PANDA_DEMO_QUERY=hello` 可在就绪后自动查词，`PANDA_DEMO_QUERY=settings` 会跳到设置页；release 构建忽略该变量。启动日志写入 `%TEMP%\pandadict-startup.log`。
- **运行要求**：Windows 10 1803+ / Windows 11，需 WebView2 Runtime。默认词典目录为 `E:\词典分级`，首次运行后可在设置页修改。

## 项目结构

```text
PandaDict/
├── Cargo.toml / Cargo.lock
├── build.rs                              # 校验安装器内嵌的 dist 产物
├── README.md
├── .github/workflows/release.yml         # GitHub Actions 自动测试、构建与发布
├── src/
│   ├── lib.rs / map.rs / ordered.rs / entry.rs / iter.rs / error.rs / traits.rs / algo.rs
│   ├── bin/pandadict.rs                 # 命令行前端
│   └── mdict/
│       ├── mod.rs / header.rs / block.rs / index_cache.rs
│       ├── mdd.rs / registry.rs / render.rs / ripemd.rs
├── tests/
│   ├── integration_tests.rs / edge_cases.rs / core_review.rs
│   └── mdict_synthetic.rs                # MDX/MDD 合成与畸形输入测试
├── examples/
│   ├── basic_usage.rs / word_frequency.rs / custom_key_and_generics.rs
│   └── mdict_query.rs                   # 需要 mdict feature
├── crates/pandadict-app/
│   ├── Cargo.toml / build.rs / tauri.conf.json / package.json
│   ├── capabilities/default.json
│   ├── icons/                           # 32 / 128 / 256 PNG、ICO、ICNS
│   ├── src/
│   │   ├── main.rs / lib.rs / config.rs / state.rs
│   │   ├── commands/                    # prefs / scan / cache / dictionary / blocking
│   │   ├── render/                      # 资源内联、内容处理、render_entry 管线、外置 CSS
│   │   ├── assets/nav_guard.js           # 外置导航守卫脚本
│   │   └── fsutil.rs / sanitize.rs       # 受控文件读取、HTML/CSS 净化
│   ├── ui/
│   │   ├── index.html / styles.css / main.js
│   │   └── js/                          # api / search / window / settings / dict/*
│   └── tests-js/                        # Node 内置 node:test 前端单元与静态测试
├── crates/pandadict-setup/
│   ├── Cargo.toml / build.rs
│   └── src/main.rs                      # Windows 安装/卸载程序
├── scripts/release.ps1                  # 质量门 + 构建 + 更新 dist + 校验哈希
└── dist/                                # 发布产物（见 dist/README.md）
```

## 开发与验证

需要 Rust 1.85 或更新版本（桌面端依赖的 `ammonia` 要求 1.85；构建 Tauri 还需要系统 C 工具链）。

```bash
# 核心库（默认 feature = []，不拉取外部依赖）
cargo test
cargo test --features mdict
cargo run --example basic_usage
cargo run --example word_frequency
cargo run --example custom_key_and_generics
cargo run --features mdict --example mdict_query

# 桌面应用（位于独立 workspace crate）
cargo build --release -p pandadict-app
cd crates/pandadict-app
cargo test --lib
cd ../..

# 代码质量
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --features mdict -- -D warnings
npm test --prefix crates/pandadict-app
cargo test --workspace --all-targets --features mdict
cargo test --workspace --doc --features mdict
```

说明：

- 根目录 `cargo test --features mdict` 覆盖核心库单元测试、集成测试与文档测试；其中部分 MDict 测试依赖本机真实词典目录，缺少样本时会直接返回并打印“跳过”。
- 本仓库不提交 `target/`，也不提交设计过程、调试脚本与临时截图；`Cargo.lock` 保留以保证可复现构建。
- 桌面端前端为无运行时依赖的原生 ES Module，使用 Node 内置 `node:test`；`package.json` 仅提供测试脚本。
- 发布脚本会依次运行 rustfmt、Clippy `-D warnings`、前端测试、Rust 目标测试、文档测试与 rustdoc 检查；日常改动也会用真实词典样本和无头浏览器验证渲染与交互。

## 构建发布产物

推荐用发布脚本一次完成质量门、构建、复制 `dist/`、构建安装器与哈希校验：

```powershell
pwsh scripts/release.ps1
```

安装器属于独立的 `crates/pandadict-setup` workspace crate，通过 `include_bytes!` 内嵌 `dist/` 中的 GUI、CLI 和示例。需要单独构建时可先构建并替换 `dist/`，最后执行：

```bat
cargo build --release                          :: target\release\pandadict.exe
cargo build --release --features mdict --example mdict_query
cargo build --release --example basic_usage
cargo build --release --example word_frequency
cargo build --release --example custom_key_and_generics
cargo build --release -p pandadict-app         :: target\release\pandadict-app.exe

:: 将以上产物复制到 dist\ 对应位置后：
cargo build --release -p pandadict-setup       :: target\release\pandadict-setup.exe
```

`dist/` 的当前文件清单、CLI / GUI 用法和安装参数见 [dist/README.md](dist/README.md)。`pandadict-setup.exe` 不会自动重新打包，更新 GUI 或 CLI 后需要按上述顺序重建。

### GitHub Actions 自动发布

仓库已配置 [.github/workflows/release.yml](.github/workflows/release.yml)：

- 推送形如 `v0.1.1` 的版本标签时，工作流会在 `windows-latest` 上运行完整的质量门，构建桌面端、CLI、示例和安装器。
- 构建成功后自动创建（或更新）对应的 GitHub Release，并上传 `pandadict-setup.exe`、`pandadict-app.exe`、`pandadict.exe` 与 `SHA256SUMS.txt`。
- 也可以在 GitHub Actions 页面手动运行 **Build Windows release** 工作流；手动运行只生成可下载的 workflow artifact，不创建 Release。
- 工作流会检查标签版本与 Cargo/Tauri 版本是否一致；发布新版本前先同步更新这些版本号。

发布新版本的推荐流程：

```bash
# 先同步更新 Cargo.toml、crates/pandadict-app/Cargo.toml、
# crates/pandadict-setup/Cargo.toml 和 crates/pandadict-app/tauri.conf.json 的版本号
git tag -a v0.1.1 -m "PandaDict 0.1.1"
git push origin v0.1.1
```

推送标签后不需要本地构建，也不需要额外配置 token；工作流使用 GitHub 自动提供的 `GITHUB_TOKEN`。当前构建未做代码签名，首次运行时 Windows SmartScreen 可能弹出提示。

## 安全与已知限制

- 核心容器在 `clear` / `retain` / `merge` 遇到用户析构、谓词或合并闭包 panic 时保持内部结构一致；`shrink_to_fit` 同时收缩桶与节点存储；`drain` 保持 std 的容量复用语义。
- MDict 已限制解压输出、条目数、块数、缓存条目数及资源内联体积，并覆盖重复词头、折叠查词、多编码、StyleSheet、MDD V1、多卷顺序、缓存、畸形输入与符号链接环测试。
- 桌面端使用 HTML 白名单净化、CSS 安全过滤、严格 CSP、导航守卫、路径包含检查、单飞扫描、原子配置写入、受限资源大小以及事件委托代替 inline onclick；阻塞查询放到后台线程。
- `Encrypted=1` / `3`（需注册码）和未知编码仍未实现；IPA 显示仍依赖字体。请不要把未经审计的第三方词典视为完全可信的执行环境。

## 延伸阅读

- [把判断留给人：PandaDict 的 Vibe Coding 复盘](docs/vibe-coding-pandadict.md)：项目如何与 AI 编码代理协作、验证和取舍。
- [发布产物与安装说明](dist/README.md)：文件清单、CLI / GUI 用法与安装参数。

## 许可

MIT OR Apache-2.0，详见 `LICENSE-MIT.txt` 与 `LICENSE-APACHE.txt`。
