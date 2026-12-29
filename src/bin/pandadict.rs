//! PandaDict 的命令行演示程序。
//!
//! 两种用法：
//!
//! ```text
//! pandadict            # 进入交互式 REPL
//! pandadict demo       # 自动跑一段内置演示
//! pandadict --help     # 查看帮助
//! pandadict --version  # 查看版本
//! ```
//!
//! 说明：本文件是独立的 bin crate，`src/lib.rs` 中的 `#![forbid(unsafe_code)]`
//! 对库依然完全生效；这里只用标准库，同样不含任何 unsafe。

use std::io::{self, Write};
use std::ops::ControlFlow;
use std::process::ExitCode;

use panda_dict::{Dict, OrderedDict, VERSION};

fn main() -> ExitCode {
    enable_utf8_console();

    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => run_repl(),
        Some("demo") => {
            run_demo();
            ExitCode::SUCCESS
        }
        Some("--help" | "-h" | "help") => {
            print_help();
            ExitCode::SUCCESS
        }
        Some("--version" | "-V" | "version") => {
            println!("pandadict {VERSION}");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("未知参数：{other}\n");
            print_help();
            ExitCode::FAILURE
        }
    }
}

/// 把 Windows 控制台切到 UTF-8 代码页，避免中文输出变成乱码。
///
/// `chcp` 是 `cmd` 的内部命令而非独立可执行文件，只能通过 `cmd /c` 调用；
/// 失败时静默忽略——在 PowerShell / Windows Terminal 等 UTF-8 终端下本来也无需切换。
#[cfg(windows)]
fn enable_utf8_console() {
    let _ = std::process::Command::new("cmd")
        .args(["/c", "chcp 65001 >nul"])
        .status();
}

#[cfg(not(windows))]
fn enable_utf8_console() {}

fn print_help() {
    println!("PandaDict {VERSION} —— 泛型字典演示程序\n");
    println!("用法：");
    println!("  pandadict              进入交互式模式");
    println!("  pandadict demo         自动运行内置演示");
    println!("  pandadict --help       显示本帮助");
    println!("  pandadict --version    显示版本号\n");
    println!("交互式命令：");
    println!("  set <键> <值>      插入或更新（值可以包含空格）");
    println!("  get <键>           查询，未命中时显示错误信息");
    println!("  del <键>           删除，返回被删的值");
    println!("  has <键>           判断键是否存在");
    println!("  len                条目数量与容量");
    println!("  keys               列出所有键（按字典序）");
    println!("  values             列出所有值");
    println!("  all                列出所有键值对");
    println!("  find <前缀>        按前缀查找");
    println!("  load <数量>        批量插入测试数据");
    println!("  sort               用 OrderedDict 按字典序重排并输出");
    println!("  clear              清空字典");
    println!("  demo               运行内置演示（会清空当前字典）");
    println!("  help               显示本帮助");
    println!("  exit | quit        退出");
}

/// 交互式主循环：一行一条命令，读到 EOF 或 exit 退出。
fn run_repl() -> ExitCode {
    let mut dict: Dict<String, String> = Dict::new();

    println!("PandaDict {VERSION} 交互式模式");
    println!("输入 help 查看命令，exit 退出。\n");

    let stdin = io::stdin();
    loop {
        print!("panda> ");
        if let Err(e) = io::stdout().flush() {
            eprintln!("刷新输出失败：{e}");
            return ExitCode::FAILURE;
        }

        let mut line = String::new();
        match stdin.read_line(&mut line) {
            Ok(0) => {
                // EOF（例如管道输入结束），优雅退出
                println!();
                break;
            }
            Ok(_) => {}
            Err(e) => {
                eprintln!("读取输入失败：{e}");
                return ExitCode::FAILURE;
            }
        }

        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let ControlFlow::Break(()) = execute(&mut dict, line) {
            break;
        }
    }

    println!("再见。");
    ExitCode::SUCCESS
}

/// 执行一条命令，返回 `Break` 表示退出程序。
fn execute(dict: &mut Dict<String, String>, line: &str) -> ControlFlow<()> {
    // 第一段是命令，其余是参数（保留参数中的空格）
    let (command, argument) = match line.split_once(char::is_whitespace) {
        Some((head, tail)) => (head, tail.trim()),
        None => (line, ""),
    };

    match command {
        "set" => cmd_set(dict, argument),
        "get" => cmd_get(dict, argument),
        "del" | "rm" => cmd_del(dict, argument),
        "has" => println!("{}", dict.contains_key(argument)),
        "len" => println!(
            "条目数 {}，容量 {}，空 = {}",
            dict.len(),
            dict.capacity(),
            dict.is_empty()
        ),
        "keys" => {
            let mut keys: Vec<&str> = dict.keys().map(String::as_str).collect();
            keys.sort_unstable();
            println!("{keys:?}");
        }
        "values" => {
            let mut pairs: Vec<(&str, &str)> =
                dict.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            pairs.sort_unstable();
            let values: Vec<&str> = pairs.into_iter().map(|(_, v)| v).collect();
            println!("{values:?}");
        }
        "all" => {
            let mut pairs: Vec<(&str, &str)> =
                dict.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            pairs.sort_unstable();
            for (key, value) in pairs {
                println!("  {key} = {value}");
            }
        }
        "find" => cmd_find(dict, argument),
        "load" => cmd_load(dict, argument),
        "sort" => cmd_sort(dict),
        "clear" => {
            dict.clear();
            println!("已清空，当前条目数 {}", dict.len());
        }
        "demo" => {
            dict.clear();
            run_demo();
        }
        "help" | "?" => print_help(),
        "exit" | "quit" | "q" => return ControlFlow::Break(()),
        other => println!("未知命令：{other}（输入 help 查看可用命令）"),
    }
    ControlFlow::Continue(())
}

fn cmd_set(dict: &mut Dict<String, String>, argument: &str) {
    let Some((key, value)) = argument.split_once(char::is_whitespace) else {
        println!("用法：set <键> <值>");
        return;
    };
    let key = key.trim();
    let value = value.trim();
    if key.is_empty() {
        println!("键不能为空");
        return;
    }
    match dict.insert(key.to_string(), value.to_string()) {
        Some(old) => println!("已更新 {key}：{old} -> {value}"),
        None => println!("已插入 {key} = {value}"),
    }
}

fn cmd_get(dict: &Dict<String, String>, argument: &str) {
    // 这里刻意用 try_get：展示「键缺失时返回可读错误」而不是 None
    match dict.try_get(argument) {
        Ok(value) => println!("{argument} = {value}"),
        Err(e) => println!("查找失败：{e}"),
    }
}

fn cmd_del(dict: &mut Dict<String, String>, argument: &str) {
    match dict.take(argument) {
        Ok(value) => println!("已删除 {argument}（原值 {value}），剩余 {} 条", dict.len()),
        Err(e) => println!("删除失败：{e}"),
    }
}

fn cmd_find(dict: &Dict<String, String>, prefix: &str) {
    let mut hits: Vec<(&str, &str)> = dict
        .iter()
        .filter(|(k, _)| k.starts_with(prefix))
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    hits.sort_unstable();
    if hits.is_empty() {
        println!("没有以 \"{prefix}\" 开头的键");
        return;
    }
    println!("命中 {} 条：", hits.len());
    for (key, value) in hits {
        println!("  {key} = {value}");
    }
}

fn cmd_load(dict: &mut Dict<String, String>, argument: &str) {
    let count: usize = match argument.parse() {
        Ok(n) => n,
        Err(_) => {
            println!("用法：load <正整数数量>");
            return;
        }
    };
    if count == 0 || count > 1_000_000 {
        println!("数量需在 1 ~ 1,000,000 之间");
        return;
    }
    for i in 0..count {
        dict.insert(format!("key-{i:06}"), format!("value-{i}"));
    }
    println!(
        "已插入 {count} 条，当前共 {} 条，容量 {}",
        dict.len(),
        dict.capacity()
    );
}

/// 把内容导入 `OrderedDict` 后按字典序输出，展示有序字典的遍历顺序。
fn cmd_sort(dict: &Dict<String, String>) {
    if dict.is_empty() {
        println!("字典为空");
        return;
    }
    let ordered: OrderedDict<&str, &str> =
        dict.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    println!("按字典序输出（OrderedDict）：");
    for (key, value) in &ordered {
        println!("  {key} = {value}");
    }
}

/// 内置演示：覆盖增删改查、错误处理、Entry API 与有序字典。
fn run_demo() {
    println!("=== PandaDict 内置演示 ===\n");

    // 1. 增删改查
    let mut scores: Dict<&str, i32> = Dict::new();
    println!("1) 插入与更新");
    println!("   insert(rust, 95) -> {:?}", scores.insert("rust", 95));
    println!("   insert(go, 80)   -> {:?}", scores.insert("go", 80));
    println!(
        "   insert(rust,100) -> {:?}（返回被覆盖的旧值）",
        scores.insert("rust", 100)
    );

    println!("\n2) 查找与错误处理");
    println!("   get(rust)      -> {:?}", scores.get("rust"));
    println!("   try_get(go)    -> {:?}", scores.try_get("go").copied());
    match scores.try_get("cobol") {
        Ok(v) => println!("   cobol = {v}"),
        Err(e) => println!("   try_get(cobol) -> 错误：{e}"),
    }

    println!("\n3) Entry API 做词频统计（每次只查一次哈希）");
    let text = "the quick brown fox jumps over the lazy dog the";
    let mut freq: Dict<&str, usize> = Dict::new();
    for word in text.split_whitespace() {
        *freq.entry(word).or_insert(0) += 1;
    }
    let mut top: Vec<(&str, usize)> = freq.iter().map(|(k, v)| (*k, *v)).collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    println!("   文本：{text}");
    println!("   词频 Top3：{:?}", &top[..3.min(top.len())]);

    println!("\n4) 有序字典：遍历顺序确定，支持区间与最值");
    let mut ranking: OrderedDict<i32, &str> = OrderedDict::new();
    ranking.insert(300, "alice");
    ranking.insert(100, "bob");
    ranking.insert(200, "carol");
    let scoreboard: Vec<(i32, &str)> = ranking.iter().map(|(k, v)| (*k, *v)).collect();
    println!("   升序排行榜：{scoreboard:?}");
    println!("   最高分：{:?}", ranking.max().unwrap());
    println!("   区间 [150, 300]：{:?}", ranking.range(150..=300));

    println!("\n=== 演示结束 ===\n");
}
