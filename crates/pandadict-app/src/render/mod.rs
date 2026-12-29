//! 词条 HTML 渲染管线（独立于 Tauri 命令层）。
//!
//! 从 `.mdx` 查得的原始词条 HTML 经过固定顺序的处理后才交给前端，顺序为：
//!
//! 1. **内容修复**（[`content::fix_mojibake`]）：探测并反转「二次编码」摩斯码
//!    （命中才改；未命中保持原文，作为后续 PUA 判断的输入）；
//! 2. **资源内联**（`resources`）：把磁盘 / `.mdd` 中的样式表、图片、字体内联为
//!    `<style>` / data URL，并剥离 `<script>` 与包裹标签；全部读取与解码共用
//!    同一份 [`InlineBudget`]（每条词条一份）；
//! 3. **白名单净化**（[`content::sanitize_html`]）：调用 `crate::sanitize` 重建
//!    安全的 DOM 片段，追加应用兜底样式（IPA 字体、折叠、发音按钮等）；
//! 4. **目录覆盖**（[`resources::append_dir_override`]）：最后追加词典目录里的
//!    `pandadict-override.css`，优先级最高。
//!
//! ## 模块边界
//!
//! * `resources`：HTML 标签 / 属性读取、CSS 与 `.mdd` 资源内联、`file://` 与相对
//!   图片引用、CSS `url(...)`、词典目录覆盖样式。只依赖传入的路径、字符串与
//!   [`MddSet`]，不访问 `AppState` / Tauri。
//! * `content`：`strip_pua`、`fix_mojibake`、`resolve_redirects`、
//!   `tidy_suggestions`、`sanitize_html`。
//! * 安全策略本身（标签 / 属性 / CSS 白名单的解析与重建）仍在 [`crate::sanitize`]；
//!   本模块不实现、不修改、不放宽任何安全规则，只负责按上面的顺序编排与资源
//!   准备。
//! * 命令层只取出 `.mdd` 资源集缓存（`commands::cache::get_mdds`）并把原始 HTML
//!   交给 [`render_entry`]，不再自行编排资源细节。

mod content;
mod resources;

#[cfg(test)]
mod tests;

pub(crate) use content::{fix_mojibake, resolve_redirects, sanitize_html, tidy_suggestions};
#[allow(unused_imports)]
pub(crate) use resources::{
    append_dir_override, inline_stylesheets, mdd_key_for_ref, resolve_file_refs,
    resolve_relative_images, sound_resource_candidates, InlineBudget, ResourceResolver,
};

use std::path::Path;
use std::sync::Mutex;

use panda_dict::mdict::MddSet;

/// 渲染一条词条：执行完整管线并返回可直接插入 Shadow DOM 的 HTML。
///
/// `raw_html` 是词条原始 HTML（已跟随 `@@@LINK` 重定向）；`dir` 是 `.mdx` 所在
/// 目录，用于读取外链 CSS、目录覆盖样式等；`mdd` 是对应词典的 `.mdd` 资源集。
///
/// 管线顺序（与重构前 `lookup_impl` 内联逻辑保持同样的步骤顺序；资源解析细节
/// 统一由 [`ResourceResolver`] 处理）：
///
/// 1. `fix_mojibake` 探测 / 修复；
/// 2. 获取 `mdd` 排他锁（`None` 或锁中毒时退化为纯磁盘内联），新建一条
///    [`ResourceResolver`] 并依次执行 `inline_stylesheets` →
///    `resolve_file_refs` → `resolve_css_in_html` → `resolve_relative_images`：
///    所有资源种类统一「canonical mdx 目录内本地常规文件优先，其次有序 MDD」，
///    共享一条词条新建的 [`InlineBudget`]、词条级 data URL 缓存与跨词条只读缓存；
/// 3. 释放 `mdd` 锁后才做 `sanitize_html` 白名单净化与兜底样式追加；
/// 4. 最后追加词典目录的 `pandadict-override.css`。
///
/// `mdd` 的锁只覆盖第 2 步的资源读取与解码，不会持锁做 HTML 净化。缓存只缓存
/// 资源 URL 本身：每次出现（以及每条词条）仍按本次实际内联的数据长度扣预算。
pub(crate) fn render_entry(
    raw_html: String,
    dir: Option<&Path>,
    mdd: Option<&Mutex<MddSet>>,
) -> String {
    let mut budget = InlineBudget::new();
    render_entry_with_budget(raw_html, dir, mdd, &mut budget)
}

/// 同 [`render_entry`]，但使用调用方提供的预算（测试用于验证预算扣减与重置）。
fn render_entry_with_budget(
    raw_html: String,
    dir: Option<&Path>,
    mdd: Option<&Mutex<MddSet>>,
    budget: &mut InlineBudget,
) -> String {
    // 1) 部分柯林斯社区版词典整体是「二次编码」摩斯码，先原位反转（命中才改）。
    let (html, mojibake_fixed) = match fix_mojibake(&raw_html) {
        Some(fixed) => (fixed, true),
        None => (raw_html, false),
    };

    // 2) 样式表 / 图片 / 字体资源内联。锁在 `inline_entry_resources` 返回时释放。
    let html = inline_entry_resources(html, dir, mdd, budget);

    // 3) 白名单净化 + 追加应用兜底样式（不持 mdd 锁）。
    let html = sanitize_html(&html, mojibake_fixed);

    // 4) 词典目录自定义覆盖样式（如 AHD 排版重写），追加在末尾优先级最高。
    append_dir_override(&html, dir)
}

/// 资源内联阶段：在需要时短暂持有 `mdd` 的锁，没有 `mdd` 或锁中毒时只用磁盘。
fn inline_entry_resources(
    mut html: String,
    dir: Option<&Path>,
    mdd: Option<&Mutex<MddSet>>,
    budget: &mut InlineBudget,
) -> String {
    let Some(dir) = dir else {
        return html;
    };
    // 没有 `mdd`、或互斥锁已中毒时都退化为「无 mdd」的磁盘内联，与旧行为一致。
    // `guard` 只在本函数内存在：函数返回即释放，之后才进入白名单净化。
    let mut guard = mdd.and_then(|set| set.lock().ok());
    let mut resolver = ResourceResolver::new(Some(dir), guard.as_deref_mut(), budget);
    // 1) <link rel=stylesheet> → <style>（CSS 里的 url()/file:// 一并内联）
    html = resolver.inline_stylesheets(&html);
    // 2) 正文里的 `file://COLImg/...` 引用（本地优先，其次 MDD）
    html = resolver.resolve_file_refs(&html);
    // 3) 正文 <style> 块与 style="…" 属性里的 CSS url()（@font-face 等）
    html = resolver.resolve_css_in_html(&html);
    // 4) 正文相对图片 src（AHD 的 `snda4.png`、LDOCE 的 `img/spkr_r.png`）
    html = resolver.resolve_relative_images(&html);
    html
}
