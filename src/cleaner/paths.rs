use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

use super::{native, rules::Rule};

#[derive(Debug, Clone)]
pub(crate) struct Paths {
    variables: BTreeMap<String, String>,
    roots: Vec<String>,
    temp_roots: Vec<String>,
    protected: Vec<String>,
}

impl Paths {
    pub fn system() -> Self {
        let mut variables = BTreeMap::new();
        for name in [
            "LOCALAPPDATA",
            "APPDATA",
            "USERPROFILE",
            "TEMP",
            "TMP",
            "WINDIR",
            "SYSTEMROOT",
            "SYSTEMDRIVE",
            "PROGRAMDATA",
            "PROGRAMFILES",
            "PROGRAMFILES(X86)",
        ] {
            if let Ok(value) = std::env::var(name) {
                variables.insert(name.to_owned(), value);
            }
        }
        if let Some(profile) = variables.get("USERPROFILE") {
            variables.insert(
                "LOCALLOWAPPDATA".into(),
                format!("{profile}\\AppData\\LocalLow"),
            );
        }
        for (alias, name) in [
            ("COMMONAPPDATA", "PROGRAMDATA"),
            ("PROGRAMFILESX86", "PROGRAMFILES(X86)"),
            ("SYSTEMROOT", "WINDIR"),
            ("WINDIR", "SYSTEMROOT"),
        ] {
            if !variables.contains_key(alias)
                && let Some(value) = variables.get(name).cloned()
            {
                variables.insert(alias.into(), value);
            }
        }
        if let Some(windows) = variables.get("WINDIR") {
            variables.insert("SYSTEM".into(), format!("{windows}\\System32"));
        }
        Self::new(variables)
    }

    pub fn new(variables: BTreeMap<String, String>) -> Self {
        let mut paths = Self {
            variables,
            roots: Vec::new(),
            temp_roots: Vec::new(),
            protected: Vec::new(),
        };
        for variable in ["LOCALAPPDATA", "APPDATA", "LOCALLOWAPPDATA"] {
            if let Some(value) = paths.variables.get(variable)
                && let Ok(path) = normalize(value, false)
                && path.len() > 3
            {
                paths.roots.push(path);
            }
        }
        if let Ok(temp) = paths.expand("%WinDir%\\Temp") {
            paths.roots.push(temp.clone());
            paths.temp_roots.push(temp);
        }
        for variable in ["TEMP", "TMP"] {
            if let Some(value) = paths.variables.get(variable)
                && let Ok(path) = normalize(value, false)
                && paths.roots.iter().any(|root| within(&path, root, false))
            {
                paths.temp_roots.push(path);
            }
        }
        if let Ok(temp) = paths.expand("%LocalAppData%\\Temp") {
            paths.temp_roots.push(temp);
        }
        paths
    }

    pub fn protect(&mut self, path: &std::path::Path) {
        if let Some(value) = path.to_str()
            && let Ok(value) = normalize(value, false)
        {
            self.protected.push(value);
        }
    }

    pub fn expand(&self, raw: &str) -> Result<String, String> {
        let mut result = String::new();
        let mut rest = raw;
        while let Some(start) = rest.find('%') {
            result.push_str(&rest[..start]);
            rest = &rest[start + 1..];
            let end = rest.find('%').ok_or("环境变量缺少闭合的 %")?;
            let name = rest[..end].to_ascii_uppercase();
            let value = self
                .variables
                .get(&name)
                .ok_or_else(|| format!("不支持或不可用的环境变量：%{name}%"))?;
            result.push_str(value);
            rest = &rest[end + 1..];
            if result.len() > 4096 {
                return Err("展开后的路径过长".into());
            }
        }
        result.push_str(rest);
        normalize(&result, true)
    }

    pub fn audit(&self, rule: &mut Rule) {
        let mut reasons = Vec::new();
        for file in &rule.files {
            match self.expand(&file.path) {
                Ok(path) => {
                    if let Err(error) = self.allow_rule(&path, &file.patterns) {
                        reasons.push(format!("{}：{error}", file.path));
                    }
                }
                Err(error) => reasons.push(error),
            }
        }
        for exclusion in &rule.excludes {
            if let Err(error) = self.expand(&exclusion.path) {
                reasons.push(format!("无法安全解释排除规则：{error}"));
            }
        }
        for detection in &rule.detect_files {
            if let Err(error) = self.expand(detection) {
                reasons.push(format!("无法解释检测路径：{error}"));
            }
        }
        for special in &rule.special_detect {
            if special_path(special).is_none() && !special.eq_ignore_ascii_case("DET_IE") {
                reasons.push(format!("不支持的 SpecialDetect：{special}"));
            }
        }
        for reason in reasons {
            rule.block(reason);
        }
    }

    pub fn allow_rule(&self, path: &str, patterns: &[String]) -> Result<(), String> {
        self.allow_location(path)?;
        if self.is_junk_directory(path) || patterns.iter().all(|pattern| junk_extension(pattern)) {
            Ok(())
        } else {
            Err("非缓存目录中的宽泛规则被阻止，仅允许明确的日志/临时文件模式".into())
        }
    }

    pub fn allow_file(&self, path: &str) -> Result<(), String> {
        self.allow_location(path)?;
        let name = path.rsplit('\\').next().unwrap_or_default().to_lowercase();
        let stem = name
            .strip_suffix("-journal")
            .or_else(|| name.strip_suffix("-wal"))
            .or_else(|| name.strip_suffix("-shm"))
            .unwrap_or(&name);
        if [
            "cookies",
            "cookies.sqlite",
            "login data",
            "web data",
            "history",
            "bookmarks",
            "bookmarks.bak",
            "preferences",
            "local state",
            "logins.json",
            "key4.db",
            "key3.db",
            "cert9.db",
            "places.sqlite",
            "formhistory.sqlite",
            "extensions.json",
            "settings.json",
        ]
        .contains(&stem)
            || protected_extension(&name)
        {
            return Err("用户资料、凭据、文档或程序文件受保护".into());
        }
        let parent = path.rsplit_once('\\').map_or("", |(parent, _)| parent);
        if self.is_junk_directory(parent) || junk_extension(&name) {
            Ok(())
        } else {
            Err("文件不位于缓存目录，也不是允许的临时/日志文件".into())
        }
    }

    pub fn allow_directory_removal(&self, path: &str) -> bool {
        self.allow_location(path).is_ok()
            && self.is_junk_directory(path)
            && !self
                .roots
                .iter()
                .chain(&self.temp_roots)
                .any(|root| key(path) == key(root))
    }

    fn allow_location(&self, path: &str) -> Result<(), String> {
        let normalized = normalize(path, true)?;
        if !self.roots.iter().any(|root| {
            within(&normalized, root, false)
                || self
                    .temp_roots
                    .iter()
                    .any(|temp| key(temp) == key(root) && key(path) == key(root))
        }) {
            return Err(
                "只允许用户 AppData 子目录和 Windows Temp；磁盘根目录、安装目录与系统目录受保护"
                    .into(),
            );
        }
        if self
            .protected
            .iter()
            .any(|root| within(&normalized, root, true))
        {
            return Err("Roomy 自身数据和规则文件受保护".into());
        }
        if normalized.split('\\').any(|part| {
            [
                "documents",
                "desktop",
                "downloads",
                "pictures",
                "music",
                "videos",
                "onedrive",
            ]
            .contains(&part.to_ascii_lowercase().as_str())
        }) {
            return Err("个人文件夹受保护".into());
        }
        Ok(())
    }

    fn is_junk_directory(&self, path: &str) -> bool {
        if self.temp_roots.iter().any(|root| within(path, root, true)) {
            return true;
        }
        self.roots.iter().any(|root| {
            let path = key(path);
            let root = key(root);
            path.strip_prefix(&(root + "\\")).is_some_and(|relative| {
                relative.split('\\').any(|part| {
                    matches!(
                        part,
                        "cache"
                            | "cache2"
                            | "caches"
                            | "cacheddata"
                            | "cachestorage"
                            | "gpucache"
                            | "code cache"
                            | "shadercache"
                            | "grshadercache"
                            | "temp"
                            | "tmp"
                            | "logs"
                            | "log"
                            | "crashdumps"
                    )
                })
            })
        })
    }
}

pub(crate) fn normalize(raw: &str, wildcards: bool) -> Result<String, String> {
    let value = raw.replace('/', "\\");
    let bytes = value.as_bytes();
    if value.len() > 4096
        || bytes.len() < 3
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || bytes[2] != b'\\'
    {
        return Err("必须是本地磁盘的绝对路径；不允许 UNC、设备路径或相对路径".into());
    }
    let parts: Vec<&str> = value[3..]
        .split('\\')
        .filter(|part| !part.is_empty())
        .collect();
    if parts.len() > 64
        || parts.iter().any(|part| {
            *part == "."
                || *part == ".."
                || part.ends_with(['.', ' '])
                || part.contains([':', '<', '>', '"', '|', '%'])
                || part.chars().any(char::is_control)
                || (!wildcards && part.contains(['*', '?']))
                || reserved_name(part)
        })
    {
        return Err("路径含有遍历、数据流、保留名称或不安全字符".into());
    }
    Ok(format!(
        "{}:\\{}",
        (bytes[0] as char).to_ascii_uppercase(),
        parts.join("\\")
    ))
}

fn reserved_name(part: &str) -> bool {
    let name = part
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    ["CON", "PRN", "AUX", "NUL"].contains(&name.as_str())
        || ["COM", "LPT"].iter().any(|prefix| {
            name.strip_prefix(prefix).is_some_and(|suffix| {
                suffix.len() == 1 && matches!(suffix.as_bytes()[0], b'1'..=b'9')
            })
        })
}

pub(crate) fn key(path: &str) -> String {
    path.trim_end_matches('\\').to_lowercase()
}

pub(crate) fn within(path: &str, root: &str, equal: bool) -> bool {
    let path = key(path);
    let root = key(root);
    (equal && path == root) || path.starts_with(&(root + "\\"))
}

fn junk_extension(pattern: &str) -> bool {
    pattern.rsplit_once('.').is_some_and(|(_, extension)| {
        ["log", "tmp", "temp", "dmp", "etl"].contains(&extension.to_ascii_lowercase().as_str())
    })
}

fn protected_extension(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        [
            "exe", "dll", "sys", "msi", "msix", "lnk", "url", "ps1", "bat", "cmd", "doc", "docx",
            "xls", "xlsx", "ppt", "pptx", "pdf", "odt", "ods", "odp", "pem", "key",
        ]
        .contains(&extension)
    })
}

pub(crate) fn special_path(code: &str) -> Option<&'static str> {
    match code.to_ascii_uppercase().as_str() {
        "DET_CHROME" => Some("%LocalAppData%\\Google\\Chrome\\User Data"),
        "DET_EDGE" => Some("%LocalAppData%\\Microsoft\\Edge\\User Data"),
        "DET_FIREFOX" => Some("%AppData%\\Mozilla\\Firefox"),
        "DET_OPERA" => Some("%AppData%\\Opera Software\\Opera Stable"),
        "DET_THUNDERBIRD" => Some("%AppData%\\Thunderbird"),
        "DET_WINSTORE" => Some("%LocalAppData%\\Packages"),
        _ => None,
    }
}

pub(crate) fn wildcard(pattern: &str, value: &str) -> bool {
    let pattern: Vec<char> = if pattern == "*.*" { "*" } else { pattern }
        .to_lowercase()
        .chars()
        .collect();
    let value: Vec<char> = value.to_lowercase().chars().collect();
    let (mut p, mut v, mut star, mut retry) = (0, 0, None, 0);
    while v < value.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == value[v]) {
            p += 1;
            v += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            p += 1;
            retry = v;
        } else if let Some(at) = star {
            retry += 1;
            v = retry;
            p = at + 1;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

pub(crate) fn expand_paths(
    pattern: &str,
    directories_only: bool,
    cancel: &AtomicBool,
) -> Result<Vec<PathBuf>, String> {
    let pattern = normalize(pattern, true)?;
    let parts: Vec<&str> = pattern[3..]
        .split('\\')
        .filter(|part| !part.is_empty())
        .collect();
    let mut paths = vec![PathBuf::from(&pattern[..3])];
    for (index, part) in parts.iter().enumerate() {
        let require_directory = directories_only || index + 1 < parts.len();
        let mut next = Vec::new();
        for parent in paths {
            if cancel.load(Ordering::Relaxed) {
                return Err("扫描已取消".into());
            }
            if part.contains(['*', '?']) {
                let entries = match fs::read_dir(&parent) {
                    Ok(entries) => entries,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(format!("无法展开 {}：{error}", parent.display())),
                };
                for entry in entries {
                    if cancel.load(Ordering::Relaxed) {
                        return Err("扫描已取消".into());
                    }
                    let entry = entry.map_err(|error| error.to_string())?;
                    if entry
                        .file_name()
                        .to_str()
                        .is_some_and(|name| wildcard(part, name))
                        && safe_target(&entry.path(), require_directory)?
                    {
                        next.push(entry.path());
                    }
                    if next.len() > 4096 {
                        return Err("通配符展开超过 4096 个路径，请缩小规则范围。".into());
                    }
                }
            } else {
                let path = parent.join(part);
                if safe_target(&path, require_directory)? {
                    next.push(path);
                }
            }
            if next.len() > 4096 {
                return Err("通配符展开超过 4096 个目录，请缩小规则范围。".into());
            }
        }
        paths = next;
    }
    paths.sort();
    paths.dedup();
    Ok(paths)
}

fn safe_target(path: &std::path::Path, directory: bool) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if native::is_reparse(&metadata) => {
            Err(format!("重解析点/链接不能用于规则路径：{}", path.display()))
        }
        Ok(metadata) => Ok(if directory {
            metadata.is_dir()
        } else {
            metadata.is_file() || metadata.is_dir()
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("无法读取 {}：{error}", path.display())),
    }
}
