//! # PandaDict
//!
//! 一个**零依赖、全安全代码**的 Rust 泛型字典（键值对）库。
//!
//! 提供两种实现，通过统一的 [`Dictionary`] trait 抽象：
//!
//! | 类型 | 键约束 | 查找 | 顺序 | 适用场景 |
//! |---|---|---|---|---|
//! | [`Dict`] | `Eq + Hash` | 均摊 O(1) | 不确定 | 通用增删改查、大字典 |
//! | [`OrderedDict`] | `Ord` | O(log n) | 键升序 | 区间查询、排行榜、最值 |
//!
//! ## 五分钟上手
//!
//! ```
//! use panda_dict::{Dict, DictError, DictResult};
//!
//! // 1) 插入 / 更新：insert 返回被覆盖的旧值
//! let mut scores: Dict<&str, i32> = Dict::new();
//! assert_eq!(scores.insert("rust", 95), None);
//! assert_eq!(scores.insert("rust", 100), Some(95));
//!
//! // 2) 查找：Option 风格与 Result 风格并存
//! assert_eq!(scores.get("rust"), Some(&100));
//! assert_eq!(scores.try_get("rust").unwrap(), &100);
//! let missing: DictResult<&i32> = scores.try_get("go");
//! assert!(matches!(missing, Err(DictError::KeyNotFound { .. })));
//!
//! // 3) 删除：remove 返回旧值；take 在缺失时报错
//! assert_eq!(scores.remove("rust"), Some(100));
//! assert!(scores.is_empty());
//!
//! // 4) 遍历
//! scores.insert("a", 1);
//! scores.insert("b", 2);
//! let sum: i32 = scores.values().sum();
//! assert_eq!(sum, 3);
//! assert_eq!(scores.len(), 2);
//! ```
//!
//! ## 泛型与可复用性
//!
//! 键、值、哈希器三者均可替换；值类型**没有任何约束**，
//! 可以是 `Vec<T>`、`HashMap`、或是你自己的结构体：
//!
//! ```
//! use panda_dict::Dict;
//!
//! #[derive(Debug, PartialEq)]
//! struct User { name: String, tags: Vec<String> }
//!
//! let mut dict: Dict<u64, User> = Dict::new();
//! dict.insert(1, User { name: "panda".into(), tags: vec!["admin".into()] });
//! assert_eq!(dict[&1].name, "panda");
//! ```
//!
//! 业务函数可以只依赖 [`Dictionary`] trait，从而对两种实现都生效：
//!
//! ```
//! use panda_dict::{Dict, Dictionary, OrderedDict};
//!
//! /// 统计奇数值的条目数量——与底层容器无关
//! fn odd_count<K, D: Dictionary<K, i32>>(dict: &D) -> usize {
//!     dict.iter().filter(|(_, v)| *v % 2 == 1).count()
//! }
//!
//! let hash: Dict<&str, i32> = Dict::from([("a", 1), ("b", 2)]);
//! let ordered: OrderedDict<&str, i32> = OrderedDict::from([("a", 1), ("b", 2)]);
//! assert_eq!(odd_count(&hash), 1);
//! assert_eq!(odd_count(&ordered), 1);
//! ```
//!
//! ## 错误处理哲学
//!
//! * **可恢复错误用 `Result`**：键不存在、重复插入、下标越界、容量溢出等
//!   可恢复失败都提供返回 [`DictResult<T>`] 的 API，而不是直接 panic；
//! * **明确标注的 panic**：下标运算符 `dict[key]` 在键缺失时按 Rust 惯例 panic
//!   （请改用 `get` / `try_get`）；容量超过硬性上限时也会立即停止并给出说明，
//!   而不会回绕下标、破坏内部链表；
//! * **错误信息可操作**：错误里带上出错的键（`Debug` 文本）与字典规模，
//!   并提示应该改用哪个 API；
//! * **多一种选择**：`get` 返回 `Option` 便于 `?` 之外的组合，
//!   `try_get` 返回 `Result` 便于携带上下文。
//!
//! ```
//! use panda_dict::{Dict, DictError};
//!
//! fn bump(dict: &mut Dict<&str, i32>, key: &str) -> Result<(), DictError> {
//!     dict.update(key, |v| *v += 1)?; // 键不存在时直接把错误传出去
//!     Ok(())
//! }
//!
//! let mut dict = Dict::new();
//! assert!(bump(&mut dict, "hits").is_err()); // 拒绝隐式插入
//! dict.insert("hits", 0);
//! bump(&mut dict, "hits").unwrap();
//! assert_eq!(dict["hits"], 1);
//! ```
//!
//! ## 目录结构
//!
//! ```text
//! src/
//! ├── lib.rs      # crate 根：文档、模块声明与统一重导出
//! ├── error.rs    # DictError / DictResult
//! ├── traits.rs   # Dictionary trait（GAT 迭代器）
//! ├── map.rs      # Dict：哈希字典（链地址法）
//! ├── iter.rs     # Dict 的全部迭代器
//! ├── entry.rs    # Entry API：一次查找完成读改写
//! ├── ordered.rs  # OrderedDict：有序字典（二分查找）
//! └── algo.rs     # 基于 trait 的通用算法
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![deny(rustdoc::broken_intra_doc_links)]
#![warn(clippy::all, clippy::pedantic)]
// 错误场景统一使用中文的「# 错误」小节描述，故关闭英文版 `# Errors` 检查。
#![allow(clippy::missing_errors_doc)]
// 文档是中文的，`doc_markdown` 面向英文散文设计，会对中文语境产生大量误报。
#![allow(clippy::doc_markdown)]

pub mod algo;
pub mod entry;
pub mod error;
pub mod iter;
pub mod map;
pub mod ordered;
pub mod traits;

// MDict 词典解析需要 zlib，属于可选能力，在 `mdict` feature 下才编译。
#[cfg(feature = "mdict")]
pub mod mdict;

pub use algo::{assert_same, count_where, invert, invert_unique, keys_of, merge};
pub use entry::{Entry, OccupiedEntry, VacantEntry};
pub use error::{DictError, DictResult, MAX_CAPACITY};
pub use iter::{Drain, IntoIter, Iter, IterMut, Keys, Values, ValuesMut};
pub use map::Dict;
pub use ordered::OrderedDict;
pub use traits::{debug_summary, Dictionary};

/// 库版本号，便于在日志或诊断信息中打印。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_api_is_reachable_from_crate_root() {
        let mut dict: Dict<&str, i32> = Dict::new();
        dict.insert("a", 1);
        assert_eq!(dict.get("a"), Some(&1));
        assert_ne!(VERSION, "");
    }

    #[test]
    fn both_implementations_satisfy_the_trait() {
        fn size_of<K, D: Dictionary<K, i32>>(dict: &D) -> usize {
            dict.len()
        }

        let mut hash: Dict<i32, i32> = Dict::new();
        hash.insert(1, 1);
        let mut ordered: OrderedDict<i32, i32> = OrderedDict::new();
        ordered.insert(1, 1);

        assert_eq!(size_of(&hash), 1);
        assert_eq!(size_of(&ordered), 1);
    }

    #[test]
    fn end_to_end_workflow() {
        // 模拟一次「词频统计 → 排序输出」的完整流程
        let text = "the quick brown fox jumps over the lazy dog the";
        let mut freq: Dict<&str, usize> = Dict::new();
        for word in text.split_whitespace() {
            *freq.entry(word).or_insert(0) += 1;
        }
        assert_eq!(freq["the"], 3);
        assert_eq!(freq.len(), 8);

        // 转成有序字典后即可按词频升序输出，并直接取 Top-N
        let mut ranking: OrderedDict<usize, Vec<&str>> = OrderedDict::new();
        for (word, count) in &freq {
            match ranking.get_mut(count) {
                Some(words) => words.push(*word),
                None => {
                    ranking.insert(*count, vec![*word]);
                }
            }
        }
        let (top_count, top_words) = ranking.max().unwrap();
        assert_eq!(*top_count, 3);
        assert_eq!(top_words.len(), 1);
        assert_eq!(top_words[0], "the");
    }
}
