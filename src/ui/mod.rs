mod shell;

pub(crate) use shell::shell;

use nsh_base::{ButtonElement, CheckboxElement, button, checkbox, input, theme};
use nsh_core::prelude::*;

use crate::app::Job;

pub(crate) fn heading(label: impl IntoReactive<SharedString>) -> Text {
    text(label).text_2xl().font_weight(FontWeight::SEMIBOLD)
}

pub(crate) fn subtitle(label: impl IntoReactive<SharedString>) -> Text {
    text(label)
        .text_sm()
        .text_color(move || theme().muted_foreground)
}

pub(crate) fn primary(label: impl IntoReactive<SharedString>) -> ButtonElement {
    button()
        .h(px(40.0))
        .px_5()
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .bg(move || theme().primary)
        .hover(|s| s.opacity(0.9))
        .active(|s| s.opacity(0.75))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .disabled_style(|s| s.opacity(0.45))
        .child(
            text(label)
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().primary_foreground),
        )
}

pub(crate) fn quiet(label: impl IntoReactive<SharedString>) -> ButtonElement {
    button()
        .h(px(34.0))
        .px_3()
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .bg(move || theme().secondary)
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.opacity(0.7))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .disabled_style(|s| s.opacity(0.45))
        .child(
            text(label)
                .text_sm()
                .text_color(move || theme().secondary_foreground),
        )
}

pub(crate) fn check(checked: impl Fn() -> bool + Copy + 'static) -> CheckboxElement {
    checkbox()
        .checked(checked)
        .flex_row()
        .items_center()
        .gap_2()
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .disabled_style(|s| s.opacity(0.45))
        .indicator(
            view()
                .w(px(18.0))
                .h(px(18.0))
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .border_1()
                .bg(move || {
                    if checked() {
                        theme().primary
                    } else {
                        theme().card
                    }
                })
                .border_color(move || {
                    if checked() {
                        theme().primary
                    } else {
                        theme().input
                    }
                })
                .child(
                    text(move || if checked() { "✓" } else { "" })
                        .text_xs()
                        .text_color(move || theme().primary_foreground),
                ),
        )
}

pub(crate) fn search(
    placeholder: &'static str,
    value: Signal<String>,
    busy: Signal<Option<Job>>,
    test_id: &'static str,
) -> impl IntoElement {
    input()
        .value(move || value.get())
        .on_change(move |text: &str| {
            if busy.get_untracked().is_none() {
                value.set(text.to_owned());
            }
        })
        .placeholder(placeholder)
        .max_length(256)
        .test_id(test_id)
        .readonly(move || busy.get().is_some())
        .h(px(38.0))
        .px_3()
        .text_sm()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().input)
        .bg(move || theme().card)
        .focus(|s| s.border_color(move || theme().ring))
}

pub(crate) fn notice(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    view()
        .p_3()
        .border_1()
        .border_color(move || theme().primary)
        .bg(move || theme().accent)
        .child(
            text(label)
                .text_sm()
                .text_color(move || theme().accent_foreground),
        )
}
