use std::{
    collections::HashSet,
    fs::{File, Metadata, OpenOptions},
    os::windows::{fs::MetadataExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};

use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, ERROR_PATH_NOT_FOUND, HANDLE,
        },
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_READONLY,
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM, FILE_DISPOSITION_INFO,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileDispositionInfo,
            GETFINALPATHNAMEBYHANDLE_FLAGS, GetFileInformationByHandle, GetFinalPathNameByHandleW,
            SetFileInformationByHandle,
        },
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Registry::{
                HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_CONFIG, HKEY_CURRENT_USER,
                HKEY_LOCAL_MACHINE, HKEY_USERS, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
                RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
            },
        },
    },
    core::PCWSTR,
};

use super::paths::{key, normalize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Identity {
    pub volume: u32,
    pub index: u64,
    pub bytes: u64,
    pub written: u64,
    pub links: u32,
    pub attributes: u32,
}

impl Identity {
    pub fn directory(self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0
    }

    pub fn same_file(self, other: Self) -> bool {
        self.volume == other.volume && self.index == other.index && self.index != 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Info {
    pub path: PathBuf,
    pub identity: Identity,
    pub modified: SystemTime,
}

struct Opened {
    file: File,
    info: Info,
}

pub(crate) fn is_reparse(metadata: &Metadata) -> bool {
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
}

pub(crate) fn inspect(path: &Path) -> Result<Info, String> {
    open(path, false, false).map(|opened| opened.info)
}

fn open(path: &Path, deleting: bool, exclusive: bool) -> Result<Opened, String> {
    let access = FILE_READ_ATTRIBUTES.0 | if deleting { DELETE.0 } else { 0 };
    let sharing = if exclusive {
        FILE_SHARE_READ.0
    } else {
        FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0
    };
    let file = OpenOptions::new()
        .access_mode(access)
        .share_mode(sharing)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .map_err(|error| error.to_string())?;
    let handle = HANDLE(file.as_raw_handle());
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle remains owned by file; info is a valid writable Win32 buffer.
    unsafe { GetFileInformationByHandle(handle, &mut info) }.map_err(|error| error.to_string())?;
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err("重解析点、符号链接或 junction 已跳过".into());
    }
    let mut buffer = vec![0_u16; 32768];
    // SAFETY: buffer is writable and the handle lives throughout the call.
    let length = unsafe {
        GetFinalPathNameByHandleW(handle, &mut buffer, GETFINALPATHNAMEBYHANDLE_FLAGS(0))
    } as usize;
    if length == 0 || length >= buffer.len() {
        return Err(format!(
            "无法验证实际文件路径：{}",
            std::io::Error::last_os_error()
        ));
    }
    let final_path =
        String::from_utf16(&buffer[..length]).map_err(|_| "文件路径包含无效字符，已跳过")?;
    let final_path = final_path.strip_prefix(r"\\?\").unwrap_or(&final_path);
    let final_path = normalize(final_path, false)?;
    // The requested path may use a short (8.3) component or resolve through a
    // junction. The final path is what the caller validates against the allowed
    // cache roots, and it becomes the candidate path, so a redirected object is
    // either inside a cache directory or refused.
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    Ok(Opened {
        file,
        info: Info {
            path: PathBuf::from(final_path),
            identity: Identity {
                volume: info.dwVolumeSerialNumber,
                index: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
                bytes: (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow),
                written: (u64::from(info.ftLastWriteTime.dwHighDateTime) << 32)
                    | u64::from(info.ftLastWriteTime.dwLowDateTime),
                links: info.nNumberOfLinks,
                attributes: info.dwFileAttributes,
            },
            modified: metadata.modified().map_err(|error| error.to_string())?,
        },
    })
}

pub(crate) fn eligible_file(info: &Info) -> Result<(), String> {
    let identity = info.identity;
    if identity.directory() || identity.index == 0 || identity.links != 1 {
        return Err("不是普通文件、文件身份不可验证或存在硬链接".into());
    }
    if identity.attributes & (FILE_ATTRIBUTE_READONLY.0 | FILE_ATTRIBUTE_SYSTEM.0) != 0 {
        return Err("只读或系统文件受保护".into());
    }
    Ok(())
}

pub(crate) fn delete(
    path: &Path,
    expected: Identity,
    directory: bool,
    cancel: &AtomicBool,
) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("已取消".into());
    }
    // The deletion goes through this handle, never the path, and the open denies
    // write/delete sharing: nothing can swap or change the object after the check.
    let opened = open(path, true, true)?;
    // Scan candidates already use the final, long path. A redirection added
    // after preview must not be accepted, even when it reaches the same file.
    let requested = normalize(path.to_str().ok_or("候选路径字符无效")?, false)?;
    if key(&opened.info.path.to_string_lossy()) != key(&requested) {
        return Err("路径在扫描后被重定向，已跳过；请重新扫描".into());
    }
    let actual = opened.info.identity;
    if !actual.same_file(expected)
        || actual.directory() != directory
        || (!directory && (actual.bytes != expected.bytes || actual.written != expected.written))
    {
        return Err("文件在扫描后发生变化，已跳过；请重新扫描".into());
    }
    if directory {
        if actual.attributes & FILE_ATTRIBUTE_SYSTEM.0 != 0 {
            return Err("系统目录受保护".into());
        }
        if std::fs::read_dir(path)
            .map_err(|error| error.to_string())?
            .next()
            .is_some()
        {
            return Err("目录仍有内容，已保留".into());
        }
    } else {
        eligible_file(&opened.info)?;
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("已取消".into());
    }
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: this exclusively opened, identity-checked handle targets exactly the
    // scanned object; the disposition buffer is valid. No path-based delete follows.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(opened.file.as_raw_handle()),
            FileDispositionInfo,
            std::ptr::from_ref(&disposition).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    }
    .map_err(|error| error.to_string())?;
    drop(opened);
    Ok(())
}

struct SnapshotHandle(HANDLE);

impl Drop for SnapshotHandle {
    fn drop(&mut self) {
        // SAFETY: this type uniquely owns a successful Toolhelp snapshot handle.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub(crate) fn processes() -> Result<HashSet<String>, String> {
    // SAFETY: creating a read-only snapshot does not access process memory.
    let snapshot = SnapshotHandle(
        unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
            .map_err(|error| format!("无法枚举运行中的应用：{error}"))?,
    );
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: entry has the required size and snapshot is valid throughout enumeration.
    unsafe { Process32FirstW(snapshot.0, &mut entry) }.map_err(|error| error.to_string())?;
    let mut names = HashSet::new();
    loop {
        let end = entry
            .szExeFile
            .iter()
            .position(|value| *value == 0)
            .unwrap_or(entry.szExeFile.len());
        names.insert(String::from_utf16_lossy(&entry.szExeFile[..end]).to_lowercase());
        if names.len() > 20_000 {
            return Err("进程列表过大，无法安全验证应用状态".into());
        }
        // SAFETY: snapshot and sized output entry remain valid.
        if let Err(error) = unsafe { Process32NextW(snapshot.0, &mut entry) } {
            if error.code().0 as u32 & 0xFFFF == ERROR_NO_MORE_FILES.0 {
                break;
            }
            return Err(format!("进程枚举未完成：{error}"));
        }
    }
    Ok(names)
}

struct RegistryHandle(HKEY);

impl Drop for RegistryHandle {
    fn drop(&mut self) {
        // SAFETY: this type owns only successfully opened, non-predefined registry keys.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

pub(crate) fn registry_detects(raw: &str) -> Result<bool, String> {
    if raw.chars().any(char::is_control) || raw.contains(['*', '?']) {
        return Err("不支持的注册表检测表达式".into());
    }
    let (path, value) = raw
        .split_once('|')
        .map_or((raw, None), |(path, value)| (path, Some(value)));
    let (hive, subkey) = path.split_once('\\').ok_or("注册表检测缺少子路径")?;
    let hive = match hive.to_ascii_uppercase().as_str() {
        "HKCU" | "HKEY_CURRENT_USER" => HKEY_CURRENT_USER,
        "HKLM" | "HKEY_LOCAL_MACHINE" => HKEY_LOCAL_MACHINE,
        "HKCR" | "HKEY_CLASSES_ROOT" => HKEY_CLASSES_ROOT,
        "HKU" | "HKEY_USERS" => HKEY_USERS,
        "HKCC" | "HKEY_CURRENT_CONFIG" => HKEY_CURRENT_CONFIG,
        _ => return Err("不支持的注册表检测根键".into()),
    };
    let subkey: Vec<u16> = subkey
        .trim_end_matches('\\')
        .encode_utf16()
        .chain([0])
        .collect();
    for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
        let mut opened = HKEY(std::ptr::null_mut());
        // SAFETY: strings are NUL-terminated; access is read-only, never registry deletion.
        let status = unsafe {
            RegOpenKeyExW(
                hive,
                PCWSTR(subkey.as_ptr()),
                None,
                KEY_READ | view,
                &mut opened,
            )
        };
        if status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND {
            continue;
        }
        if status.0 != 0 {
            return Err(format!("注册表检测失败：{status:?}"));
        }
        let opened = RegistryHandle(opened);
        let Some(value) = value else {
            return Ok(true);
        };
        let value: Vec<u16> = value.encode_utf16().chain([0]).collect();
        // SAFETY: this only checks value existence; no value data is read or modified.
        let status =
            unsafe { RegQueryValueExW(opened.0, PCWSTR(value.as_ptr()), None, None, None, None) };
        if status.0 == 0 {
            return Ok(true);
        }
        if status != ERROR_FILE_NOT_FOUND {
            return Err(format!("注册表值检测失败：{status:?}"));
        }
    }
    Ok(false)
}
