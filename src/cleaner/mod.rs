pub(crate) mod native;
pub(crate) mod paths;
pub(crate) mod rules;

use std::{
    collections::HashSet,
    fs,
    io::Write,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime},
};

use native::Info;
use paths::{Paths, expand_paths, key, special_path, wildcard, within};
use rules::{ExcludeKind, Rule};

const MAX_FILES: usize = 100_000;
const MAX_VISITS: usize = 500_000;
const MAX_DEPTH: usize = 64;
const SCAN_LIFETIME: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Progress {
    pub label: String,
    pub completed: usize,
    pub total: usize,
    pub files: usize,
    pub bytes: u64,
}

#[derive(Clone)]
pub(crate) struct Control {
    pub id: u64,
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<Mutex<Progress>>,
}

impl Control {
    pub fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            cancel: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(Mutex::new(Progress::default())),
        }
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    fn update(&self, progress: Progress) {
        *self
            .progress
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = progress;
    }
}

impl Default for Control {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub info: Info,
    pub rule_name: String,
    pub guard: Arc<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RuleResult {
    pub name: String,
    pub files: usize,
    pub bytes: u64,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScanReport {
    pub files: Vec<Candidate>,
    pub directories: Vec<Candidate>,
    pub rules: Vec<RuleResult>,
    pub skipped: usize,
    pub issues: usize,
    pub notices: Vec<String>,
    pub complete: bool,
    pub created: SystemTime,
    pub minimum_age: Duration,
}

impl ScanReport {
    pub fn bytes(&self) -> u64 {
        self.files.iter().fold(0_u64, |bytes, file| {
            bytes.saturating_add(file.info.identity.bytes)
        })
    }

    pub fn cleanable(&self) -> bool {
        self.complete && (!self.files.is_empty() || !self.directories.is_empty())
    }

    fn notice(&mut self, notice: impl Into<String>) {
        self.issues += 1;
        if self.notices.len() < 100 {
            self.notices.push(notice.into());
        }
    }

    pub fn text(&self) -> String {
        let mut text = format!(
            "Roomy 扫描报告\n完整扫描：{}\n文件：{}\n逻辑大小：{} 字节\n空目录候选：{}\n跳过：{}\n问题：{}\n\n",
            self.complete,
            self.files.len(),
            self.bytes(),
            self.directories.len(),
            self.skipped,
            self.issues,
        );
        for rule in &self.rules {
            text.push_str(&format!(
                "{}：{} 个文件，{} 字节，{}\n",
                rule.name, rule.files, rule.bytes, rule.status
            ));
        }
        text.push_str("\n文件明细（仅这些扫描快照中的文件可清理）\n");
        for candidate in &self.files {
            text.push_str(&format!(
                "[{}] {} | {} 字节\n",
                candidate.rule_name,
                candidate.info.path.display(),
                candidate.info.identity.bytes
            ));
        }
        text.push_str("\nREMOVESELF 目录候选（仅删除仍为空的目录）\n");
        for candidate in &self.directories {
            text.push_str(&format!(
                "[{}] {}\n",
                candidate.rule_name,
                candidate.info.path.display()
            ));
        }
        text.push_str("\n问题摘要（最多显示前 100 条）\n");
        for notice in &self.notices {
            text.push_str(notice);
            text.push('\n');
        }
        text
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct CleanupReport {
    pub deleted: usize,
    pub directories: usize,
    pub bytes: u64,
    pub skipped: usize,
    pub cancelled: bool,
    pub lines: Vec<String>,
}

impl CleanupReport {
    pub fn text(&self) -> String {
        let seconds = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |time| time.as_secs());
        let mut text = format!(
            "Roomy 清理记录（Unix 时间 {seconds}）\n删除：{} 个文件，{} 个空目录\n逻辑大小：{} 字节\n跳过/失败：{}\n取消：{}\n以下为前 1000 条记录；磁盘日志包含全部记录。\n\n",
            self.deleted, self.directories, self.bytes, self.skipped, self.cancelled,
        );
        for line in &self.lines {
            text.push_str(line);
            text.push('\n');
        }
        text
    }
}

struct ResolvedExclude {
    kind: ExcludeKind,
    bases: Vec<String>,
    patterns: Vec<String>,
}

impl ResolvedExclude {
    fn file(&self, path: &str) -> bool {
        let name = path.rsplit('\\').next().unwrap_or_default();
        let parent = path.rsplit_once('\\').map_or("", |(parent, _)| parent);
        let scope = self.bases.iter().any(|base| match self.kind {
            ExcludeKind::File => key(parent) == key(base),
            ExcludeKind::Path => within(path, base, false),
        });
        scope && self.patterns.iter().any(|pattern| wildcard(pattern, name))
    }

    fn directory(&self, path: &str) -> bool {
        self.kind == ExcludeKind::Path
            && self
                .patterns
                .iter()
                .any(|pattern| pattern == "*" || pattern == "*.*")
            && self.bases.iter().any(|base| within(path, base, true))
    }
}

fn detected(rule: &Rule, paths: &Paths, control: &Control) -> Result<bool, String> {
    if rule.detect_files.is_empty()
        && rule.detect_registry.is_empty()
        && rule.special_detect.is_empty()
    {
        return Ok(true);
    }
    for path in &rule.detect_files {
        if !expand_paths(&paths.expand(path)?, false, &control.cancel)?.is_empty() {
            return Ok(true);
        }
    }
    for registry in &rule.detect_registry {
        if native::registry_detects(registry)? {
            return Ok(true);
        }
    }
    for special in &rule.special_detect {
        if special.eq_ignore_ascii_case("DET_IE") {
            if native::registry_detects(r"HKLM\Software\Microsoft\Internet Explorer")? {
                return Ok(true);
            }
        } else {
            let raw = special_path(special).ok_or("不支持的 SpecialDetect")?;
            if !expand_paths(&paths.expand(raw)?, false, &control.cancel)?.is_empty() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub(crate) fn guards(rule: &Rule, paths: &Paths) -> Vec<String> {
    let mut guards = HashSet::new();
    for file in &rule.files {
        let path = paths.expand(&file.path).unwrap_or_default().to_lowercase();
        for (fragment, process) in [
            (r"\google\chrome", "chrome.exe"),
            (r"\chromium", "chrome.exe"),
            (r"\microsoft\edge", "msedge.exe"),
            (r"\mozilla\firefox", "firefox.exe"),
            (r"\mozilla\thunderbird", "thunderbird.exe"),
            (r"\thunderbird", "thunderbird.exe"),
            (r"\opera", "opera.exe"),
            (r"\bravesoftware", "brave.exe"),
            (r"\vivaldi", "vivaldi.exe"),
            (r"\discord", "discord.exe"),
            (r"\code\", "code.exe"),
            (r"\code - insiders\", "code - insiders.exe"),
            (r"\slack\", "slack.exe"),
            (r"\teams\", "ms-teams.exe"),
        ] {
            if path.contains(fragment) {
                guards.insert(process.to_owned());
            }
        }
    }
    let mut guards: Vec<String> = guards.into_iter().collect();
    guards.sort();
    guards
}

fn active(guard: &[String], running: &Result<HashSet<String>, String>) -> Result<(), String> {
    if guard.is_empty() {
        return Ok(());
    }
    let running = running.as_ref().map_err(Clone::clone)?;
    if let Some(process) = guard.iter().find(|process| running.contains(*process)) {
        return Err(format!("应用仍在运行：{process}；退出后重新扫描"));
    }
    Ok(())
}

pub(crate) fn scan(
    rules: &[Rule],
    paths: &Paths,
    minimum_age: Duration,
    control: &Control,
) -> Result<ScanReport, String> {
    if minimum_age < Duration::from_secs(24 * 60 * 60) {
        return Err("必须保留至少最近 24 小时的文件。".into());
    }
    let mut report = ScanReport {
        files: Vec::new(),
        directories: Vec::new(),
        rules: Vec::new(),
        skipped: 0,
        issues: 0,
        notices: Vec::new(),
        complete: true,
        created: SystemTime::now(),
        minimum_age,
    };
    let running = native::processes();
    let mut seen = HashSet::new();
    let mut seen_directories = HashSet::new();
    let mut visits = 0;
    let mut total_bytes = 0_u64;
    'rules: for (index, original) in rules.iter().enumerate() {
        if control.cancelled() {
            report.complete = false;
            break;
        }
        let mut rule = original.clone();
        paths.audit(&mut rule);
        let guard = Arc::new(guards(&rule, paths));
        let mut result = RuleResult {
            name: rule.name.clone(),
            files: 0,
            bytes: 0,
            status: "未找到可清理文件".into(),
        };
        let plan = (|| -> Result<_, String> {
            if !rule.selectable() {
                return Err(rule.blocked.join("；"));
            }
            active(&guard, &running)?;
            if !detected(&rule, paths, control)? {
                return Ok(None);
            }
            // Resolve all exclusions and roots before collecting any candidate.
            // An invalid exclusion must never turn into an unprotected partial rule.
            let excludes = rule
                .excludes
                .iter()
                .map(|exclusion| {
                    let bases =
                        expand_paths(&paths.expand(&exclusion.path)?, true, &control.cancel)?;
                    Ok(ResolvedExclude {
                        kind: exclusion.kind,
                        bases: bases
                            .into_iter()
                            .map(|path| path.to_string_lossy().into_owned())
                            .collect(),
                        patterns: exclusion.patterns.clone(),
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            let mut roots = Vec::new();
            for file in &rule.files {
                for root in expand_paths(&paths.expand(&file.path)?, true, &control.cancel)? {
                    let info = native::inspect(&root)?;
                    paths.allow_rule(info.path.to_str().ok_or("路径字符无效")?, &file.patterns)?;
                    roots.push((file.clone(), info.path));
                }
            }
            Ok(Some((roots, excludes)))
        })();
        let (roots, excludes) = match plan {
            Ok(Some(plan)) => plan,
            Ok(None) => {
                result.status = "未检测到应用/路径".into();
                report.rules.push(result);
                continue;
            }
            Err(error) => {
                result.status = format!("已跳过：{error}");
                report.notice(format!("{}：{error}", rule.name));
                report.rules.push(result);
                continue;
            }
        };
        for (file, root) in roots {
            let mut stack = vec![(root, 0)];
            while let Some((directory, depth)) = stack.pop() {
                if control.cancelled() {
                    report.complete = false;
                    break 'rules;
                }
                let Some(directory_text) = directory.to_str() else {
                    report.notice("目录路径无法安全表示为 Unicode");
                    continue;
                };
                if excludes
                    .iter()
                    .any(|exclusion| exclusion.directory(directory_text))
                {
                    continue;
                }
                let info = match native::inspect(&directory) {
                    Ok(info) if info.identity.directory() => info,
                    Ok(_) => continue,
                    Err(error) => {
                        report.notice(format!("{}：{error}", directory.display()));
                        continue;
                    }
                };
                if file.remove_self
                    && paths.allow_directory_removal(directory_text)
                    && info.identity.index != 0
                    && seen_directories.insert((info.identity.volume, info.identity.index))
                {
                    report.directories.push(Candidate {
                        info: info.clone(),
                        rule_name: rule.name.clone(),
                        guard: guard.clone(),
                    });
                }
                let entries = match fs::read_dir(&directory) {
                    Ok(entries) => entries,
                    Err(error) => {
                        report.notice(format!("{}：{error}", directory.display()));
                        continue;
                    }
                };
                for entry in entries {
                    if control.cancelled() {
                        report.complete = false;
                        break 'rules;
                    }
                    visits += 1;
                    if visits > MAX_VISITS
                        || report.files.len() >= MAX_FILES
                        || report.directories.len() >= MAX_FILES
                    {
                        report.complete = false;
                        report.notice("扫描达到安全上限；结果不能清理，请缩小规则范围重新扫描。");
                        break 'rules;
                    }
                    let entry = match entry {
                        Ok(entry) => entry,
                        Err(error) => {
                            report.notice(error.to_string());
                            continue;
                        }
                    };
                    let path = entry.path();
                    let metadata = match fs::symlink_metadata(&path) {
                        Ok(metadata) => metadata,
                        Err(error) => {
                            report.notice(format!("{}：{error}", path.display()));
                            continue;
                        }
                    };
                    if native::is_reparse(&metadata) {
                        report.skipped += 1;
                        continue;
                    }
                    if metadata.is_dir() && file.recurse {
                        if depth < MAX_DEPTH {
                            if stack.len() >= 4096 {
                                report.complete = false;
                                report.notice("待扫描目录过多；请缩小规则范围重新扫描。");
                                break 'rules;
                            }
                            stack.push((path, depth + 1));
                        } else {
                            report.complete = false;
                            report.notice("目录层级超过安全上限；请缩小范围重新扫描。");
                        }
                        continue;
                    }
                    if !metadata.is_file()
                        || !entry.file_name().to_str().is_some_and(|name| {
                            file.patterns.iter().any(|pattern| wildcard(pattern, name))
                        })
                    {
                        continue;
                    }
                    let Some(path_text) = path.to_str() else {
                        report.skipped += 1;
                        continue;
                    };
                    if excludes.iter().any(|exclusion| exclusion.file(path_text)) {
                        report.skipped += 1;
                        continue;
                    }
                    let info = match native::inspect(&path) {
                        Ok(info) => info,
                        Err(error) => {
                            report.skipped += 1;
                            report.notice(format!("{}：{error}", path.display()));
                            continue;
                        }
                    };
                    let Some(final_text) = info.path.to_str() else {
                        report.skipped += 1;
                        continue;
                    };
                    let old_enough = report
                        .created
                        .duration_since(info.modified)
                        .is_ok_and(|age| age >= minimum_age);
                    // Validate the resolved path, not the requested one: a junction
                    // that redirects outside the cache roots is refused here.
                    if !old_enough
                        || native::eligible_file(&info).is_err()
                        || paths.allow_file(final_text).is_err()
                    {
                        report.skipped += 1;
                        continue;
                    }
                    if !seen.insert((info.identity.volume, info.identity.index)) {
                        continue;
                    }
                    result.files += 1;
                    result.bytes = result.bytes.saturating_add(info.identity.bytes);
                    total_bytes = total_bytes.saturating_add(info.identity.bytes);
                    report.files.push(Candidate {
                        info,
                        rule_name: rule.name.clone(),
                        guard: guard.clone(),
                    });
                    if visits.is_multiple_of(128) {
                        control.update(Progress {
                            label: rule.name.clone(),
                            completed: index,
                            total: rules.len(),
                            files: report.files.len(),
                            bytes: total_bytes,
                        });
                    }
                }
            }
        }
        if result.files > 0 {
            result.status = "可查看明细".into();
        }
        report.rules.push(result);
        control.update(Progress {
            label: rule.name,
            completed: index + 1,
            total: rules.len(),
            files: report.files.len(),
            bytes: total_bytes,
        });
    }
    if control.cancelled() {
        report.complete = false;
    }
    report.files.sort_by(|a, b| {
        b.info
            .identity
            .bytes
            .cmp(&a.info.identity.bytes)
            .then_with(|| a.info.path.cmp(&b.info.path))
    });
    report
        .directories
        .sort_by_key(|candidate| std::cmp::Reverse(candidate.info.path.components().count()));
    Ok(report)
}

pub(crate) fn clean(
    report: &ScanReport,
    paths: &Paths,
    excluded: &HashSet<String>,
    control: &Control,
    log: &mut impl Write,
) -> Result<CleanupReport, String> {
    if !report.cleanable() {
        return Err("扫描未完成或没有可清理项目，请重新扫描。".into());
    }
    if !report
        .created
        .elapsed()
        .is_ok_and(|age| age <= SCAN_LIFETIME)
    {
        return Err("扫描结果已过期或系统时间异常，请重新扫描。".into());
    }
    writeln!(
        log,
        "Roomy 清理开始：{} 个文件，{} 个目录候选；永久删除，无回收站。",
        report.files.len(),
        report.directories.len()
    )
    .and_then(|_| log.flush())
    .map_err(|error| format!("无法写入清理日志；未开始删除：{error}"))?;
    let mut result = CleanupReport::default();
    let mut running = native::processes();
    let total = report.files.len() + report.directories.len();
    for (index, (candidate, directory)) in report
        .files
        .iter()
        .map(|candidate| (candidate, false))
        .chain(report.directories.iter().map(|candidate| (candidate, true)))
        .enumerate()
    {
        if control.cancelled() {
            result.cancelled = true;
            break;
        }
        if index.is_multiple_of(32) {
            running = native::processes();
        }
        let path = candidate.info.path.to_str().ok_or("候选路径字符无效")?;
        let outcome = (|| {
            if excluded.contains(&key(path)) {
                return Err("用户已排除此文件".into());
            }
            active(&candidate.guard, &running)?;
            if directory {
                if !paths.allow_directory_removal(path) {
                    return Err("此目录受保护".into());
                }
            } else {
                paths.allow_file(path)?;
                if !SystemTime::now()
                    .duration_since(candidate.info.modified)
                    .is_ok_and(|age| age >= report.minimum_age)
                {
                    return Err("文件过新或系统时间异常".into());
                }
            }
            writeln!(
                log,
                "准备删除 [{}] {}",
                candidate.rule_name,
                candidate.info.path.display()
            )
            .and_then(|_| log.flush())
            .map_err(|error| format!("无法写入清理日志：{error}"))?;
            native::delete(
                &candidate.info.path,
                candidate.info.identity,
                directory,
                &control.cancel,
            )
        })();
        let line = match outcome {
            Ok(()) => {
                if directory {
                    result.directories += 1;
                } else {
                    result.deleted += 1;
                    result.bytes = result.bytes.saturating_add(candidate.info.identity.bytes);
                }
                format!(
                    "已删除 [{}] {}",
                    candidate.rule_name,
                    candidate.info.path.display()
                )
            }
            Err(error) => {
                result.skipped += 1;
                format!(
                    "已保留 [{}] {}：{error}",
                    candidate.rule_name,
                    candidate.info.path.display()
                )
            }
        };
        writeln!(log, "{line}")
            .and_then(|_| log.flush())
            .map_err(|error| format!("日志写入中断；已停止后续清理，请查看已有日志：{error}"))?;
        if result.lines.len() < 1000 {
            result.lines.push(line);
        }
        control.update(Progress {
            label: candidate.rule_name.clone(),
            completed: index + 1,
            total,
            files: result.deleted,
            bytes: result.bytes,
        });
    }
    writeln!(
        log,
        "清理结束：删除 {} 个文件、{} 个空目录，{} 字节；保留/失败 {}，已取消 {}。",
        result.deleted, result.directories, result.bytes, result.skipped, result.cancelled
    )
    .and_then(|_| log.flush())
    .map_err(|error| format!("清理完成但日志摘要未保存：{error}"))?;
    Ok(result)
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests;
