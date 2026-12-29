//! 字典操作统一的错误类型与结果别名。
//!
//! 本 crate 中可恢复的业务错误（缺少键、重复键、下标越界、容量溢出等）都通过
//! [`DictResult<T>`]（也就是 `Result<T, [DictError]>`）表达，而不是直接 `panic!`。
//! 按 Rust 惯例，下标运算符 `dict[key]` 在键缺失时会 panic；详见 crate 文档。
//!
//! 设计原则：
//!
//! * **可判定**：错误信息里带上出错的键（`Debug` 格式化）和当前字典规模，便于定位。
//! * **可恢复**：调用方可以 `match` 出具体错误分支，决定是补默认值、重试还是上报。
//! * **零分配优先**：只有在真正构造错误时才做一次字符串格式化。
//!
//! ```
//! use panda_dict::{Dict, DictError, DictResult};
//!
//! let mut dict: Dict<&str, i32> = Dict::new();
//! dict.insert("a", 1);
//!
//! let found: DictResult<&i32> = dict.try_get("a");
//! assert_eq!(found.unwrap(), &1);
//!
//! let missing = dict.try_get("b");
//! assert!(matches!(missing, Err(DictError::KeyNotFound { .. })));
//! ```

use std::error::Error;
use std::fmt;

/// 字典操作统一的结果别名：`Result<T, `[`DictError`]`>`。
///
/// ```
/// use panda_dict::{Dict, DictResult};
///
/// fn read(dict: &Dict<&str, i32>, key: &str) -> DictResult<i32> {
///     dict.try_get(key).copied()
/// }
///
/// let dict = Dict::from([("a", 1)]);
/// assert_eq!(read(&dict, "a").unwrap(), 1);
/// assert!(read(&dict, "b").is_err());
/// ```
pub type DictResult<T> = Result<T, DictError>;

/// 字典操作中可能出现的全部错误。
///
/// 该类型实现了 [`std::fmt::Display`] 与 [`std::error::Error`]，
/// 可以直接放进 `Box<dyn Error>` 或配合 `anyhow` / `thiserror` 生态使用。
///
/// # 示例
///
/// ```
/// use panda_dict::{Dict, DictError};
///
/// let mut dict: Dict<String, i32> = Dict::new();
/// dict.insert("only".to_string(), 1);
///
/// match dict.try_get(&"missing".to_string()) {
///     Ok(v) => println!("value = {v}"),
///     Err(DictError::KeyNotFound { key, len }) => {
///         assert_eq!(key, "\"missing\"");
///         assert_eq!(len, 1);
///     }
///     Err(e) => panic!("unexpected error: {e}"),
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DictError {
    /// 访问了一个不存在的键。
    ///
    /// 由 [`Dict::try_get`](crate::Dict::try_get)、
    /// [`Dict::take`](crate::Dict::take)、
    /// [`Dict::update`](crate::Dict::update) 等方法返回。
    KeyNotFound {
        /// 出错时被查找的键，`Debug` 格式化后的文本。
        key: String,
        /// 出错时字典里的条目数量，用于判断是否整体为空、是否刚刚被清空等。
        len: usize,
    },

    /// 试图插入一个已经存在的键。
    ///
    /// 由 [`Dict::try_insert`](crate::Dict::try_insert) 返回；
    /// 普通的 [`Dict::insert`](crate::Dict::insert) 会覆盖旧值而不报错。
    KeyAlreadyExists {
        /// 已经存在的键，`Debug` 格式化后的文本。
        key: String,
    },

    /// 对空字典调用了「至少需要一条记录」的操作。
    ///
    /// 例如 [`OrderedDict::min`](crate::OrderedDict::min)、
    /// [`OrderedDict::pop_first`](crate::OrderedDict::pop_first)。
    EmptyDict {
        /// 触发该错误的操作名，便于日志排查。
        operation: &'static str,
    },

    /// 按位置随机访问时下标越界。
    ///
    /// 由 [`OrderedDict::get_index`](crate::OrderedDict::get_index) 返回。
    IndexOutOfBounds {
        /// 请求的下标。
        index: usize,
        /// 当前可用长度。
        len: usize,
    },

    /// 预留容量超过可容纳上限（通常是把 `usize::MAX` 当成容量传入）。
    ///
    /// `requested` 与 `max` 都是**条目数量**（与
    /// [`Dict::capacity`](crate::Dict::capacity) 同单位），而不是内部桶数量。
    CapacityOverflow {
        /// 请求容纳的条目数量。
        requested: usize,
        /// 允许的最大条目数量（[`MAX_CAPACITY`]）。
        max: usize,
    },

    /// 容量参数非法。
    ///
    /// 当前核心容器的 `with_capacity(0)` 与 `reserve(0)` 都是合法的（表示不做预留），
    /// 超过上限则返回 [`DictError::CapacityOverflow`]，因此核心容器目前不会产生该变体。
    /// 该变体及 [`DictError::invalid_capacity`] 构造函数保留给调用方或后续 API
    /// 表达自定义的容量参数错误。
    InvalidCapacity {
        /// 被拒绝的容量值。
        capacity: usize,
        /// 拒绝原因。
        reason: &'static str,
    },
}

impl DictError {
    /// 构造一个 [`DictError::KeyNotFound`]。
    ///
    /// 任意实现了 [`fmt::Debug`] 的键类型都可以使用。
    ///
    /// ```
    /// use panda_dict::DictError;
    ///
    /// let e = DictError::key_not_found(&"missing", 3);
    /// assert!(e.to_string().contains("missing"));
    /// ```
    #[must_use]
    pub fn key_not_found<K: fmt::Debug + ?Sized>(key: &K, len: usize) -> Self {
        Self::KeyNotFound {
            key: format!("{key:?}"),
            len,
        }
    }

    /// 构造一个 [`DictError::KeyAlreadyExists`]。
    ///
    /// ```
    /// use panda_dict::DictError;
    ///
    /// let e = DictError::key_already_exists(&"dup");
    /// assert!(e.to_string().contains("dup"));
    /// ```
    #[must_use]
    pub fn key_already_exists<K: fmt::Debug + ?Sized>(key: &K) -> Self {
        Self::KeyAlreadyExists {
            key: format!("{key:?}"),
        }
    }

    /// 构造一个 [`DictError::EmptyDict`]。
    ///
    /// ```
    /// use panda_dict::{Dict, DictError};
    ///
    /// let dict: Dict<i32, i32> = Dict::new();
    /// let e = DictError::empty_dict("min");
    /// assert!(e.to_string().contains("min"));
    /// ```
    #[must_use]
    pub fn empty_dict(operation: &'static str) -> Self {
        Self::EmptyDict { operation }
    }

    /// 构造一个 [`DictError::IndexOutOfBounds`]。
    ///
    /// ```
    /// use panda_dict::DictError;
    ///
    /// let e = DictError::index_out_of_bounds(9, 2);
    /// assert!(e.to_string().contains('9'));
    /// ```
    #[must_use]
    pub fn index_out_of_bounds(index: usize, len: usize) -> Self {
        Self::IndexOutOfBounds { index, len }
    }

    /// 构造一个 [`DictError::CapacityOverflow`]；`requested` 以条目数量为单位。
    ///
    /// ```
    /// use panda_dict::DictError;
    ///
    /// let e = DictError::capacity_overflow(usize::MAX);
    /// assert!(e.to_string().contains("容量"));
    /// ```
    #[must_use]
    pub fn capacity_overflow(requested: usize) -> Self {
        Self::CapacityOverflow {
            requested,
            max: MAX_CAPACITY,
        }
    }

    /// 构造一个 [`DictError::InvalidCapacity`]。
    ///
    /// 当前核心容器不会生成该变体；它可供调用方表达自己的容量校验错误。
    ///
    /// ```
    /// use panda_dict::DictError;
    ///
    /// let e = DictError::invalid_capacity(3, "调用方拒绝的容量");
    /// assert!(e.to_string().contains("调用方拒绝的容量"));
    /// ```
    #[must_use]
    pub fn invalid_capacity(capacity: usize, reason: &'static str) -> Self {
        Self::InvalidCapacity { capacity, reason }
    }
}

/// 字典允许的最大**条目容量**（[`Dict::capacity`](crate::Dict::capacity) 的上限）。
///
/// 桶数量始终保持为 2 的幂且不超过 `1 << 31`，装载因子为 7/8，
/// 因此可容纳的条目数上限为 `(1 << 31) / 8 * 7 = 1_879_048_192`。
/// 这也远小于链地址法 `u32` 下标哨兵允许的条目数量，绝不会发生下标回绕。
pub const MAX_CAPACITY: usize = (1 << 31) / 8 * 7;

impl fmt::Display for DictError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DictError::KeyNotFound { key, len } => write!(
                f,
                "键 `{key}` 不存在；当前字典共 {len} 个条目，可改用 `get` 或 `entry` API"
            ),
            DictError::KeyAlreadyExists { key } => {
                write!(
                    f,
                    "键 `{key}` 已存在；如需覆盖请使用 `insert`，如需更新请使用 `update`"
                )
            }
            DictError::EmptyDict { operation } => {
                write!(f, "字典为空，无法执行 `{operation}`；请先插入至少一条记录")
            }
            DictError::IndexOutOfBounds { index, len } => {
                write!(f, "下标 {index} 越界；合法范围是 0..{len}")
            }
            DictError::CapacityOverflow { requested, max } => {
                write!(f, "请求条目容量 {requested} 超出上限 {max}")
            }
            DictError::InvalidCapacity { capacity, reason } => {
                write!(f, "非法容量 {capacity}：{reason}")
            }
        }
    }
}

impl Error for DictError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_not_found_formats_key_with_debug() {
        let err = DictError::key_not_found(&"abc", 7);
        assert_eq!(
            err,
            DictError::KeyNotFound {
                key: "\"abc\"".to_string(),
                len: 7
            }
        );
        assert!(err.to_string().contains("\"abc\""));
    }

    #[test]
    fn key_already_exists_message_is_actionable() {
        let err = DictError::key_already_exists(&42);
        assert!(matches!(err, DictError::KeyAlreadyExists { .. }));
        assert!(err.to_string().contains("42"));
    }

    #[test]
    fn empty_dict_keeps_operation_name() {
        let err = DictError::empty_dict("min");
        assert_eq!(err, DictError::EmptyDict { operation: "min" });
    }

    #[test]
    fn index_out_of_bounds_message() {
        let err = DictError::index_out_of_bounds(5, 3);
        assert_eq!(err, DictError::IndexOutOfBounds { index: 5, len: 3 });
        assert!(err.to_string().contains("0..3"));
    }

    #[test]
    fn capacity_errors() {
        let overflow = DictError::capacity_overflow(usize::MAX);
        assert_eq!(
            overflow,
            DictError::CapacityOverflow {
                requested: usize::MAX,
                max: MAX_CAPACITY
            }
        );

        let invalid = DictError::invalid_capacity(3, "调用方拒绝的容量");
        assert_eq!(
            invalid,
            DictError::InvalidCapacity {
                capacity: 3,
                reason: "调用方拒绝的容量"
            }
        );
    }

    #[test]
    fn error_is_compatible_with_std_error_trait() {
        let boxed: Box<dyn Error> = Box::new(DictError::empty_dict("max"));
        assert_ne!(boxed.to_string(), "");
    }

    #[test]
    fn errors_are_clone_and_comparable() {
        let a = DictError::key_not_found(&1, 1);
        #[allow(clippy::redundant_clone)]
        let b = a.clone();
        assert_eq!(a, b);
    }
}
