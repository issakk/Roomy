use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::Arc,
    time::{Duration, SystemTime},
};

use nsh_base::alert_dialog;
use nsh_core::{
    file_dialog::{FileFilter, OpenDialog, SaveDialog},
    prelude::*,
};

use crate::cleaner::{
    self, CleanupReport, Control, Progress, ScanReport,
    paths::{Paths, key},
    rules::{self, Rule},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Panel {
    Preview,
    Rule,
    History,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Job {
    Import,
    Scan,
    Confirm,
    Clean,
    Export,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Totals {
    pub files: usize,
    pub directories: usize,
    pub bytes: u64,
}

#[derive(Clone, Copy)]
pub(crate) struct Store {
    pub rules: Signal<Arc<Vec<Rule>>>,
    pub selected: Signal<HashSet<usize>>,
    pub focused: Signal<Option<usize>>,
    pub query: Signal<String>,
    pub file_query: Signal<String>,
    pub panel: Signal<Panel>,
    pub report: Signal<Option<Arc<ScanReport>>>,
    pub excluded: Signal<HashSet<String>>,
    pub history: Signal<Option<Arc<CleanupReport>>>,
    pub busy: Signal<Option<Job>>,
    pub days: Signal<u64>,
    pub acknowledged: Signal<bool>,
    pub progress: Signal<Progress>,
    pub message: Signal<SharedString>,
    pub failed: Signal<bool>,
    pub last_log: Signal<Option<PathBuf>>,
    paths: Stored<Paths>,
    log_directory: Stored<Option<PathBuf>>,
    running: Stored<Option<Control>>,
}

impl Default for Store {
    fn default() -> Self {
        Self::new()
    }
}

impl Store {
    pub fn new() -> Self {
        let mut paths = Paths::system();
        let directory = data_dir().or_else(|| {
            paths
                .expand(r"%LocalAppData%\Roomy")
                .ok()
                .map(PathBuf::from)
        });
        if let Some(directory) = &directory {
            paths.protect(directory);
        }
        if let Ok(executable) = std::env::current_exe()
            && let Some(parent) = executable.parent()
        {
            paths.protect(parent);
        }
        let mut rules = rules::built_in();
        for rule in &mut rules {
            paths.audit(rule);
        }
        Self::from_rules(rules, paths, directory)
    }

    pub(crate) fn from_rules(rules: Vec<Rule>, paths: Paths, directory: Option<PathBuf>) -> Self {
        let selected: HashSet<usize> = rules
            .iter()
            .filter(|rule| rule.default_selected && rule.selectable())
            .map(|rule| rule.id)
            .collect();
        let store = Self {
            focused: signal(rules.first().map(|rule| rule.id)),
            rules: signal(Arc::new(rules)),
            selected: signal(selected),
            query: signal(String::new()),
            file_query: signal(String::new()),
            panel: signal(Panel::Preview),
            report: signal(None),
            excluded: signal(HashSet::new()),
            history: signal(None),
            busy: signal(None),
            days: signal(7),
            acknowledged: signal(false),
            progress: signal(Progress::default()),
            message: signal("选择规则后开始扫描；扫描不会删除文件。".into()),
            failed: signal(false),
            last_log: signal(None),
            paths: stored(paths),
            log_directory: stored(directory),
            running: stored(None),
        };
        let running = store.running;
        cleanup(move || {
            running.try_with(|control| {
                if let Some(control) = control {
                    control.stop();
                }
            });
        });
        store
    }

    fn invalidate(&self) {
        self.report.set(None);
        self.excluded.set(HashSet::new());
        self.acknowledged.set(false);
    }

    pub fn toggle_rule(&self, id: usize) {
        if self.busy.get_untracked().is_some()
            || !self
                .rules
                .with_untracked(|rules| rules.iter().any(|rule| rule.id == id && rule.selectable()))
        {
            return;
        }
        self.selected.update(|selected| {
            if !selected.remove(&id) {
                selected.insert(id);
            }
        });
        self.invalidate();
        self.message.set("规则已改变，请重新扫描。".into());
        self.failed.set(false);
    }

    pub fn reset_selection(&self, defaults: bool) {
        if self.busy.get_untracked().is_some() {
            return;
        }
        self.selected.set(if defaults {
            self.rules.with_untracked(|rules| {
                rules
                    .iter()
                    .filter(|rule| rule.default_selected && rule.selectable())
                    .map(|rule| rule.id)
                    .collect()
            })
        } else {
            HashSet::new()
        });
        self.invalidate();
        self.message.set("选择已更新，扫描结果已失效。".into());
        self.failed.set(false);
    }

    pub fn remove_imports(&self) {
        if self.busy.get_untracked().is_some() {
            return;
        }
        let rules: Vec<Rule> = self.rules.with_untracked(|rules| {
            rules
                .iter()
                .filter(|rule| !rule.imported)
                .cloned()
                .collect()
        });
        self.selected
            .update(|selected| selected.retain(|id| rules.iter().any(|rule| rule.id == *id)));
        self.focused.set(rules.first().map(|rule| rule.id));
        self.rules.set(Arc::new(rules));
        self.invalidate();
        self.message
            .set("已移除导入规则，不会修改原始 INI 文件。".into());
        self.failed.set(false);
    }

    pub fn set_days(&self, days: u64) {
        if self.busy.get_untracked().is_some() || ![1, 7, 30].contains(&days) {
            return;
        }
        self.days.set(days);
        self.invalidate();
        self.message
            .set(format!("将保留最近 {days} 天修改的文件；请重新扫描。").into());
    }

    pub fn inspect_rule(&self, id: usize) {
        self.focused.set(Some(id));
        self.panel.set(Panel::Rule);
    }

    pub fn toggle_file(&self, path: &str) {
        if self.busy.get_untracked().is_some() {
            return;
        }
        let path = key(path);
        self.excluded.update(|excluded| {
            if !excluded.remove(&path) {
                excluded.insert(path);
            }
        });
        self.acknowledged.set(false);
    }

    pub fn totals(&self) -> Totals {
        self.report.with(|report| {
            let Some(report) = report else {
                return Totals::default();
            };
            self.excluded.with(|excluded| {
                let mut totals = Totals::default();
                for file in &report.files {
                    if !excluded.contains(&key(&file.info.path.to_string_lossy())) {
                        totals.files += 1;
                        totals.bytes = totals.bytes.saturating_add(file.info.identity.bytes);
                    }
                }
                totals.directories = report
                    .directories
                    .iter()
                    .filter(|directory| {
                        !excluded.contains(&key(&directory.info.path.to_string_lossy()))
                    })
                    .count();
                totals
            })
        })
    }

    pub fn has_imported_selection(&self) -> bool {
        self.rules.with(|rules| {
            self.selected.with(|selected| {
                rules
                    .iter()
                    .any(|rule| rule.imported && selected.contains(&rule.id))
            })
        })
    }

    pub fn can_clean(&self) -> bool {
        clean_allowed(
            self.busy.get().is_some(),
            self.report
                .with(|report| report.as_ref().is_some_and(|report| report.cleanable())),
            self.totals(),
            self.has_imported_selection(),
            self.acknowledged.get(),
        )
    }

    fn begin(&self, job: Job) -> Option<Control> {
        if self.busy.get_untracked().is_some() {
            return None;
        }
        let control = Control::new();
        self.running.replace(Some(control.clone()));
        self.progress.set(Progress {
            label: match job {
                Job::Import => "读取规则",
                Job::Scan => "准备扫描",
                Job::Confirm => "等待确认",
                Job::Clean => "准备清理",
                Job::Export => "导出报告",
            }
            .into(),
            total: 1,
            ..Progress::default()
        });
        self.busy.set(Some(job));
        self.failed.set(false);
        let store = *self;
        let watched = control.clone();
        spawn(async move {
            while store
                .running
                .get()
                .is_some_and(|current| current.id == watched.id)
            {
                timer(Duration::from_millis(120)).await;
                let progress = watched
                    .progress
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .clone();
                store.progress.set(progress);
            }
        });
        Some(control)
    }

    fn finish(&self, message: impl Into<SharedString>, failed: bool) {
        self.running.replace(None);
        self.busy.set(None);
        self.message.set(message.into());
        self.failed.set(failed);
    }

    pub fn cancel(&self) {
        if let Some(control) = self.running.get() {
            control.stop();
            self.message
                .set("已请求停止；正在等待当前文件操作结束。".into());
        }
    }

    pub fn import(&self) {
        let Some(control) = self.begin(Job::Import) else {
            return;
        };
        let store = *self;
        spawn(async move {
            let path = match pick_paths(
                OpenDialog::files()
                    .title("导入 Winapp2 规则")
                    .filter(FileFilter::new("INI 规则", ["ini"])),
            )
            .await
            {
                Ok(Some(mut paths)) if !paths.is_empty() => paths.remove(0),
                Ok(_) => {
                    store.finish("已取消导入。", false);
                    return;
                }
                Err(error) => {
                    store.finish(format!("无法打开文件选择器：{error}"), true);
                    return;
                }
            };
            let first_id = store.rules.with_untracked(|rules| {
                rules
                    .iter()
                    .map(|rule| rule.id)
                    .max()
                    .map_or(0, |id| id + 1)
            });
            let mut paths = store.paths.get();
            paths.protect(&path);
            let result = blocking(move || {
                let mut imported = rules::load(&path, first_id)?;
                for rule in &mut imported {
                    paths.audit(rule);
                }
                Ok::<_, String>((imported, paths))
            })
            .await;
            if control.cancelled() {
                store.finish("已取消导入。", false);
                return;
            }
            match result {
                Ok(Ok((imported, paths))) => {
                    if store.rules.with_untracked(|rules| rules.len()) + imported.len() > 10_000 {
                        store.finish("合并后的规则超过 10000 条，已拒绝导入。", true);
                        return;
                    }
                    let blocked = imported.iter().filter(|rule| !rule.selectable()).count();
                    let count = imported.len();
                    let focus = imported.first().map(|rule| rule.id);
                    let mut combined = store.rules.with_untracked(|rules| rules.as_ref().to_vec());
                    combined.extend(imported);
                    store.paths.replace(paths);
                    store.rules.set(Arc::new(combined));
                    store.focused.set(focus);
                    store.panel.set(Panel::Rule);
                    store.query.set(String::new());
                    store.invalidate();
                    store.finish(
                        format!(
                            "已导入 {count} 条规则，其中 {blocked} 条被阻止；导入规则均未选中。"
                        ),
                        false,
                    );
                }
                Ok(Err(error)) => store.finish(error, true),
                Err(error) => store.finish(format!("导入任务失败：{error}"), true),
            }
        });
    }

    pub fn scan(&self) {
        if self.selected.with_untracked(HashSet::is_empty) {
            return;
        }
        let Some(control) = self.begin(Job::Scan) else {
            return;
        };
        self.invalidate();
        self.panel.set(Panel::Preview);
        self.message.set("正在后台扫描；不会删除文件。".into());
        let rules: Vec<Rule> = self.rules.with_untracked(|rules| {
            self.selected.with_untracked(|selected| {
                rules
                    .iter()
                    .filter(|rule| selected.contains(&rule.id))
                    .cloned()
                    .collect()
            })
        });
        let paths = self.paths.get();
        let age = Duration::from_secs(self.days.get_untracked() * 24 * 60 * 60);
        let store = *self;
        spawn(async move {
            match blocking(move || cleaner::scan(&rules, &paths, age, &control)).await {
                Ok(Ok(report)) => {
                    let message = if report.complete {
                        format!(
                            "扫描完成：{} 个文件，{}；跳过 {} 项，{} 个问题。",
                            report.files.len(),
                            cleaner::format_bytes(report.bytes()),
                            report.skipped,
                            report.issues
                        )
                    } else {
                        "扫描已停止或达到安全上限；此次结果不能清理。".into()
                    };
                    let incomplete = !report.complete;
                    store.report.set(Some(Arc::new(report)));
                    store.finish(message, incomplete);
                }
                Ok(Err(error)) => store.finish(error, true),
                Err(error) => store.finish(format!("扫描任务失败：{error}"), true),
            }
        });
    }

    pub fn clean(&self) {
        if !self.can_clean() {
            return;
        }
        let Some(report) = self.report.get_untracked() else {
            return;
        };
        let Some(directory) = self.log_directory.get() else {
            self.message
                .set("找不到安全的日志目录，清理已被阻止。".into());
            self.failed.set(true);
            return;
        };
        let totals = self.totals();
        let excluded = self.excluded.get_untracked();
        let warnings = self.rules.with_untracked(|rules| {
            self.selected.with_untracked(|selected| {
                rules
                    .iter()
                    .filter(|rule| selected.contains(&rule.id))
                    .filter_map(|rule| {
                        rule.warning
                            .as_ref()
                            .map(|warning| format!("{}：{warning}", rule.name))
                    })
                    .take(5)
                    .collect::<Vec<_>>()
                    .join("\n")
            })
        });
        let Some(control) = self.begin(Job::Confirm) else {
            return;
        };
        let paths = self.paths.get();
        let store = *self;
        spawn(async move {
            let answer = alert_dialog().title("永久删除所选文件？")
                .description(format!("将永久删除 {} 个文件（{}），并尝试移除 {} 个仍为空的目录。\n不进入回收站，无法撤销。仅处理本次扫描快照，已改变或被占用的文件将保留。\n\n{}", totals.files, cleaner::format_bytes(totals.bytes), totals.directories, warnings))
                .cancel("cancel", "取消").destructive("clean", "永久删除").show().await;
            if !matches!(answer, Ok(ref answer) if answer.action.as_deref() == Some("clean"))
                || control.cancelled()
            {
                store.finish("已取消清理；没有删除文件。", false);
                return;
            }
            store.busy.set(Some(Job::Clean));
            store
                .message
                .set("正在清理已确认的扫描快照；每次删除均会写入日志。".into());
            let timestamp = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |time| time.as_millis());
            let log_path =
                directory.join(format!("cleanup-{timestamp}-{}.txt", std::process::id()));
            store.last_log.set(Some(log_path.clone()));
            let result = blocking(move || {
                fs::create_dir_all(&directory)
                    .map_err(|error| format!("无法创建日志目录；未开始删除：{error}"))?;
                cleaner::native::inspect(&directory)?;
                let mut log = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&log_path)
                    .map_err(|error| format!("无法创建日志；未开始删除：{error}"))?;
                cleaner::clean(&report, &paths, &excluded, &control, &mut log)
            })
            .await;
            // A consumed or partially consumed manifest must never be reused.
            store.invalidate();
            store.panel.set(Panel::History);
            match result {
                Ok(Ok(report)) => {
                    let message = format!(
                        "{}：已删除 {} 个文件、{} 个空目录（{}）；保留/失败 {} 项。",
                        if report.cancelled {
                            "清理已停止"
                        } else {
                            "清理结束"
                        },
                        report.deleted,
                        report.directories,
                        cleaner::format_bytes(report.bytes),
                        report.skipped
                    );
                    store.history.set(Some(Arc::new(report)));
                    store.finish(message, false);
                }
                Ok(Err(error)) => {
                    store.history.set(None);
                    store.finish(error, true);
                }
                Err(error) => {
                    store.history.set(None);
                    store.finish(format!("清理任务失败；请查看磁盘日志：{error}"), true);
                }
            }
        });
    }

    pub fn export(&self) {
        let scan = self.report.get_untracked();
        let history = self.history.get_untracked();
        if scan.is_none() && history.is_none() {
            return;
        }
        if self.begin(Job::Export).is_none() {
            return;
        }
        let store = *self;
        spawn(async move {
            let path = match pick_save_path(
                SaveDialog::new()
                    .file_name("Roomy-report.txt")
                    .filter(FileFilter::new("文本报告", ["txt"])),
            )
            .await
            {
                Ok(Some(path)) => path,
                Ok(None) => {
                    store.finish("已取消导出。", false);
                    return;
                }
                Err(error) => {
                    store.finish(format!("无法打开保存对话框：{error}"), true);
                    return;
                }
            };
            let result = blocking(move || {
                let mut text = String::new();
                if let Some(scan) = scan {
                    text.push_str(&scan.text());
                }
                if let Some(history) = history {
                    text.push_str("\n\n");
                    text.push_str(&history.text());
                }
                // Do not overwrite another file, even if the shell's save picker allowed it.
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .map_err(|error| format!("导出失败（不会覆盖现有文件）：{error}"))?;
                file.write_all(text.as_bytes())
                    .and_then(|_| file.sync_all())
                    .map_err(|error| format!("报告未完整保存：{error}"))?;
                Ok::<_, String>(path)
            })
            .await;
            match result {
                Ok(Ok(path)) => store.finish(
                    format!(
                        "报告已导出至 {}；报告含本机完整路径，请谨慎分享。",
                        path.display()
                    ),
                    false,
                ),
                Ok(Err(error)) => store.finish(error, true),
                Err(error) => store.finish(format!("导出任务失败：{error}"), true),
            }
        });
    }

    pub fn reveal(&self, path: PathBuf) {
        let store = *self;
        spawn(async move {
            if let Err(error) = reveal_path(path).await {
                store
                    .message
                    .set(format!("无法在资源管理器中显示：{error}").into());
                store.failed.set(true);
            }
        });
    }
}

pub(crate) fn clean_allowed(
    busy: bool,
    cleanable: bool,
    totals: Totals,
    imported_selected: bool,
    acknowledged: bool,
) -> bool {
    !busy
        && cleanable
        && totals.files + totals.directories > 0
        && (!imported_selected || acknowledged)
}

pub(crate) fn truncate_chars(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…\n（预览已截断）", &text[..end]),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleaning_needs_a_complete_manifest_and_import_acknowledgement() {
        let totals = Totals {
            files: 1,
            directories: 0,
            bytes: 9,
        };
        assert!(clean_allowed(false, true, totals, false, false));
        assert!(!clean_allowed(true, true, totals, false, false));
        assert!(!clean_allowed(false, false, totals, false, false));
        assert!(!clean_allowed(false, true, Totals::default(), false, false));
        assert!(!clean_allowed(false, true, totals, true, false));
        assert!(clean_allowed(false, true, totals, true, true));
    }

    #[test]
    fn long_sources_are_truncated_on_a_character_boundary() {
        assert_eq!(truncate_chars("缓存", 10), "缓存");
        assert_eq!(truncate_chars("缓存文件", 2), "缓存…\n（预览已截断）");
    }
}
