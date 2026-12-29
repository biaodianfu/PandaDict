//! 基础用法演示：增删改查、遍历、容量与错误处理。
//!
//! 运行：`cargo run --example basic_usage`

use panda_dict::{Dict, DictError, OrderedDict};

fn main() {
    println!("=== PandaDict 基础用法 ===\n");

    // ------------------------------------------------------------------
    // 1. 插入与更新
    // ------------------------------------------------------------------
    let mut scores: Dict<&str, i32> = Dict::new();
    println!(
        "插入 rust=95      -> 返回旧值 {:?}",
        scores.insert("rust", 95)
    );
    println!(
        "插入 go=80        -> 返回旧值 {:?}",
        scores.insert("go", 80)
    );
    println!(
        "更新 rust=100     -> 返回旧值 {:?}",
        scores.insert("rust", 100)
    );

    // 严格插入：键已存在时报错而不是覆盖
    match scores.try_insert("rust", 0) {
        Ok(_) => println!("try_insert 意外成功"),
        Err(DictError::KeyAlreadyExists { key }) => {
            println!("try_insert rust   -> 拒绝覆盖，错误：键 {key} 已存在");
        }
        Err(e) => println!("其他错误：{e}"),
    }
    println!();

    // ------------------------------------------------------------------
    // 2. 查找：Option 风格 vs Result 风格
    // ------------------------------------------------------------------
    println!("get(rust)         -> {:?}", scores.get("rust"));
    println!("try_get(go)       -> {:?}", scores.try_get("go").unwrap());
    match scores.try_get("cobol") {
        Ok(v) => println!("cobol = {v}"),
        Err(e) => println!("try_get(cobol)    -> 错误：{e}"),
    }
    println!("contains_key(go)  -> {}", scores.contains_key("go"));
    println!("下标语法 scores[\"rust\"] = {}", scores["rust"]);
    println!();

    // ------------------------------------------------------------------
    // 3. 遍历
    // ------------------------------------------------------------------
    println!("遍历所有条目：");
    for (key, value) in &scores {
        println!("  {key:>6} => {value}");
    }
    println!("len = {}, capacity = {}", scores.len(), scores.capacity());
    println!("键：{:?}", {
        let mut keys: Vec<&str> = scores.keys().copied().collect();
        keys.sort_unstable();
        keys
    });
    println!();

    // ------------------------------------------------------------------
    // 4. 就地修改：values_mut / iter_mut / update
    // ------------------------------------------------------------------
    for value in scores.values_mut() {
        *value += 5;
    }
    println!("全体 +5 后：{:?}", sorted_pairs(&scores));

    scores.update("go", |v| *v *= 2).expect("go 一定存在");
    println!("go 翻倍后：{:?}", scores.get("go"));

    if let Err(e) = scores.update("haskell", |v| *v += 1) {
        println!("更新不存在的键 -> 错误：{e}");
    }
    println!();

    // ------------------------------------------------------------------
    // 5. 删除
    // ------------------------------------------------------------------
    println!("remove(go)        -> {:?}", scores.remove("go"));
    println!("remove(go) 再次   -> {:?}", scores.remove("go"));
    match scores.take("rust") {
        Ok(v) => println!("take(rust)        -> Ok({v})"),
        Err(e) => println!("take(rust)        -> Err({e})"),
    }
    match scores.take("rust") {
        Ok(v) => println!("take(rust) 再次   -> Ok({v})"),
        Err(e) => println!("take(rust) 再次   -> Err({e})"),
    }
    println!();

    // ------------------------------------------------------------------
    // 6. 过滤与容量
    // ------------------------------------------------------------------
    let mut numbers: Dict<i32, i32> = (0..10).map(|i| (i, i * i)).collect();
    println!(
        "原始数据共 {} 条，容量 {}",
        numbers.len(),
        numbers.capacity()
    );
    numbers.retain(|k, _| k % 2 == 0);
    println!("保留偶数键后：{:?}", sorted_pairs(&numbers));
    numbers.shrink_to_fit();
    println!("shrink_to_fit 后容量 = {}", numbers.capacity());
    println!();

    // ------------------------------------------------------------------
    // 7. 有序字典：遍历顺序确定
    // ------------------------------------------------------------------
    let mut ordered: OrderedDict<&str, i32> = OrderedDict::new();
    ordered.insert("banana", 3);
    ordered.insert("apple", 5);
    ordered.insert("cherry", 1);
    println!("有序字典按字母序遍历：");
    for (k, v) in &ordered {
        println!("  {k:>8} => {v}");
    }
    println!("最小键：{:?}", ordered.min().unwrap());
    println!("最大键：{:?}", ordered.max().unwrap());
    println!("区间 [\"b\", \"c\")：{:?}", ordered.range("b".."c"));

    println!("\n=== 演示结束 ===");
}

/// 把字典内容按 (键, 值) 排序后输出，避免哈希顺序不稳定带来的阅读困扰。
///
/// 注意这里对键、值都是泛型的：只要它们可比较、可拷贝即可。
fn sorted_pairs<K: Ord + Copy, V: Ord + Copy>(dict: &Dict<K, V>) -> Vec<(K, V)> {
    let mut pairs: Vec<(K, V)> = dict.iter().map(|(k, v)| (*k, *v)).collect();
    pairs.sort_unstable();
    pairs
}
