//! Roomy's native application root.

mod ui;

use nsh_core::{element::desktop::window as app_window, prelude::*};

/// Registers the app's Rust UI.
#[native_module("roomy/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

/// The Windows cleaner's root surface.
#[component]
pub fn App() -> impl IntoElement {
    app_window().id("main").content(|| {
        ui::workspace()
            .child(ui::heading("Roomy"))
            .child(ui::subtitle("Windows 原生磁盘清理"))
            .child(
                view()
                    .flex_1()
                    .justify_center()
                    .gap_3()
                    .child(ui::heading("先查看，再清理"))
                    .child(text("Winapp2 规则导入、路径预览与安全扫描正在接入。"))
                    .child(ui::subtitle("此骨架版本不会扫描或删除任何文件。")),
            )
            .child(ui::subtitle("GitHub Actions 构建版本"))
    })
}
