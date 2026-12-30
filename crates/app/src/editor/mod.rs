//! 文件编辑器模块域：文件编辑视图 + Markdown 渲染与所见即所得。
//!
//! 子模块：
//! - kind：FileTypeHandler 注册表（按后缀名注册 handler，未注册走默认
//!   文本 kind；打开路由/编辑器配置/主体渲染/工具栏/右键菜单全由 handler
//!   决定，2026-10-12 拍板）
//! - view：023 fileView 视图（自 content.rs 拆入：file_view/
//!   file_editor_body/面包屑/冲突横幅）；文件打开/缓冲区/file_cache
//!   编排状态仍在 Chat（后置收拢）
//! - markdown：Markdown 渲染器（聊天正文 + md 预览），含 render/
//!   {html,math,mermaid} 富渲染组件
//!   └─ wysiwyg：Markdown 所见即所得（Live Preview，024 设计）
//! - table：CSV/TSV/PSV/SSV 表格视图（026，对齐 zed tabular_data_preview
//!   数据层 + gpui-component Table 渲染）
//! - svg：027 SVG 预览（SvgKind 预览态主体：usvg+resvg 后台栅格化 →
//!   RenderImage 直绘，对齐 Zed svg_preview）
//! - file_content：文件字节 ↔ 文本解码/编码（Zed file_content.rs 逐字
//!   移植：BOM/二进制判定/chardetng 嗅探），打开与保存共用
//! - stats：编辑器状态栏统计（x 行 y 字 z 字符，小说文稿字数口径）
//!
//! vendor 编辑底座见 `vendor/gpui-component/src/input/`
//! （rope/光标/undo/IME），本域不碰内核。

pub(crate) mod file_content;
pub(crate) mod image_meta;
pub(crate) mod kind;
pub mod markdown;
pub(crate) mod stats;
pub(crate) mod statusbar;
pub(crate) mod svg;
pub(crate) mod table;
pub(crate) mod tabs;
pub mod view;
