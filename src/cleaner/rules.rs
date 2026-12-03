use std::{collections::HashSet, fs::File, io::Read, path::Path};

const MAX_DATABASE_BYTES: usize = 8 * 1024 * 1024;
const MAX_RULES: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileKey {
    pub path: String,
    pub patterns: Vec<String>,
    pub recurse: bool,
    pub remove_self: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExcludeKind {
    File,
    Path,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Exclude {
    pub kind: ExcludeKind,
    pub path: String,
    pub patterns: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rule {
    pub id: usize,
    pub name: String,
    pub category: String,
    pub origin: String,
    pub imported: bool,
    pub default_selected: bool,
    pub warning: Option<String>,
    pub source: String,
    pub files: Vec<FileKey>,
    pub excludes: Vec<Exclude>,
    pub detect_files: Vec<String>,
    pub detect_registry: Vec<String>,
    pub special_detect: Vec<String>,
    pub blocked: Vec<String>,
}

impl Rule {
    pub fn selectable(&self) -> bool {
        self.blocked.is_empty() && !self.files.is_empty()
    }

    pub fn block(&mut self, reason: impl Into<String>) {
        let reason = reason.into();
        if !self.blocked.contains(&reason) {
            self.blocked.push(reason);
        }
        self.default_selected = false;
    }
}

pub(crate) fn built_in() -> Vec<Rule> {
    parse(
        include_str!("../../rules/builtin.ini"),
        "Roomy 内置",
        false,
        0,
    )
    .expect("the embedded rules are valid")
}

pub(crate) fn load(path: &Path, first_id: usize) -> Result<Vec<Rule>, String> {
    let file = File::open(path).map_err(|error| format!("无法读取规则：{error}"))?;
    let mut bytes = Vec::new();
    file.take((MAX_DATABASE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("读取规则失败：{error}"))?;
    if bytes.len() > MAX_DATABASE_BYTES {
        return Err("规则文件超过 8 MiB，已拒绝导入。".into());
    }
    let text = decode(&bytes)?;
    let origin = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("导入规则");
    parse(&text, origin, true, first_id)
}

pub(crate) fn decode(bytes: &[u8]) -> Result<String, String> {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        if !bytes.len().is_multiple_of(2) {
            return Err("UTF-16 规则文件长度无效。".into());
        }
        let little = bytes[0] == 0xff;
        let words: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|pair| {
                if little {
                    u16::from_le_bytes([pair[0], pair[1]])
                } else {
                    u16::from_be_bytes([pair[0], pair[1]])
                }
            })
            .collect();
        String::from_utf16(&words).map_err(|_| "规则文件含有无效 UTF-16 字符。".into())
    } else {
        let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
        String::from_utf8(bytes.to_vec())
            .map_err(|_| "规则文件必须采用 UTF-8 或带 BOM 的 UTF-16 编码。".into())
    }
}

pub(crate) fn parse(
    text: &str,
    origin: &str,
    imported: bool,
    first_id: usize,
) -> Result<Vec<Rule>, String> {
    if text.len() > MAX_DATABASE_BYTES || text.contains('\0') {
        return Err("规则文件过大或含有 NUL 字符，已拒绝导入。".into());
    }
    let mut rules = Vec::new();
    let mut current: Option<Rule> = None;
    let mut keys = HashSet::new();
    // CR-only files are accepted, without changing the meaning of any directive.
    for raw in text.trim_start_matches('\u{feff}').split(['\r', '\n']) {
        let line = raw.trim();
        if line.starts_with('[') && line.ends_with(']') {
            finish(&mut rules, current.take());
            if rules.len() >= MAX_RULES {
                return Err("规则数量超过 10000，已拒绝导入。".into());
            }
            keys.clear();
            let name = line[1..line.len() - 1].trim();
            if name.eq_ignore_ascii_case("version")
                || name.to_ascii_lowercase().starts_with("winapp2")
            {
                continue;
            }
            let mut rule = Rule {
                id: first_id + rules.len(),
                name: name.trim_end_matches('*').trim_end().to_owned(),
                category: "其他应用".into(),
                origin: origin.to_owned(),
                imported,
                default_selected: false,
                warning: None,
                source: format!("{raw}\n"),
                files: Vec::new(),
                excludes: Vec::new(),
                detect_files: Vec::new(),
                detect_registry: Vec::new(),
                special_detect: Vec::new(),
                blocked: Vec::new(),
            };
            if name.is_empty() || name.len() > 256 || name.chars().any(char::is_control) {
                rule.block("规则名称无效");
            }
            current = Some(rule);
            continue;
        }
        let Some(rule) = current.as_mut() else {
            continue;
        };
        rule.source.push_str(raw);
        rule.source.push('\n');
        if line.is_empty() || line.starts_with([';', '#']) {
            continue;
        }
        if line.len() > 4096 || line.chars().any(char::is_control) {
            rule.block("规则行过长或含有控制字符");
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            rule.block(format!("无法解释的规则行：{line}"));
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        // Winapp2 documents bare Detect/DetectFile lines with OR logic, so those
        // may repeat; every other directive stays unique per entry.
        if !matches!(key.as_str(), "detect" | "detectfile" | "specialdetect")
            && !keys.insert(key.clone())
        {
            rule.block(format!("重复指令：{key}"));
            continue;
        }
        if value.is_empty() {
            rule.block(format!("空指令：{key}"));
            continue;
        }
        match key.as_str() {
            "langsecref" => {
                rule.category = match value {
                    "3029" => "Google Chrome",
                    "3001" => "浏览器",
                    "3002" => "Windows",
                    "3003" => "Windows",
                    "3021" => "应用缓存",
                    "3022" => "浏览器",
                    _ => "其他应用",
                }
                .into();
            }
            "section" => rule.category = value.to_owned(),
            "langref" | "description" => {}
            "default" => rule.default_selected = !imported && value.eq_ignore_ascii_case("true"),
            "warning" => rule.warning = Some(value.to_owned()),
            "specialdetect" => rule.special_detect.push(value.to_owned()),
            _ if numbered(&key, "detectfile", false) => rule.detect_files.push(value.to_owned()),
            _ if numbered(&key, "detect", false) => rule.detect_registry.push(value.to_owned()),
            _ if numbered(&key, "filekey", true) => match file_key(value) {
                Ok(file) => rule.files.push(file),
                Err(error) => rule.block(format!("{key}：{error}")),
            },
            _ if numbered(&key, "excludekey", true) => match exclude(value) {
                Ok(Some(exclude)) => rule.excludes.push(exclude),
                Ok(None) => {} // REG exclusions cannot affect a file-only rule.
                Err(error) => rule.block(format!("{key}：{error}")),
            },
            _ => rule.block(format!("不支持的指令：{key}（不会部分执行此条目）")),
        }
    }
    finish(&mut rules, current);
    if rules.is_empty() {
        return Err("文件中没有可识别的清理条目。".into());
    }
    Ok(rules)
}

fn finish(rules: &mut Vec<Rule>, current: Option<Rule>) {
    if let Some(mut rule) = current {
        if rule.files.is_empty() {
            rule.block("没有可执行的文件规则");
        }
        if !rule.blocked.is_empty() {
            rule.default_selected = false;
        }
        rules.push(rule);
    }
}

fn numbered(key: &str, prefix: &str, required: bool) -> bool {
    key.strip_prefix(prefix).is_some_and(|suffix| {
        (!required || !suffix.is_empty()) && suffix.bytes().all(|byte| byte.is_ascii_digit())
    })
}

pub(crate) fn file_key(value: &str) -> Result<FileKey, String> {
    let parts: Vec<&str> = value.split('|').map(str::trim).collect();
    if !(2..=4).contains(&parts.len()) || parts[0].is_empty() {
        return Err("应为 路径|文件模式|可选标志".into());
    }
    let flag = |part: &str| {
        part.eq_ignore_ascii_case("recurse") || part.eq_ignore_ascii_case("removeself")
    };
    let patterns = if flag(parts[1]) {
        vec!["*".into()]
    } else {
        patterns(parts[1])?
    };
    let mut recurse = false;
    let mut remove_self = false;
    for part in parts.iter().skip(if flag(parts[1]) { 1 } else { 2 }) {
        if part.eq_ignore_ascii_case("recurse") {
            recurse = true;
        } else if part.eq_ignore_ascii_case("removeself") {
            recurse = true;
            remove_self = true;
        } else {
            return Err(format!("未知标志：{part}"));
        }
    }
    Ok(FileKey {
        path: parts[0].into(),
        patterns,
        recurse,
        remove_self,
    })
}

fn patterns(value: &str) -> Result<Vec<String>, String> {
    let patterns: Vec<String> = value
        .split(';')
        .map(|part| part.trim().to_owned())
        .collect();
    if patterns.len() > 64
        || patterns.iter().any(|pattern| {
            pattern.is_empty()
                || pattern == "."
                || pattern == ".."
                || pattern.contains(['\\', '/', ':', '|', '%'])
                || pattern.chars().any(char::is_control)
        })
    {
        return Err("文件模式为空、过多或包含路径/变量".into());
    }
    Ok(patterns)
}

fn exclude(value: &str) -> Result<Option<Exclude>, String> {
    let parts: Vec<&str> = value.split('|').map(str::trim).collect();
    if !(2..=3).contains(&parts.len()) || parts[1].is_empty() {
        return Err("排除规则格式无效".into());
    }
    let kind = match parts[0].to_ascii_uppercase().as_str() {
        "REG" => return Ok(None),
        "FILE" if parts.len() == 3 => ExcludeKind::File,
        "PATH" => ExcludeKind::Path,
        _ => return Err("不支持或不完整的排除类型".into()),
    };
    Ok(Some(Exclude {
        kind,
        path: parts[1].into(),
        patterns: if parts.len() == 3 {
            patterns(parts[2])?
        } else {
            vec!["*".into()]
        },
    }))
}
