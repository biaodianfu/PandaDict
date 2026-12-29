//! 泛型能力演示：自定义键类型、自定义哈希器、以及基于 trait 的通用代码。
//!
//! 运行：`cargo run --example custom_key_and_generics`

use std::hash::{BuildHasherDefault, Hasher};

use panda_dict::{invert, keys_of, merge, Dict, Dictionary, OrderedDict};

/// 业务上的复合键：城市 + 车型。
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct RouteKey {
    city: String,
    car_type: String,
}

impl RouteKey {
    fn new(city: &str, car_type: &str) -> Self {
        Self {
            city: city.to_string(),
            car_type: car_type.to_string(),
        }
    }
}

/// 一个极简的加法哈希器，用来演示「哈希器也是泛型参数」。
#[derive(Default)]
struct SimpleHasher(u64);

impl Hasher for SimpleHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = self.0.wrapping_mul(31).wrapping_add(u64::from(*byte));
        }
    }
}

/// 只依赖 [`Dictionary`] trait 的通用函数：计算值的总和。
fn sum_values<K, V, D>(dict: &D) -> V
where
    V: Copy + std::iter::Sum<V>,
    D: Dictionary<K, V>,
{
    dict.iter().map(|(_, v)| *v).sum()
}

/// 只依赖 trait 的通用函数：把值平移一个 delta。
fn shift_values<K, V, D>(dict: &mut D, delta: V)
where
    K: Clone + Eq + std::hash::Hash,
    V: Copy + std::ops::AddAssign,
    D: Dictionary<K, V>,
{
    let keys: Vec<K> = keys_of(dict).into_iter().cloned().collect();
    for key in keys {
        if let Some(value) = dict.get_mut(&key) {
            *value += delta;
        }
    }
}

fn main() {
    println!("=== 泛型能力演示 ===\n");

    // ------------------------------------------------------------------
    // 1. 自定义结构体作为键
    // ------------------------------------------------------------------
    let mut routes: Dict<RouteKey, i32> = Dict::new();
    routes.insert(RouteKey::new("北京", "舒适型"), 120);
    routes.insert(RouteKey::new("上海", "商务型"), 200);

    let probe = RouteKey::new("北京", "舒适型");
    println!("查北京-舒适型 -> {:?}", routes.get(&probe));
    println!("条目数量 -> {}", routes.len());
    println!("遍历：");
    for (key, price) in &routes {
        println!("  {}-{} => {}", key.city, key.car_type, price);
    }
    println!();

    // ------------------------------------------------------------------
    // 2. 替换默认哈希器（第三个泛型参数）
    // ------------------------------------------------------------------
    let mut custom: Dict<&str, i32, BuildHasherDefault<SimpleHasher>> = Dict::default();
    custom.insert("alpha", 1);
    custom.insert("beta", 2);
    println!(
        "自定义哈希器字典：len = {}, get(alpha) = {:?}",
        custom.len(),
        custom.get("alpha")
    );
    println!();

    // ------------------------------------------------------------------
    // 3. 同一份通用代码服务两种实现
    // ------------------------------------------------------------------
    let mut hash_dict: Dict<&str, i32> = Dict::from([("a", 1), ("b", 2), ("c", 3)]);
    let mut ordered: OrderedDict<&str, i32> = OrderedDict::from([("a", 1), ("b", 2), ("c", 3)]);

    println!("哈希字典   sum = {}", sum_values(&hash_dict));
    println!("有序字典   sum = {}", sum_values(&ordered));

    shift_values(&mut hash_dict, 10);
    shift_values(&mut ordered, 10);
    println!("全部 +10 后：");
    println!("  哈希字典 sum = {}", sum_values(&hash_dict));
    println!("  有序字典 sum = {}", sum_values(&ordered));
    println!();

    // ------------------------------------------------------------------
    // 4. 复合值类型：值不受任何约束
    // ------------------------------------------------------------------
    let mut nested: Dict<u64, Vec<RouteKey>> = Dict::new();
    nested
        .entry(1)
        .or_default()
        .push(RouteKey::new("广州", "经济型"));
    nested
        .entry(1)
        .or_default()
        .push(RouteKey::new("深圳", "经济型"));
    println!("嵌套值结构：{:?}", nested.get(&1).map(Vec::len));
    println!();

    // ------------------------------------------------------------------
    // 5. 算法工具：合并与反转
    // ------------------------------------------------------------------
    let mut left: Dict<&str, i32> = Dict::from([("x", 1), ("y", 2)]);
    let right: Dict<&str, i32> = Dict::from([("y", 20), ("z", 30)]);
    merge(&mut left, &right, |_key, old, new| old + new);
    let mut merged: Vec<(&str, i32)> = left.iter().map(|(k, v)| (*k, *v)).collect();
    merged.sort_unstable();
    println!("合并结果：{:?}", merged);

    let name_to_id = Dict::from([("panda", 1), ("koala", 2)]);
    let id_to_name: Dict<i32, &str> = invert(&name_to_id);
    println!("反转映射：id=1 -> {:?}", id_to_name.get(&1));

    println!("\n=== 演示结束 ===");
}
