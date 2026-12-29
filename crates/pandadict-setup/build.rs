//! 构建前检查安装器要内嵌的发布产物，缺失时给出可操作的错误信息。

use std::path::PathBuf;

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("无法定位仓库根目录");
    let required = [
        "dist/pandadict-app.exe",
        "dist/pandadict.exe",
        "dist/examples/basic_usage.exe",
        "dist/examples/word_frequency.exe",
        "dist/examples/custom_key_and_generics.exe",
        "dist/README.md",
        "LICENSE-MIT.txt",
        "LICENSE-APACHE.txt",
    ];
    for rel in required {
        println!("cargo:rerun-if-changed={}", root.join(rel).display());
        assert!(
            root.join(rel).is_file(),
            "缺少发布产物 `{rel}`。请先运行 `pwsh scripts/release.ps1` 构建并更新 dist/。"
        );
    }
}
