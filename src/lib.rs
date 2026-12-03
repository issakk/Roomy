//! Roomy's native application root.

mod app;
mod cleaner;
mod ui;

use nsh_core::{desktop::WindowAttributes, element::desktop::window as app_window, prelude::*};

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
    app_window()
        .id("main")
        .attributes(move || {
            let mut attributes = WindowAttributes::default();
            attributes.min_size = Some(Some(Size::new(Points(1040.0), Points(660.0))));
            // Closing mid-clean requests cancellation first; the worker must finish
            // writing its log before the user can close the surface.
            attributes.close_on_press = Some(store.busy.get().is_none());
            attributes
        })
        .on_close_press(move |_| store.cancel())
        .content(move || ui::shell(store))
}
