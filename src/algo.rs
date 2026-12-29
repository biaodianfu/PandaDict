//! 建立在 [`Dictionary`] 抽象之上的通用算法。
//!
//! 这里的所有函数都只依赖 trait，而不依赖具体容器，
//! 因此同一份代码可以同时作用于 [`Dict`] 与 [`crate::OrderedDict`]——
//! 这正是泛型设计带来的复用性。

use std::hash::Hash;

use crate::error::{DictError, DictResult};
use crate::map::Dict;
use crate::traits::Dictionary;

/// 把 `other` 合并进 `target`：已存在的键用 `combine` 归并，其余直接插入。
///
/// # 泛型参数
///
/// * `K` —— 键类型（需要 `Clone`，因为要把它从 `other` 搬进 `target`）。
/// * `V` —— 值类型（需要 `Clone`）。
/// * `D` —— 任意实现了 [`Dictionary`] 的容器。
/// * `F` —— 冲突归并函数，参数为「键、旧值、新值」。
///
/// 冲突时旧值会先被克隆，`combine` 成功返回后才用结果覆盖 `target` 中的旧条目；
/// 因此在克隆或 `combine` 发生 panic 时，`target` 里原有的键值对不会被删除或丢失。
///
/// # 示例
///
/// ```
/// use panda_dict::{merge, Dict, OrderedDict};
///
/// let mut a: Dict<&str, i32> = Dict::from([("x", 1), ("y", 2)]);
/// let b: Dict<&str, i32> = Dict::from([("y", 20), ("z", 30)]);
/// merge(&mut a, &b, |_key, old, new| old + new);
///
/// assert_eq!(a["x"], 1);
/// assert_eq!(a["y"], 22);
/// assert_eq!(a["z"], 30);
///
/// // 换成有序字典，同一份 merge 依然可用
/// let mut o: OrderedDict<&str, i32> = OrderedDict::from([("x", 1)]);
/// let p: OrderedDict<&str, i32> = OrderedDict::from([("x", 100)]);
/// merge(&mut o, &p, |_key, old, new| old + new);
/// assert_eq!(o.get("x"), Some(&101));
/// ```
pub fn merge<K, V, D, F>(target: &mut D, other: &D, mut combine: F)
where
    K: Clone,
    V: Clone,
    D: Dictionary<K, V>,
    F: FnMut(&K, V, V) -> V,
{
    for (key, new_value) in other.iter() {
        let new_value = new_value.clone();
        if let Some(old_value) = target.get(key) {
            // 不先 remove 旧条目：克隆旧值或调用 combine 时若 panic，target 保持原样。
            // 新键同样要等 key.clone() 成功后才调用 insert，因此 key 克隆 panic
            // 也不会影响已有条目。
            let merged = combine(key, old_value.clone(), new_value);
            target.insert(key.clone(), merged);
        } else {
            target.insert(key.clone(), new_value);
        }
    }
}

/// 键值互换：把 `Dict<K, V>` 变成 `Dict<V, K>`。
///
/// 由于值可能重复，只保留「最后一个」出现的键（遍历顺序不确定时结果也不确定）。
///
/// # 错误
///
/// 若需要严格的一一映射，请改用 [`invert_unique`]。
///
/// # 示例
///
/// ```
/// use panda_dict::{invert, Dict};
///
/// let dict = Dict::from([("a", 1), ("b", 2)]);
/// let flipped: Dict<i32, &str> = invert(&dict);
/// assert_eq!(flipped.get(&1), Some(&"a"));
/// assert_eq!(flipped.get(&2), Some(&"b"));
/// ```
#[must_use]
pub fn invert<K, V>(dict: &Dict<K, V>) -> Dict<V, K>
where
    K: Hash + Eq + Clone,
    V: Hash + Eq + Clone,
{
    let mut flipped = Dict::with_capacity(dict.len());
    for (key, value) in dict {
        flipped.insert(value.clone(), key.clone());
    }
    flipped
}

/// 严格版键值互换：值重复时返回 [`DictError::KeyAlreadyExists`]。
///
/// # 示例
///
/// ```
/// use panda_dict::{invert_unique, Dict};
///
/// let ok = Dict::from([("a", 1), ("b", 2)]);
/// assert!(invert_unique(&ok).is_ok());
///
/// let dup = Dict::from([("a", 1), ("b", 1)]);
/// assert!(invert_unique(&dup).is_err());
/// ```
pub fn invert_unique<K, V>(dict: &Dict<K, V>) -> DictResult<Dict<V, K>>
where
    K: Hash + Eq + Clone + std::fmt::Debug,
    V: Hash + Eq + Clone + std::fmt::Debug,
{
    let mut flipped = Dict::with_capacity(dict.len());
    for (key, value) in dict {
        flipped.try_insert(value.clone(), key.clone()).map(|_| ())?;
    }
    Ok(flipped)
}

/// 统计任意字典中满足谓词的条目数量。
///
/// ```
/// use panda_dict::{count_where, Dict, OrderedDict};
///
/// let dict = Dict::from([("a", 1), ("b", 2), ("c", 3)]);
/// assert_eq!(count_where(&dict, |_, v| *v % 2 == 1), 2);
///
/// let ordered = OrderedDict::from([("a", 1), ("b", 2)]);
/// assert_eq!(count_where(&ordered, |_, v| *v > 1), 1);
/// ```
#[must_use]
pub fn count_where<K, V, D, F>(dict: &D, mut predicate: F) -> usize
where
    D: Dictionary<K, V>,
    F: FnMut(&K, &V) -> bool,
{
    // 注意：`filter` 传进来的是 `&(&K, &V)`，这里解一层引用，
    // 让调用方拿到的就是 `&K` / `&V`，与 `Dictionary::get` 的手感保持一致。
    dict.iter().filter(|(k, v)| predicate(*k, *v)).count()
}

/// 取出字典中所有键的引用（顺序取决于具体实现）。
///
/// ```
/// use panda_dict::{keys_of, Dict};
///
/// let dict = Dict::from([("a", 1), ("b", 2)]);
/// let mut keys = keys_of(&dict);
/// keys.sort_unstable(); // 需要 Ord 时由调用方自行排序
/// assert_eq!(keys, vec![&"a", &"b"]);
/// ```
pub fn keys_of<'a, K, V, D>(dict: &'a D) -> Vec<&'a K>
where
    K: 'a,
    V: 'a,
    D: Dictionary<K, V>,
{
    dict.iter().map(|(k, _)| k).collect()
}
/// 断言两个字典内容一致，用于测试或校验场景。
///
/// # 错误
///
/// * [`DictError::KeyNotFound`] —— 某一侧的键在另一侧不存在；
/// * 长度不一致时同样返回 `KeyNotFound`（附带长度信息）。
///
/// ```
/// use panda_dict::{assert_same, Dict};
///
/// let a = Dict::from([("a", 1)]);
/// let b = Dict::from([("a", 1)]);
/// assert!(assert_same(&a, &b).is_ok());
///
/// let c = Dict::from([("a", 2)]);
/// assert!(assert_same(&a, &c).is_err());
/// ```
pub fn assert_same<K, V, D>(left: &D, right: &D) -> DictResult<()>
where
    K: std::fmt::Debug,
    V: PartialEq + std::fmt::Debug,
    D: Dictionary<K, V>,
{
    if left.len() != right.len() {
        return Err(DictError::key_not_found(
            &format!("长度不一致：{} vs {}", left.len(), right.len()),
            right.len(),
        ));
    }
    for (key, value) in left.iter() {
        match right.get(key) {
            Some(other) if other == value => {}
            Some(other) => {
                return Err(DictError::key_not_found(
                    &format!("值不一致：{key:?} => {value:?} vs {other:?}"),
                    right.len(),
                ));
            }
            None => return Err(DictError::key_not_found(key, right.len())),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::OrderedDict;
    use std::hash::Hasher;
    use std::panic::{catch_unwind, AssertUnwindSafe};

    #[test]
    fn merge_sums_overlapping_keys() {
        let mut a: Dict<&str, i32> = Dict::from([("x", 1), ("y", 2)]);
        let b: Dict<&str, i32> = Dict::from([("y", 20), ("z", 30)]);
        merge(&mut a, &b, |_k, old, new| old + new);
        assert_eq!(a.len(), 3);
        assert_eq!(a["x"], 1);
        assert_eq!(a["y"], 22);
        assert_eq!(a["z"], 30);
    }

    #[test]
    fn merge_works_for_ordered_dict_too() {
        let mut a: OrderedDict<&str, String> = OrderedDict::from([("x", "a".to_string())]);
        let b: OrderedDict<&str, String> = OrderedDict::from([("x", "b".to_string())]);
        merge(&mut a, &b, |_k, old, new| format!("{old}{new}"));
        assert_eq!(a.get("x").map(String::as_str), Some("ab"));
    }

    #[test]
    fn invert_swaps_roles() {
        let dict = Dict::from([("a", 1), ("b", 2)]);
        let flipped = invert(&dict);
        assert_eq!(flipped.len(), 2);
        assert_eq!(flipped.get(&1), Some(&"a"));
    }

    #[test]
    fn invert_unique_detects_duplicate_values() {
        let ok = Dict::from([("a", 1), ("b", 2)]);
        assert_eq!(invert_unique(&ok).unwrap().get(&2), Some(&"b"));

        let dup = Dict::from([("a", 1), ("b", 1)]);
        assert!(matches!(
            invert_unique(&dup),
            Err(DictError::KeyAlreadyExists { .. })
        ));
    }

    #[test]
    fn count_where_and_keys_of() {
        let dict = Dict::from([("a", 1), ("b", 2), ("c", 3)]);
        assert_eq!(count_where(&dict, |_, v| *v % 2 == 1), 2);
        assert_eq!(keys_of(&dict).len(), 3);
    }

    #[test]
    fn assert_same_catches_differences() {
        let a = Dict::from([("a", 1)]);
        let b = Dict::from([("a", 1)]);
        let c = Dict::from([("a", 2)]);
        let d = Dict::from([("a", 1), ("b", 2)]);
        assert!(assert_same(&a, &b).is_ok());
        assert!(assert_same(&a, &c).is_err());
        assert!(assert_same(&a, &d).is_err());
    }

    #[test]
    fn merge_keeps_old_entry_when_combine_panics() {
        let mut target: Dict<&str, i32> = Dict::from([("keep", 1), ("merge", 2)]);
        let other: Dict<&str, i32> = Dict::from([("merge", 20)]);

        let result = catch_unwind(AssertUnwindSafe(|| {
            merge(&mut target, &other, |_key, _old, _new| {
                panic!("combine bomb");
            });
        }));

        assert!(result.is_err());
        assert_eq!(target.get("merge"), Some(&2), "combine panic 不得丢失旧值");
        assert_eq!(target.get("keep"), Some(&1));
        assert_eq!(target.len(), 2);
        // 容错后仍可继续使用。
        merge(&mut target, &other, |_key, old, new| old + new);
        assert_eq!(target.get("merge"), Some(&22));
    }

    #[test]
    fn merge_keeps_old_entry_when_new_value_clone_panics() {
        #[derive(Debug, PartialEq)]
        struct PanicClone {
            value: i32,
            panic_on_clone: bool,
        }

        impl Clone for PanicClone {
            fn clone(&self) -> Self {
                assert!(!self.panic_on_clone, "value clone bomb");
                Self {
                    value: self.value,
                    panic_on_clone: false,
                }
            }
        }

        let mut target: Dict<&str, PanicClone> = Dict::from([(
            "merge",
            PanicClone {
                value: 2,
                panic_on_clone: false,
            },
        )]);
        let other: Dict<&str, PanicClone> = Dict::from([(
            "merge",
            PanicClone {
                value: 20,
                panic_on_clone: true,
            },
        )]);

        let result = catch_unwind(AssertUnwindSafe(|| {
            merge(&mut target, &other, |_key, old, new| PanicClone {
                value: old.value + new.value,
                panic_on_clone: false,
            });
        }));

        assert!(result.is_err());
        let old = target.get("merge").expect("旧条目必须仍然存在");
        assert_eq!(old.value, 2);
        assert!(!old.panic_on_clone);
    }

    #[test]
    fn merge_keeps_old_entry_when_old_value_clone_panics() {
        #[derive(Debug)]
        struct PanicClone {
            value: i32,
            panic_on_clone: bool,
        }

        impl Clone for PanicClone {
            fn clone(&self) -> Self {
                assert!(!self.panic_on_clone, "old value clone bomb");
                Self {
                    value: self.value,
                    panic_on_clone: false,
                }
            }
        }

        let mut target: Dict<&str, PanicClone> = Dict::from([(
            "merge",
            PanicClone {
                value: 2,
                panic_on_clone: true,
            },
        )]);
        let other: Dict<&str, PanicClone> = Dict::from([(
            "merge",
            PanicClone {
                value: 20,
                panic_on_clone: false,
            },
        )]);

        let result = catch_unwind(AssertUnwindSafe(|| {
            merge(&mut target, &other, |_key, old, new| PanicClone {
                value: old.value + new.value,
                panic_on_clone: false,
            });
        }));

        assert!(result.is_err());
        let old = target
            .get("merge")
            .expect("克隆旧值失败后旧条目必须仍然存在");
        assert_eq!(old.value, 2);
        assert!(old.panic_on_clone);
        assert_eq!(other.get("merge").map(|v| v.value), Some(20));
    }

    #[test]
    fn merge_keeps_old_entry_when_key_clone_panics() {
        #[derive(Debug)]
        struct PanicKey {
            name: &'static str,
            panic_on_clone: bool,
        }

        impl Clone for PanicKey {
            fn clone(&self) -> Self {
                assert!(!self.panic_on_clone, "key clone bomb");
                Self {
                    name: self.name,
                    panic_on_clone: false,
                }
            }
        }

        impl PartialEq for PanicKey {
            fn eq(&self, other: &Self) -> bool {
                self.name == other.name
            }
        }

        impl Eq for PanicKey {}

        impl std::hash::Hash for PanicKey {
            fn hash<H: Hasher>(&self, state: &mut H) {
                std::hash::Hash::hash(&self.name, state);
            }
        }

        let lookup_key = || PanicKey {
            name: "merge",
            panic_on_clone: false,
        };
        let mut target: Dict<PanicKey, i32> = Dict::from([(lookup_key(), 2)]);
        let other: Dict<PanicKey, i32> = Dict::from([(
            PanicKey {
                name: "merge",
                panic_on_clone: true,
            },
            20,
        )]);

        let result = catch_unwind(AssertUnwindSafe(|| {
            merge(&mut target, &other, |_key, old, new| old + new);
        }));

        assert!(result.is_err());
        assert_eq!(target.get(&lookup_key()), Some(&2));
        assert_eq!(target.len(), 1);
    }
}
