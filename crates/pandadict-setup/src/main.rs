//! `pandadict-setup` — 熊猫词典 PandaDict 的 Windows 安装 / 卸载程序。
//!
//! # 为什么自己写
//!
//! 本机没有 Inno Setup / NSIS / WiX，且 jrsoftware、github、crates.io 均不可达，
//! 无法下载任何成熟打包工具；7-Zip 的 GUI 版 `7z.sfx` 在本会话里连裸包 + `/S`
//! 都会挂起（无 UAC manifest，属对话框无法在自动化会话中完成），控制台版
//! `7zCon.sfx` 虽可用但不支持 `;!@Install@!` 配置块。为保证「交付的东西我验证过」，
//! 这里改用 Rust 自己实现一个安装器：零第三方依赖、行为完全可控、可被
//! `fmt`/`clippy`/测试覆盖。
//!
//! # 行为
//!
//! * 把内嵌的 GUI / CLI / 示例 / 文档 / 许可证释放到目标目录；
//! * 在开始菜单与桌面创建快捷方式；
//! * 在 `HKCU\...\Uninstall\PandaDict` 注册卸载项（用户级，不需要管理员权限）；
//! * 把自身复制为 `<安装目录>\uninstall.exe`，卸载时以 `/UNINSTALL` 模式重入。
//!
//! # 命令行
//!
//! ```text
//! pandadict-setup.exe                 交互式安装（弹消息框告知结果）
//! pandadict-setup.exe /S              静默安装，不弹任何窗口
//! pandadict-setup.exe /D=E:\PandaDict 指定安装目录（必须是最后一个参数）
//! pandadict-setup.exe /NODESKTOP      不创建桌面快捷方式
//! pandadict-setup.exe /UNINSTALL      卸载模式
//! pandadict-setup.exe /?              打印用法（需自行重定向输出）
//! ```
//!
//! 无参数双击时不会有控制台窗口（`windows_subsystem = "windows"`），
//! 所有过程都写入 `%TEMP%\PandaDict-Setup.log`。

// 无控制台窗口：双击时不闪黑框。日志写文件，结果用消息框呈现。
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{exit, Command};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

/// `CREATE_NO_WINDOW`：子进程不创建控制台窗口。
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const APP_NAME: &str = "熊猫词典 PandaDict";
const APP_VERSION: &str = "0.1.0";
const PUBLISHER: &str = "PandaDict";
/// 卸载项注册表路径（HKCU，用户级，无需管理员权限）。
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\PandaDict";
/// 开始菜单文件夹名。
const START_MENU_FOLDER: &str = "熊猫词典";
/// 卸载程序的文件名（由本程序自我复制而来）。
const UNINSTALL_EXE: &str = "uninstall.exe";

/// 内嵌的发布产物。`(安装目录内的相对路径, 字节内容)`。
///
/// 路径用 `/` 分隔，写入时会自动创建父目录。这些文件由 `include_bytes!`
/// 在编译期读取，缺失时会直接导致编译失败。
/// 2026-09-05 起 GUI 切到 Tauri 2，可执行文件名 `pandadict-gui.exe` → `pandadict-app.exe`。
const PAYLOAD: &[(&str, &[u8])] = &[
    (
        "pandadict-app.exe",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../dist/pandadict-app.exe"
        )),
    ),
    (
        "pandadict.exe",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../dist/pandadict.exe"
        )),
    ),
    (
        "examples/basic_usage.exe",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../dist/examples/basic_usage.exe"
        )),
    ),
    (
        "examples/word_frequency.exe",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../dist/examples/word_frequency.exe"
        )),
    ),
    (
        "examples/custom_key_and_generics.exe",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../dist/examples/custom_key_and_generics.exe"
        )),
    ),
    (
        "LICENSE-MIT.txt",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../LICENSE-MIT.txt"
        )),
    ),
    (
        "LICENSE-APACHE.txt",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../LICENSE-APACHE.txt"
        )),
    ),
];

/// 随安装包一起释放的使用说明（即 `dist/README.md`）。
const README: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../dist/README.md"));

// ---------------------------------------------------------------------------
// 日志
// ---------------------------------------------------------------------------

/// 把一行追加到 `%TEMP%\PandaDict-Setup.log`。
///
/// 无控制台窗口时这是唯一的排错手段，因此所有关键步骤都调用它。
/// 日志写失败不应中断安装，故忽略错误。
fn log(msg: &str) {
    let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(std::env::temp_dir().join("PandaDict-Setup.log"))
    else {
        return;
    };
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let _ = writeln!(f, "[{secs}] {msg}");
}

// ---------------------------------------------------------------------------
// 命令行参数
// ---------------------------------------------------------------------------

/// 解析后的运行选项。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Options {
    /// 静默模式：不弹消息框。
    silent: bool,
    /// 卸载模式。
    uninstall: bool,
    /// 是否创建桌面快捷方式。
    desktop: bool,
    /// 安装目录；`None` 时用默认路径。
    dir: Option<PathBuf>,
}

impl Options {
    /// 从进程命令行解析。`/D=` 与 `/D ` 两种写法都支持。
    fn parse() -> Self {
        let mut opts = Self {
            silent: false,
            uninstall: false,
            desktop: true,
            dir: None,
        };
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mut i = 0;
        while i < args.len() {
            let a = args[i].as_str();
            // 不区分大小写匹配开关
            match a.to_ascii_uppercase().as_str() {
                "/S" | "-S" | "/SILENT" | "--SILENT" => opts.silent = true,
                "/UNINSTALL" | "-UNINSTALL" => opts.uninstall = true,
                "/NODESKTOP" | "-NODESKTOP" => opts.desktop = false,
                other => {
                    if let Some(rest) = other
                        .strip_prefix("/D=")
                        .or_else(|| other.strip_prefix("-D="))
                    {
                        opts.dir = Some(PathBuf::from(rest));
                    } else if other.eq_ignore_ascii_case("/D") {
                        i += 1;
                        if let Some(next) = args.get(i) {
                            opts.dir = Some(PathBuf::from(next));
                        }
                    }
                    // 未知参数忽略，不影响安装
                }
            }
            i += 1;
        }
        opts
    }
}

/// 打印用法到 stdout（仅在有控制台时可见）。
fn print_usage() {
    println!("{APP_NAME} {APP_VERSION} 安装程序\n");
    println!("用法：pandadict-setup.exe [选项]\n");
    println!("  /S                静默安装，不弹出任何窗口");
    println!("  /D=<目录>         指定安装目录（须为最后一个参数）");
    println!("  /NODESKTOP        不创建桌面快捷方式");
    println!("  /UNINSTALL        卸载已安装的版本");
    println!("  /?                显示本帮助\n");
    println!("默认安装目录：%LOCALAPPDATA%\\Programs\\PandaDict");
    println!("日志文件：%TEMP%\\PandaDict-Setup.log");
}

// ---------------------------------------------------------------------------
// PowerShell 辅助
// ---------------------------------------------------------------------------

/// 把 PowerShell 脚本文本写到 `%TEMP%`，返回路径。
///
/// 写 **UTF-8 BOM**：PowerShell 5.1 的 `-File` 模式只有带 BOM 才会按 UTF-8 解析，
/// 否则中文路径（如开始菜单的「熊猫词典」）会变成乱码。
fn write_ps1(content: &str) -> Result<PathBuf, String> {
    let path = std::env::temp_dir().join(format!("PandaDict-{}.ps1", std::process::id()));
    let mut f = File::create(&path).map_err(|e| format!("创建临时脚本失败：{e}"))?;
    f.write_all(b"\xEF\xBB\xBF")
        .and_then(|()| f.write_all(content.as_bytes()))
        .map_err(|e| format!("写入临时脚本失败：{e}"))?;
    Ok(path)
}

/// 执行一个 `.ps1` 文件，失败时把 stderr 一并返回。
fn run_ps1(path: &Path) -> Result<(), String> {
    let mut cmd = Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
    ])
    .arg(path);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd
        .output()
        .map_err(|e| format!("启动 PowerShell 失败：{e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        Err(format!(
            "PowerShell 退出码 {:?}：{}",
            out.status.code(),
            stderr.trim()
        ))
    }
}

/// 把字符串安全地嵌入 PowerShell 单引号字面量（内部 `'` 需重复一次）。
fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// 弹出一个消息框。使用 `MessageBox` 需要 Win32 FFI，这里改用 PowerShell 的
/// Windows.Forms，避免引入 `unsafe` 与额外依赖。
fn show_message(text: &str, title: &str, silent: bool) {
    if silent {
        return;
    }
    let script = format!(
        "Add-Type -AssemblyName System.Windows.Forms | Out-Null\n\
         [System.Windows.Forms.MessageBox]::Show({}, {}, 'OK', 'Information') | Out-Null\n",
        ps_quote(text),
        ps_quote(title)
    );
    match write_ps1(&script).and_then(|p| run_ps1(&p)) {
        Ok(()) => {}
        Err(e) => log(&format!("显示消息框失败：{e}")),
    }
}

// ---------------------------------------------------------------------------
// 安装
// ---------------------------------------------------------------------------

/// 默认安装目录：`%LOCALAPPDATA%\Programs\PandaDict`。
///
/// 选用户级目录而非 `Program Files`，是为了**不需要管理员权限**（也不弹 UAC）。
fn default_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("PandaDict"));
    base.join("Programs").join("PandaDict")
}

/// 释放全部内嵌文件到 `dir`。返回写入的字节总数。
fn extract_payload(dir: &Path) -> Result<usize, String> {
    let mut total = 0usize;
    for (rel, bytes) in PAYLOAD {
        let dest = dir.join(rel.replace('/', "\\"));
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("创建目录 {} 失败：{e}", parent.display()))?;
        }
        fs::write(&dest, bytes).map_err(|e| format!("写入 {} 失败：{e}", dest.display()))?;
        total += bytes.len();
        log(&format!("释放 {rel}（{} 字节）", bytes.len()));
    }
    // 使用说明与许可证
    let readme = dir.join("使用说明.txt");
    fs::write(&readme, README).map_err(|e| format!("写入使用说明失败：{e}"))?;
    total += README.len();
    log(&format!("释放 使用说明.txt（{} 字节）", README.len()));
    Ok(total)
}

/// 把安装器自身复制为 `<dir>\uninstall.exe`。
fn write_uninstaller(dir: &Path) -> Result<(), String> {
    let self_exe = std::env::current_exe().map_err(|e| format!("定位自身路径失败：{e}"))?;
    fs::copy(&self_exe, dir.join(UNINSTALL_EXE))
        .map_err(|e| format!("写入 {UNINSTALL_EXE} 失败：{e}"))?;
    log(&format!("释放 {UNINSTALL_EXE}"));
    Ok(())
}

/// 生成「创建快捷方式」脚本并执行。
fn create_shortcuts(dir: &Path, desktop: bool) -> Result<(), String> {
    let gui = dir.join("pandadict-app.exe");
    let cli = dir.join("pandadict.exe");
    let readme = dir.join("使用说明.txt");
    let uninst = dir.join(UNINSTALL_EXE);

    // 用 .NET 的 GetFolderPath 而不是 $env:APPDATA：后者在某些宿主环境
    // （精简 shell、Git Bash、受限启动方式）下可能为空，导致 Join-Path 直接报错。
    let script = format!(
        "$ErrorActionPreference = 'Stop'\n\
         $sh = New-Object -ComObject WScript.Shell\n\
         $appData = [Environment]::GetFolderPath('ApplicationData')\n\
         $startMenu = Join-Path $appData 'Microsoft\\Windows\\Start Menu\\Programs\\{menu}'\n\
         New-Item -ItemType Directory -Force -Path $startMenu | Out-Null\n\
         function New-Link($path, $target, $desc, $icon) {{\n\
         \x20   $sc = $sh.CreateShortcut($path)\n\
         \x20   $sc.TargetPath = $target\n\
         \x20   $sc.WorkingDirectory = Split-Path -Parent $target\n\
         \x20   $sc.Description = $desc\n\
         \x20   if ($icon) {{ $sc.IconLocation = $icon }}\n\
         \x20   $sc.Save()\n\
         }}\n\
         New-Link (Join-Path $startMenu '{app}.lnk') {gui} {desc_gui} {icon_gui}\n\
         New-Link (Join-Path $startMenu '命令行版.lnk') {cli} {desc_cli} {icon_cli}\n\
         New-Link (Join-Path $startMenu '使用说明.lnk') {readme} {desc_doc} $null\n\
         New-Link (Join-Path $startMenu '卸载.lnk') {uninst} {desc_uninst} {icon_uninst}\n\
         {desktop_line}\
         ",
        menu = START_MENU_FOLDER.replace('\'', "''"),
        app = APP_NAME.replace('\'', "''"),
        gui = ps_quote(&gui.to_string_lossy()),
        cli = ps_quote(&cli.to_string_lossy()),
        readme = ps_quote(&readme.to_string_lossy()),
        uninst = ps_quote(&uninst.to_string_lossy()),
        desc_gui = ps_quote("启动熊猫词典桌面版"),
        desc_cli = ps_quote("启动熊猫词典命令行版"),
        desc_doc = ps_quote("查看使用说明"),
        desc_uninst = ps_quote("卸载熊猫词典"),
        // 图标位置形如 "X:\path\app.exe,0"。
        // 注意必须整体加引号：PowerShell 里裸露的 `a,b` 是数组，
        // 赋给 string 类型的 IconLocation 会抛类型转换异常。
        icon_gui = ps_quote(&format!("{},0", gui.display())),
        icon_cli = ps_quote(&format!("{},0", cli.display())),
        icon_uninst = ps_quote(&format!("{},0", uninst.display())),
        desktop_line = if desktop {
            format!(
                "$desktop = [Environment]::GetFolderPath('Desktop')\n\
                 New-Link (Join-Path $desktop '{app}.lnk') {gui} {desc_gui} {icon_gui}\n",
                app = APP_NAME.replace('\'', "''"),
                gui = ps_quote(&gui.to_string_lossy()),
                desc_gui = ps_quote("启动熊猫词典桌面版"),
                icon_gui = ps_quote(&format!("{},0", gui.display())),
            )
        } else {
            String::new()
        },
    );
    let path = write_ps1(&script)?;
    run_ps1(&path)?;
    let _ = fs::remove_file(path);
    log("快捷方式已创建");
    Ok(())
}

/// 在 HKCU 注册卸载项。
///
/// 用 PowerShell 的注册表 provider 而不是 `reg.exe`：后者在受限环境里常被
/// 安全策略拉黑（外部程序黑名单），而 cmdlet 在 PowerShell 进程内完成，
/// 不额外启动程序。
fn register_uninstall(dir: &Path, size_bytes: usize) -> Result<(), String> {
    let uninst = dir.join(UNINSTALL_EXE);
    let gui = dir.join("pandadict-app.exe");
    let key = format!(r"HKCU:\{UNINSTALL_KEY}");

    let mut lines = vec![
        "$ErrorActionPreference = 'Stop'".to_string(),
        format!("$key = {}", ps_quote(&key)),
        "New-Item -Path $key -Force | Out-Null".to_string(),
    ];

    // 字符串值（REG_SZ）。含空格的路径整体由 ps_quote 加引号。
    let strings = [
        ("DisplayName", APP_NAME.to_string()),
        ("DisplayVersion", APP_VERSION.to_string()),
        ("Publisher", PUBLISHER.to_string()),
        ("InstallLocation", dir.to_string_lossy().to_string()),
        (
            "UninstallString",
            format!("\"{}\" /UNINSTALL", uninst.display()),
        ),
        (
            "QuietUninstallString",
            format!("\"{}\" /UNINSTALL /S", uninst.display()),
        ),
        ("DisplayIcon", format!("{},0", gui.display())),
    ];
    for (name, value) in strings {
        lines.push(format!(
            "Set-ItemProperty -Path $key -Name {} -Value {}",
            ps_quote(name),
            ps_quote(&value)
        ));
    }

    // 数值（REG_DWORD）。EstimatedSize 单位是 KB，至少为 1，
    // 否则「添加/删除程序」里会显示成 0 KB。
    let size_kb = (size_bytes / 1024).max(1);
    for (name, value) in [("EstimatedSize", size_kb), ("NoModify", 1), ("NoRepair", 1)] {
        lines.push(format!(
            "Set-ItemProperty -Path $key -Name {} -Value {} -Type DWord",
            ps_quote(name),
            value
        ));
    }

    let path = write_ps1(&lines.join("\n"))?;
    run_ps1(&path)?;
    let _ = fs::remove_file(path);
    log(&format!("已注册卸载项 HKCU\\{UNINSTALL_KEY}"));
    Ok(())
}

/// 执行安装。
fn install(opts: &Options) -> Result<String, String> {
    let dir = opts.dir.clone().unwrap_or_else(default_dir);
    log(&format!("开始安装到 {}", dir.display()));

    fs::create_dir_all(&dir).map_err(|e| format!("创建安装目录失败：{e}"))?;
    let size = extract_payload(&dir)?;
    write_uninstaller(&dir)?;
    create_shortcuts(&dir, opts.desktop)?;
    register_uninstall(&dir, size)?;

    Ok(format!(
        "{APP_NAME} {APP_VERSION} 安装完成。\n\n安装目录：{}\n\n已创建开始菜单快捷方式{}，\
         可在「设置 → 应用」或「添加/删除程序」中卸载。",
        dir.display(),
        if opts.desktop {
            "与桌面快捷方式"
        } else {
            ""
        }
    ))
}

// ---------------------------------------------------------------------------
// 卸载
// ---------------------------------------------------------------------------

/// 生成「删除快捷方式」脚本并执行。
fn remove_shortcuts() -> Result<(), String> {
    let script = format!(
        "$ErrorActionPreference = 'SilentlyContinue'\n\
         $appData = [Environment]::GetFolderPath('ApplicationData')\n\
         $startMenu = Join-Path $appData 'Microsoft\\Windows\\Start Menu\\Programs\\{menu}'\n\
         Remove-Item -LiteralPath $startMenu -Recurse -Force\n\
         $desktop = [Environment]::GetFolderPath('Desktop')\n\
         Remove-Item -LiteralPath (Join-Path $desktop '{app}.lnk') -Force\n\
         ",
        menu = START_MENU_FOLDER.replace('\'', "''"),
        app = APP_NAME.replace('\'', "''"),
    );
    let path = write_ps1(&script)?;
    run_ps1(&path)?;
    let _ = fs::remove_file(path);
    log("快捷方式已删除");
    Ok(())
}

/// 删除卸载注册表项。
///
/// 同样改用 PowerShell（见 [`register_uninstall`] 关于 `reg.exe` 的说明）。
fn deregister_uninstall() -> Result<(), String> {
    let script = format!(
        "$ErrorActionPreference = 'SilentlyContinue'\n\
         Remove-Item -Path {} -Recurse -Force\n\
         ",
        ps_quote(&format!(r"HKCU:\{UNINSTALL_KEY}"))
    );
    let path = write_ps1(&script)?;
    run_ps1(&path)?;
    let _ = fs::remove_file(path);
    log(&format!("已删除卸载项 HKCU\\{UNINSTALL_KEY}（若存在）"));
    Ok(())
}

/// 启动一个**独立**的 PowerShell 进程，延迟 2 秒后删除安装目录（含 `uninstall.exe` 自身）。
///
/// 正在运行的进程无法删除自己的映像文件，因此必须交给外部进程完成。
/// 子进程与父进程没有生命周期绑定，父进程退出后它仍会继续执行。
fn schedule_self_delete(dir: &Path) -> Result<(), String> {
    let script = format!(
        "Set-Location ([System.IO.Path]::GetTempPath())\n\
         Start-Sleep -Seconds 2\n\
         Remove-Item -LiteralPath {} -Recurse -Force -ErrorAction SilentlyContinue\n\
         ",
        ps_quote(&dir.to_string_lossy())
    );
    let path = write_ps1(&script)?;
    let mut cmd = Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
    ])
    .arg(&path);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.spawn().map_err(|e| format!("启动清理进程失败：{e}"))?;
    log(&format!("已安排延迟删除 {}", dir.display()));
    Ok(())
}

/// 执行卸载。
fn uninstall(opts: &Options) -> Result<String, String> {
    // 解析安装目录，优先级：
    //   1. 命令行 /D= 参数（强制）
    //   2. 注册表 InstallLocation（最权威，自动卸载时用这个）
    //   3. 不猜测 current_exe.parent：它只是被用户随手双击的副本，
    //      任意位置都会触发；硬把它当安装目录是设计 bug。
    let from_reg = read_install_location_from_registry();
    let dir = match (opts.dir.clone(), from_reg) {
        (Some(d), _) => Some(d),
        (None, Some(d)) => Some(d),
        // 没参数、没注册表：直接返回成功，幂等地什么都不做，
        // 避免「重复卸载」时把 current_exe.parent 当安装目录误删。
        (None, None) => None,
    };
    let Some(dir) = dir else {
        log("卸载：未指定 /D= 且注册表无安装记录，幂等退出");
        remove_shortcuts()?;
        deregister_uninstall()?;
        return Ok(format!("{APP_NAME} 未安装，无需卸载。"));
    };
    log(&format!("开始卸载 {}", dir.display()));

    remove_shortcuts()?;
    deregister_uninstall()?;
    schedule_self_delete(&dir)?;

    Ok(format!(
        "{APP_NAME} 已卸载。\n\n安装目录 {} 将在数秒后自动删除。",
        dir.display()
    ))
}

/// 从注册表读取上次安装的目录。注册表项不存在或读取失败时返回 `None`。
fn read_install_location_from_registry() -> Option<PathBuf> {
    let script = format!(
        "$ErrorActionPreference = 'SilentlyContinue'\n\
         $k = 'HKCU:\\{key}'\n\
         if (Test-Path $k) {{ (Get-ItemProperty $k).InstallLocation }}\n",
        key = UNINSTALL_KEY.replace('\'', "''")
    );
    let path = write_ps1(&script).ok()?;
    let out = run_ps1_capture(&path).ok()?;
    let _ = fs::remove_file(path);
    let trimmed = out.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

/// 执行 `.ps1` 并返回 stdout 内容（用于读取注册表项等需要捕获输出的场景）。
fn run_ps1_capture(path: &Path) -> Result<String, String> {
    let mut cmd = Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
    ])
    .arg(path);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd
        .output()
        .map_err(|e| format!("启动 PowerShell 失败：{e}"))?;
    if !out.status.success() {
        return Err(format!(
            "PowerShell 退出码 {}：{}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

// ---------------------------------------------------------------------------
// 入口
// ---------------------------------------------------------------------------

fn main() {
    let opts = Options::parse();
    log(&format!("启动，参数解析结果：{opts:?}"));

    // `/?` 帮助：无控制台时看不到输出，但保留以便重定向排查。
    if std::env::args().any(|a| a == "/?" || a == "--help" || a == "-h") {
        print_usage();
        return;
    }

    let result = if opts.uninstall {
        uninstall(&opts)
    } else {
        install(&opts)
    };

    match result {
        Ok(msg) => {
            log(&format!("成功：{}", msg.replace('\n', " | ")));
            show_message(&msg, APP_NAME, opts.silent);
        }
        Err(e) => {
            log(&format!("失败：{e}"));
            show_message(&format!("操作失败：\n\n{e}"), APP_NAME, opts.silent);
            exit(1);
        }
    }
}
