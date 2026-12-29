# PandaDict 发布产物

本目录包含可执行文件与使用说明。目标是 64 位 Windows（`x86_64-pc-windows-msvc`）。

Tauri 2 桌面端与命令行程序都不要求本机安装 Rust；桌面端需要 **WebView2 Runtime**（Windows 11 默认自带，Windows 10 可通过系统更新安装）。

## 文件清单

| 文件 | 体积（约） | 说明 |
|---|---:|---|
| `pandadict-app.exe` | 10.14 MiB | 熊猫词典桌面应用（Tauri 2 + WebView2） |
| `pandadict.exe` | 286 KiB | 交互式命令行演示程序 |
| `pandadict-setup.exe` | 11.16 MiB | Windows 安装 / 卸载程序 |
| `examples/basic_usage.exe` | 161 KiB | 增删改查、遍历、容量与错误处理 |
| `examples/word_frequency.exe` | 131 KiB | 词频统计、Entry API、排行榜 |
| `examples/custom_key_and_generics.exe` | 143 KiB | 自定义键/哈希器与 trait 通用代码 |
| `examples/mdict_query.exe` | 619 KiB | MDX 词典查询示例（需要 `mdict` feature 的构建） |

> 发布目录中的文件必须在同一版本下构建。尤其是 `pandadict-setup.exe` 会内嵌生成当时的 GUI、CLI 与示例，更新其它 exe 后必须重新构建安装器。

## 桌面应用

双击 `pandadict-app.exe` 启动。默认扫描 `E:\词典分级`，可在“设置”页添加多个词典目录并重新扫描。

- **查询页**：输入词头后按回车或点“查询”；支持精确查询、前缀联想与多词典结果。
- **设置页**：展示词典名称、状态、词条数与启用开关；可添加/移除根目录、启用或关闭词典、拖动排序、重新扫描。
- **渲染**：词条 HTML 先经白名单净化与 CSS 安全过滤，再在 Shadow DOM 中渲染；配置严格 CSP 与导航守卫，远程脚本、远程图片与远程字体不会加载；MDD 资源按需加载，发音音频点击时懒加载。
- **持久化**：根目录、启用状态和排序写入 Tauri 的应用配置目录（Windows 通常为 `%APPDATA%\com.pandadict.desktop\config.json`）；磁盘索引缓存位于同目录的 `index/`。
- **诊断日志**：启动扫描日志位于 `%TEMP%\pandadict-startup.log`。

### 自动化入口（仅 debug 构建）

| 环境变量 | 行为 |
|---|---|
| 未设置 / 空 | 正常启动，不自动查询 |
| `PANDA_DEMO_QUERY=hello` | 词典就绪后自动查询 `hello` |
| `PANDA_DEMO_QUERY=settings` | 词典就绪后自动切换到设置页 |

release 构建忽略 `PANDA_DEMO_QUERY`，不会自动查询或跳转。

### 支持的词典格式

- MDX 1.x / 2.x；压缩支持 zlib 与 LZO1X。
- `Encrypted=0` 与 `Encrypted=2`（key 索引混淆，无需注册码）。
- UTF-8、UTF-16LE/BE、GB18030（GBK/GB2312）、Big5、Shift_JIS、EUC-JP、EUC-KR、Windows-1252 等常见编码。
- 同一词头的全部记录按原始顺序展示；支持大小写/变音符号/标点归一化查词。
- MDD V1/V2 与多卷（主包 → `.1` → `.2`… 固定顺序）；资源优先读取词典目录本地文件，再回退 MDD。
- Header `StyleSheet` 成对模板与 `KeyCaseSensitive` 语义支持。

当前限制：

- `Encrypted=1` / `3`（需注册码）尚未实现。
- 极少数未知编码仍会明确返回不支持。
- IPA 与私有区图标依赖内嵌字体或系统字体，缺失字体时可能显示为方框。
- 词条内容与样式来自本地词典，虽已做白名单净化与资源限制，仍建议只加载可信来源的 `.mdx` / `.mdd` 文件。

## 命令行程序

```bat
pandadict.exe              :: 进入交互式模式
pandadict.exe demo         :: 自动演示增删改查、词频统计与有序字典
pandadict.exe --help       :: 查看帮助
pandadict.exe --version    :: 查看版本
```

交互式命令：

| 命令 | 作用 |
|---|---|
| `set <键> <值>` | 插入或更新，值可以包含空格 |
| `get <键>` | 查询；缺失时打印完整错误信息 |
| `del <键>` | 删除并返回原值 |
| `has <键>` | 判断键是否存在 |
| `len` | 条目数、容量、是否为空 |
| `keys` / `values` / `all` | 列出键 / 值 / 键值对 |
| `find <前缀>` | 按前缀查找 |
| `load <数量>` | 批量插入测试数据（1 ~ 1,000,000） |
| `sort` | 用 `OrderedDict` 按字典序输出 |
| `clear` | 清空当前字典 |
| `demo` | 运行内置演示（会清空当前字典） |
| `help` | 显示帮助 |
| `exit` / `quit` | 退出 |

### MDX 查询示例

示例源码为 `examples/mdict_query.rs`。运行方式：

```bat
cargo run --release --features mdict --example mdict_query
cargo run --release --features mdict --example mdict_query -- E:\词典分级
```

不带参数时会扫描默认词典目录；也可以传入具体 `.mdx` 文件或目录。`dist\examples\mdict_query.exe` 可直接运行同类查询。

## 安装器

`pandadict-setup.exe` 是自研的原生安装/卸载程序，写入当前用户的 `HKCU` 注册表与用户目录，不要求管理员权限。

```bat
pandadict-setup.exe                         :: 交互式安装
pandadict-setup.exe /S /D=E:\MyApps         :: 静默安装到指定目录（/D 必须放最后）
pandadict-setup.exe /S /NODESKTOP           :: 静默安装且不创建桌面快捷方式
pandadict-setup.exe /UNINSTALL              :: 交互式卸载
pandadict-setup.exe /UNINSTALL /S           :: 静默卸载
```

- 安装目录默认是 `%LOCALAPPDATA%\Programs\PandaDict`。
- 会创建开始菜单快捷方式，并在 `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\PandaDict` 注册卸载项。
- 默认创建桌面快捷方式，可用 `/NODESKTOP` 跳过。
- 安装器会释放内嵌的 GUI、CLI、基础示例、两份许可证与 `README.md`。

## 重新构建

根目录提供核心库与 CLI；桌面端在 `crates/pandadict-app/`，安装器在 `crates/pandadict-setup/`。详细依赖与命令见根 [README.md](../README.md)。

推荐使用根目录发布脚本，自动按正确顺序构建、复制并校验哈希：

```powershell
pwsh scripts/release.ps1
```

脚本会依次运行 Rust/前端质量门、构建桌面端/CLI/示例、更新 `dist/`、最后构建并复制 `crates/pandadict-setup` 的安装器，再逐项核对构建输出与 `dist/` 的 SHA-256。

安装器在编译时通过 `include_bytes!` 内嵌 `dist/` 中的文件，不会自动触发上游产物重建；它的独立 `build.rs` 会在编译前检查内嵌文件是否缺失。
