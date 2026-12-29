//! 真实场景：词频统计 → Entry API 聚合 → 排行榜输出。
//!
//! 展示三件事：
//! 1. Entry API 如何用一次哈希查找完成「读改写」；
//! 2. 哈希字典（不关心顺序）与有序字典（关心顺序）如何配合；
//! 3. 如何借助 trait 写出与容器无关的通用代码。
//!
//! 运行：`cargo run --example word_frequency`

use panda_dict::{count_where, Dict, OrderedDict};

const TEXT: &str = "\
the quick brown fox jumps over the lazy dog \
the panda eats bamboo and the panda sleeps";

fn main() {
    println!("=== 词频统计 ===\n");

    // ------------------------------------------------------------------
    // 1. 统计：Entry API 只做一次查找
    // ------------------------------------------------------------------
    let mut freq: Dict<&str, usize> = Dict::with_capacity(16);
    for word in TEXT.split_whitespace() {
        *freq.entry(word).or_insert(0) += 1;
    }

    println!("总词数：{}", freq.values().sum::<usize>());
    println!("去重词数：{}", freq.len());
    println!(
        "出现 >= 2 次的词：{} 个\n",
        count_where(&freq, |_, v| *v >= 2)
    );

    // ------------------------------------------------------------------
    // 2. 反转成「词频 -> 单词列表」，用有序字典输出排行榜
    // ------------------------------------------------------------------
    let mut by_count: OrderedDict<usize, Vec<&str>> = OrderedDict::new();
    for (word, count) in &freq {
        match by_count.get_mut(count) {
            Some(words) => {
                words.push(*word);
                words.sort_unstable();
            }
            None => {
                by_count.insert(*count, vec![*word]);
            }
        }
    }

    println!("排行榜（按词频升序，括号内为并列词数）：");
    for (count, words) in by_count.iter().rev() {
        println!("  {count} 次 -> {:?}", words);
    }

    // ------------------------------------------------------------------
    // 3. Top-N：直接取最大的键
    // ------------------------------------------------------------------
    let (top_count, top_words) = by_count.max().unwrap();
    println!("\n最高频：{} 次，词为 {:?}", top_count, top_words);

    // ------------------------------------------------------------------
    // 4. 区间查询：中等频次的词
    // ------------------------------------------------------------------
    let range = by_count.range(2..=3);
    println!("\n出现 2~3 次的分组数：{}", range.len());
    for (count, words) in range {
        println!("  {count} 次 -> {:?}", words);
    }

    // ------------------------------------------------------------------
    // 5. 清洗：去掉停用词（retain 原地过滤）
    // ------------------------------------------------------------------
    let stop_words = ["the", "and", "over"];
    freq.retain(|word, _| !stop_words.contains(word));
    println!("\n去掉停用词后剩余 {} 个词", freq.len());
    let mut rest: Vec<&str> = freq.keys().copied().collect();
    rest.sort_unstable();
    println!("剩余词表：{rest:?}");

    println!("\n=== 演示结束 ===");
}
