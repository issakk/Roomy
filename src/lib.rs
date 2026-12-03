//! Roomy's native application root.

mod app;
mod cleaner;
mod ui;

use nsh_core::{element::desktop::window as app_window, prelude::*};

/// Registers the app's Rust UI.
#[native_module("roomy/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

/// The Windows cleaner's root surface. The store is passed explicitly
/// rather than through context: the window's content is made under the
/// window, not under this component.
#[component]
pub fn App() -> impl IntoElement {
    let store = app::Store::new();
    app_window().id("main").content(move || ui::shell(store))
}
