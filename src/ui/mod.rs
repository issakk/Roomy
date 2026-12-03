use nsh_base::theme;
use nsh_core::prelude::*;

pub(crate) fn workspace() -> View {
    view()
        .flex_1()
        .p_8()
        .gap_3()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
}

pub(crate) fn heading(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(label).text_2xl().font_weight(FontWeight::SEMIBOLD)
}

pub(crate) fn subtitle(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(label)
        .text_sm()
        .text_color(move || theme().muted_foreground)
}
