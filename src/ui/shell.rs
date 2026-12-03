use nsh_base::{input, theme};
use nsh_core::prelude::*;

use crate::{
    app::{Job, Panel, Store},
    cleaner::{format_bytes, paths::key},
};

use super::{check, heading, notice, quiet, search, subtitle};

/// What one rule row shows; small, so a recycled list cell clones it cheaply
/// instead of the rule's whole INI source.
#[derive(Clone, PartialEq)]
struct RuleRow {
    id: usize,
    name: SharedString,
    meta: SharedString,
    blocked: Option<SharedString>,
    selectable: bool,
}

pub(crate) fn shell(store: Store) -> View {
    let totals = computed(move || store.totals());
    let can_clean = computed(move || store.can_clean());
    view()
        .flex_1()
        .min_h(px(0.0))
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .px_6()
                .py_5()
                .child(
                    view()
                        .gap_1()
                        .child(heading("Roomy"))
                        .child(subtitle("原生磁盘清理 · 先查看，再清理")),
                )
                .child(
                    text("仅用户确认后删除")
                        .text_sm()
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .flex_row()
                .border_t_1()
                .border_color(move || theme().border)
                .child(sidebar(store))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .p_6()
                        .gap_4()
                        .child(tabs(store))
                        .child(view().flex_1().min_h(px(0.0)).child(dynamic(move || {
                            let panel = store.panel.get();
                            untracked(|| match panel {
                                Panel::Preview => preview(store).into_element(),
                                Panel::Rule => rule_detail(store).into_element(),
                                Panel::History => history(store).into_element(),
                            })
                        })))
                        .child(when(
                            move || store.has_imported_selection(),
                            move || {
                                check(move || store.acknowledged.get())
                                    .disabled(move || store.busy.get().is_some())
                                    .on_change(move |checked: &bool| {
                                        store.acknowledged.set(*checked)
                                    })
                                    .test_id("import-acknowledgement")
                                    .child(
                                        text("我已检查导入规则和文件明细，理解永久删除风险。")
                                            .text_sm(),
                                    )
                            },
                        ))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_4()
                                .pt_3()
                                .border_t_1()
                                .border_color(move || theme().border)
                                .child(
                                    view()
                                        .flex_1()
                                        .gap_1()
                                        .child(
                                            text(move || {
                                                SharedString::from(format!(
                                                    "已勾选 {} 个文件 · {}",
                                                    totals.get().files,
                                                    format_bytes(totals.get().bytes)
                                                ))
                                            })
                                            .text_lg()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .test_id("selected-total"),
                                        )
                                        .child(subtitle(move || {
                                            SharedString::from(format!(
                                                "{} 个目录候选，仅当清理时仍为空才移除",
                                                totals.get().directories
                                            ))
                                        })),
                                )
                                .child(
                                    quiet("导出报告")
                                        .on_press(move || store.export())
                                        .test_id("export")
                                        .disabled(move || {
                                            store.busy.get().is_some()
                                                || (store.report.get().is_none()
                                                    && store.history.get().is_none())
                                        }),
                                )
                                .child(
                                    super::primary(move || {
                                        SharedString::from(if store.busy.get() == Some(Job::Scan) {
                                            "正在扫描"
                                        } else {
                                            "开始扫描"
                                        })
                                    })
                                    .on_press(move || store.scan())
                                    .test_id("scan")
                                    .disabled(move || {
                                        store.busy.get().is_some()
                                            || store.selected.with(|selected| selected.is_empty())
                                    }),
                                )
                                .child(
                                    quiet("清理所选")
                                        .on_press(move || store.clean())
                                        .test_id("clean")
                                        .disabled(move || !can_clean.get()),
                                ),
                        ),
                ),
        )
        .child(status(store))
}

fn sidebar(store: Store) -> impl IntoElement {
    let filtered = computed(move || {
        let query = store.query.get().trim().to_lowercase();
        store.rules.with(|rules| {
            rules
                .iter()
                .enumerate()
                .filter(|(_, rule)| {
                    query.is_empty()
                        || rule.name.to_lowercase().contains(&query)
                        || rule.category.to_lowercase().contains(&query)
                        || rule.origin.to_lowercase().contains(&query)
                })
                .map(|(index, _)| index)
                .collect::<Vec<_>>()
        })
    });
    view()
        .w(px(332.0))
        .min_h(px(0.0))
        .p_4()
        .gap_3()
        .bg(move || theme().sidebar)
        .border_r_1()
        .border_color(move || theme().border)
        .child(text("清理规则").text_lg().font_weight(FontWeight::SEMIBOLD))
        .child(search(
            "搜索规则、应用或来源",
            store.query,
            store.busy,
            "rule-search",
        ))
        .child(
            view()
                .flex_row()
                .gap_2()
                .child(
                    quiet("恢复内置选择")
                        .on_press(move || store.reset_selection(true))
                        .test_id("defaults")
                        .disabled(move || store.busy.get().is_some()),
                )
                .child(
                    quiet("清空选择")
                        .on_press(move || store.reset_selection(false))
                        .test_id("clear-selection")
                        .disabled(move || store.busy.get().is_some()),
                ),
        )
        .child(subtitle(move || {
            SharedString::from(format!(
                "已选 {} 条（含隐藏项） · 显示 {}/{} 条",
                store.selected.with(|selected| selected.len()),
                filtered.with(Vec::len),
                store.rules.with(|rules| rules.len())
            ))
        }))
        .child(
            virtual_list(
                move || filtered.with(Vec::len),
                move |at| {
                    let row = computed(move || {
                        filtered
                            .with(|indices| indices.get(at.index()).copied())
                            .and_then(|index| {
                                store.rules.with(|rules| {
                                    rules.get(index).map(|rule| RuleRow {
                                        id: rule.id,
                                        name: SharedString::from(rule.name.clone()),
                                        meta: SharedString::from(if !rule.selectable() {
                                            format!("{} · 已阻止", rule.category)
                                        } else if rule.imported {
                                            format!("{} · 导入", rule.category)
                                        } else {
                                            format!("{} · 内置", rule.category)
                                        }),
                                        blocked: rule
                                            .blocked
                                            .first()
                                            .map(|reason| SharedString::from(reason.clone())),
                                        selectable: rule.selectable(),
                                    })
                                })
                            })
                    });
                    let checked = move || {
                        row.with(|row| {
                            row.as_ref().is_some_and(|row| {
                                store.selected.with(|selected| selected.contains(&row.id))
                            })
                        })
                    };
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .py_3()
                        .min_h(px(76.0))
                        .border_b_1()
                        .border_color(move || theme().border)
                        .style_when(
                            move || {
                                row.with(|row| {
                                    row.as_ref()
                                        .is_some_and(|row| store.focused.get() == Some(row.id))
                                })
                            },
                            |s| s.bg(move || theme().accent),
                        )
                        .child(
                            check(checked)
                                .accessibility_label(move || {
                                    row.with(|row| {
                                        row.as_ref().map(|row| {
                                            SharedString::from(format!("选择 {}", row.name))
                                        })
                                    })
                                })
                                .disabled(move || {
                                    store.busy.get().is_some()
                                        || row.with(|row| {
                                            row.as_ref().is_none_or(|row| !row.selectable)
                                        })
                                })
                                .on_change(move |_: &bool| {
                                    if let Some(row) = row.get_untracked() {
                                        store.toggle_rule(row.id);
                                    }
                                }),
                        )
                        .child(
                            nsh_base::button()
                                .flex_1()
                                .min_w(px(0.0))
                                .gap_1()
                                .accessibility_label(move || {
                                    row.with(|row| {
                                        row.as_ref().map(|row| {
                                            SharedString::from(format!("查看规则 {}", row.name))
                                        })
                                    })
                                })
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .hover(|s| s.opacity(0.75))
                                .on_press(move || {
                                    if let Some(row) = row.get_untracked() {
                                        store.inspect_rule(row.id);
                                    }
                                })
                                .child(
                                    text(move || {
                                        row.with(|row| {
                                            row.as_ref()
                                                .map(|row| row.name.clone())
                                                .unwrap_or_default()
                                        })
                                    })
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .number_of_lines(2),
                                )
                                .child(
                                    text(move || {
                                        row.with(|row| {
                                            row.as_ref()
                                                .map(|row| row.meta.clone())
                                                .unwrap_or_default()
                                        })
                                    })
                                    .text_xs()
                                    .text_color(move || {
                                        row.with(|row| {
                                            if row.as_ref().is_some_and(|row| !row.selectable) {
                                                theme()
                                                    .color("warning")
                                                    .unwrap_or(theme().destructive)
                                            } else {
                                                theme().muted_foreground
                                            }
                                        })
                                    }),
                                )
                                .child(when(
                                    move || {
                                        row.with(|row| {
                                            row.as_ref().is_some_and(|row| row.blocked.is_some())
                                        })
                                    },
                                    move || {
                                        text(move || {
                                            row.with(|row| {
                                                row.as_ref()
                                                    .and_then(|row| row.blocked.clone())
                                                    .unwrap_or_default()
                                            })
                                        })
                                        .text_xs()
                                        .number_of_lines(1)
                                        .text_color(move || theme().destructive)
                                    },
                                )),
                        )
                },
            )
            .keys(move || {
                filtered.with(|indices| {
                    store.rules.with(|rules| {
                        indices
                            .iter()
                            .filter_map(|index| rules.get(*index).map(|rule| rule.id))
                            .collect::<Vec<_>>()
                    })
                })
            })
            .estimated_item_size(px(78.0))
            .flex_1()
            .min_h(px(0.0))
            .test_id("rules")
            .empty(subtitle("没有匹配的规则").p_3()),
        )
        .child(
            view()
                .gap_2()
                .pt_2()
                .child(
                    super::primary("导入 Winapp2 INI")
                        .on_press(move || store.import())
                        .test_id("import")
                        .disabled(move || store.busy.get().is_some()),
                )
                .child(when(
                    move || {
                        store
                            .rules
                            .with(|rules| rules.iter().any(|rule| rule.imported))
                    },
                    move || {
                        quiet("移除导入规则")
                            .on_press(move || store.remove_imports())
                            .disabled(move || store.busy.get().is_some())
                    },
                ))
                .child(subtitle("导入默认不选中；不支持的指令会阻止整条规则。")),
        )
}

fn tabs(store: Store) -> impl IntoElement {
    let tab = move |panel: Panel, label: &'static str, id: &'static str| {
        quiet(label)
            .test_id(id)
            .selected(move || store.panel.get() == panel)
            .style_when(
                move || store.panel.get() == panel,
                |s| s.bg(move || theme().accent),
            )
            .on_press(move || store.panel.set(panel))
    };
    view()
        .flex_row()
        .gap_2()
        .child(tab(Panel::Preview, "扫描明细", "preview-tab"))
        .child(tab(Panel::Rule, "规则说明", "rule-tab"))
        .child(tab(Panel::History, "清理记录", "history-tab"))
}

fn preview(store: Store) -> impl IntoElement {
    view().flex_1().min_h(px(0.0)).gap_3()
        .child(view().flex_row().items_center().gap_3()
            .child(subtitle("保留最近修改的文件："))
            .child([1_u64, 7, 30].into_iter().map(move |days| {
                quiet(SharedString::from(format!("{days} 天"))).selected(move || store.days.get() == days)
                    .style_when(move || store.days.get() == days, |s| s.bg(move || theme().accent))
                    .on_press(move || store.set_days(days)).disabled(move || store.busy.get().is_some())
            })))
        .child(when(move || store.report.get().is_some(), move || results(store)).otherwise(move || {
            view().flex_1().justify_center().gap_4().p_6()
                .child(heading("先看清楚，再腾出空间"))
                .child(text("从左侧选择清理规则，扫描后会显示完整路径、文件大小与排除选项。").text_sm())
                .child(notice("扫描只读；不自动清理，不修改注册表，也不请求管理员权限。"))
                .child(subtitle("默认保留最近 7 天的文件；正在运行的常见应用缓存、个人文件及凭据会被跳过。"))
        }))
}

fn results(store: Store) -> impl IntoElement {
    let filtered = computed(move || {
        let query = store.file_query.get().trim().to_lowercase();
        store.report.with(|report| {
            report
                .as_ref()
                .map(|report| {
                    report
                        .files
                        .iter()
                        .chain(&report.directories)
                        .enumerate()
                        .filter(|(_, candidate)| {
                            query.is_empty()
                                || candidate
                                    .info
                                    .path
                                    .to_string_lossy()
                                    .to_lowercase()
                                    .contains(&query)
                                || candidate.rule_name.to_lowercase().contains(&query)
                        })
                        .map(|(index, _)| index)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
    });
    let problems = computed(move || {
        store.report.with(|report| {
            report
                .as_ref()
                .map(|report| report.notices.join("\n"))
                .unwrap_or_default()
        })
    });
    view()
        .flex_1()
        .min_h(px(0.0))
        .gap_3()
        .child(search(
            "搜索扫描路径或规则名称",
            store.file_query,
            store.busy,
            "file-search",
        ))
        .child(subtitle(
            "搜索只筛选显示，隐藏的勾选项仍会清理。取消勾选可排除文件或目录。",
        ))
        .child(
            virtual_list(
                move || filtered.with(Vec::len),
                move |at| {
                    let candidate = computed(move || {
                        let index = filtered.with(|indices| indices.get(at.index()).copied());
                        store.report.with(|report| {
                            report.as_ref().and_then(|report| {
                                index.and_then(|index| {
                                    report
                                        .files
                                        .get(index)
                                        .or_else(|| {
                                            report
                                                .directories
                                                .get(index.saturating_sub(report.files.len()))
                                        })
                                        .cloned()
                                })
                            })
                        })
                    });
                    let included = move || {
                        candidate.with(|candidate| {
                            candidate.as_ref().is_some_and(|candidate| {
                                !store.excluded.with(|excluded| {
                                    excluded.contains(&key(&candidate.info.path.to_string_lossy()))
                                })
                            })
                        })
                    };
                    view()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .py_3()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(
                            check(included)
                                .accessibility_label(move || {
                                    candidate.with(|candidate| {
                                        candidate.as_ref().map(|candidate| {
                                            SharedString::from(format!(
                                                "清理 {}",
                                                candidate.info.path.display()
                                            ))
                                        })
                                    })
                                })
                                .disabled(move || store.busy.get().is_some())
                                .on_change(move |_: &bool| {
                                    if let Some(candidate) = candidate.get_untracked() {
                                        store.toggle_file(&candidate.info.path.to_string_lossy());
                                    }
                                }),
                        )
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .gap_1()
                                .child(
                                    text(move || {
                                        candidate.with(|candidate| {
                                            candidate
                                                .as_ref()
                                                .map(|candidate| {
                                                    SharedString::from(
                                                        candidate.info.path.display().to_string(),
                                                    )
                                                })
                                                .unwrap_or_default()
                                        })
                                    })
                                    .text_sm()
                                    .number_of_lines(2),
                                )
                                .child(subtitle(move || {
                                    candidate.with(|candidate| {
                                        candidate
                                            .as_ref()
                                            .map(|candidate| {
                                                if candidate.info.identity.directory() {
                                                    SharedString::from(format!(
                                                        "{} · 空目录候选",
                                                        candidate.rule_name
                                                    ))
                                                } else {
                                                    SharedString::from(format!(
                                                        "{} · {}",
                                                        candidate.rule_name,
                                                        format_bytes(candidate.info.identity.bytes)
                                                    ))
                                                }
                                            })
                                            .unwrap_or_default()
                                    })
                                })),
                        )
                        .child(
                            quiet("显示位置")
                                .on_press(move || {
                                    if let Some(candidate) = candidate.get_untracked() {
                                        store.reveal(candidate.info.path);
                                    }
                                })
                                .disabled(move || store.busy.get().is_some()),
                        )
                },
            )
            .keys(move || {
                filtered.with(|indices| {
                    store.report.with(|report| {
                        report
                            .as_ref()
                            .map(|report| {
                                indices
                                    .iter()
                                    .filter_map(|index| {
                                        report
                                            .files
                                            .get(*index)
                                            .or_else(|| {
                                                report
                                                    .directories
                                                    .get(index.saturating_sub(report.files.len()))
                                            })
                                            .map(|candidate| {
                                                (
                                                    candidate.info.identity.volume,
                                                    candidate.info.identity.index,
                                                )
                                            })
                                    })
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default()
                    })
                })
            })
            .estimated_item_size(px(76.0))
            .flex_1()
            .min_h(px(0.0))
            .test_id("files")
            .empty(subtitle("没有匹配的可清理项目").p_4()),
        )
        .child(when(
            move || !problems.with(String::is_empty),
            move || {
                input()
                    .readonly(true)
                    .multiline(true)
                    .value(move || crate::app::truncate_chars(&problems.get(), 1800))
                    .h(px(76.0))
                    .p_3()
                    .text_xs()
                    .bg(move || theme().secondary)
                    .text_color(move || theme().muted_foreground)
            },
        ))
}

fn rule_detail(store: Store) -> impl IntoElement {
    let rule = computed(move || {
        let focused = store.focused.get();
        store
            .rules
            .with(|rules| rules.iter().find(|rule| Some(rule.id) == focused).cloned())
    });
    view()
        .flex_1()
        .min_h(px(0.0))
        .gap_3()
        .child(
            text(move || {
                rule.with(|rule| match rule.as_ref() {
                    Some(rule) => SharedString::from(rule.name.clone()),
                    None => SharedString::from("选择一条规则"),
                })
            })
            .text_lg()
            .font_weight(FontWeight::SEMIBOLD),
        )
        .child(subtitle(move || {
            rule.with(|rule| {
                rule.as_ref()
                    .map(|rule| {
                        SharedString::from(format!("{} · 来源：{}", rule.category, rule.origin))
                    })
                    .unwrap_or_default()
            })
        }))
        .child(notice(move || {
            rule.with(|rule| match rule.as_ref() {
                Some(rule) if rule.selectable() => {
                    SharedString::from("支持的文件规则；是否安全仍需检查下方路径和警告。")
                }
                Some(rule) => {
                    SharedString::from(format!("此条目不会执行：{}", rule.blocked.join("；")))
                }
                None => SharedString::from("在左侧点击规则名称查看说明。"),
            })
        }))
        .child(
            text(move || {
                rule.with(|rule| {
                    rule.as_ref()
                        .and_then(|rule| rule.warning.clone())
                        .map(|warning| SharedString::from(format!("规则警告：{warning}")))
                        .unwrap_or_default()
                })
            })
            .text_sm()
            .text_color(move || theme().color("warning").unwrap_or(theme().destructive))
            .number_of_lines(5),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(subtitle("原始 INI（只读；超长条目预览截断）"))
                .child(
                    quiet("复制完整规则")
                        .on_press(move || {
                            if let Some(rule) = rule.get_untracked() {
                                drop(set_clipboard(rule.source));
                            }
                        })
                        .disabled(move || rule.with(Option::is_none)),
                ),
        )
        .child(
            input()
                .readonly(true)
                .multiline(true)
                .value(move || {
                    rule.with(|rule| {
                        rule.as_ref()
                            .map(|rule| crate::app::truncate_chars(&rule.source, 24_000))
                            .unwrap_or_default()
                    })
                })
                .flex_1()
                .min_h(px(0.0))
                .p_4()
                .border_1()
                .rounded(move || theme().radius)
                .border_color(move || theme().border)
                .bg(move || theme().card)
                .text_sm()
                .test_id("rule-source"),
        )
        .child(subtitle(
            "FileKey 支持通配符、RECURSE 与受限的 REMOVESELF；注册表仅用于只读 Detect。",
        ))
}

fn history(store: Store) -> impl IntoElement {
    view()
        .flex_1()
        .min_h(px(0.0))
        .gap_3()
        .child(text("清理记录").text_lg().font_weight(FontWeight::SEMIBOLD))
        .child(subtitle(
            "每次删除前写入磁盘日志；这里显示最近一次的前 1000 条记录。",
        ))
        .child(
            input()
                .readonly(true)
                .multiline(true)
                .value(move || {
                    if let Some(history) = store.history.get() {
                        crate::app::truncate_chars(&history.text(), 60_000)
                    } else if store.last_log.get().is_some() {
                        "清理任务未正常结束，请检查下方磁盘日志。".into()
                    } else {
                        "尚未进行清理。扫描不会生成删除记录。".into()
                    }
                })
                .flex_1()
                .min_h(px(0.0))
                .p_4()
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().card)
                .text_sm()
                .test_id("history-text"),
        )
        .child(when(
            move || store.last_log.get().is_some(),
            move || {
                view()
                    .gap_2()
                    .child(subtitle(move || {
                        store.last_log.with(|path| {
                            path.as_ref()
                                .map(|path| SharedString::from(path.display().to_string()))
                                .unwrap_or_default()
                        })
                    }))
                    .child(quiet("显示完整日志位置").on_press(move || {
                        if let Some(path) = store.last_log.get_untracked() {
                            store.reveal(path);
                        }
                    }))
            },
        ))
}

fn status(store: Store) -> impl IntoElement {
    view()
        .px_6()
        .py_3()
        .gap_2()
        .bg(move || theme().card)
        .border_t_1()
        .border_color(move || theme().border)
        .child(when(
            move || store.busy.get().is_some(),
            move || {
                view()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(
                        text(move || {
                            let progress = store.progress.get();
                            format!(
                                "{} · {}/{} · {} 个文件 · {}",
                                progress.label,
                                progress.completed,
                                progress.total,
                                progress.files,
                                format_bytes(progress.bytes)
                            )
                        })
                        .flex_1()
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        quiet("停止")
                            .on_press(move || store.cancel())
                            .test_id("cancel")
                            .disabled(move || {
                                matches!(
                                    store.busy.get(),
                                    Some(Job::Import | Job::Export | Job::Confirm)
                                )
                            }),
                    )
            },
        ))
        .child(
            text(move || store.message.get())
                .text_sm()
                .number_of_lines(2)
                .test_id("status")
                .text_color(move || {
                    if store.failed.get() {
                        theme().destructive
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}
