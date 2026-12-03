//! Rule and deletion safety regression cases. Executed only by GitHub Actions.
//! Every filesystem mutation is confined to a fresh, isolated fixture directory.

use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File, FileTimes},
    io::{self, Write},
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime},
};

use super::*;

static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);
const WEEK: Duration = Duration::from_secs(7 * 24 * 60 * 60);

struct Fixture {
    root: PathBuf,
    local: PathBuf,
    paths: Paths,
}

impl Fixture {
    fn new() -> Self {
        // Canonicalize so 8.3 short names (RUNNER~1) never differ from the
        // final paths Windows reports for opened objects.
        let temp = fs::canonicalize(std::env::temp_dir()).unwrap();
        let temp = temp.to_string_lossy();
        let temp = temp.strip_prefix(r"\\?\").unwrap_or(&temp);
        let root = PathBuf::from(temp).join(format!(
            "Roomy-ci-{}-{}",
            std::process::id(),
            NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
        ));
        let local = root.join("Profile").join("AppData").join("Local");
        let roaming = root.join("Profile").join("AppData").join("Roaming");
        let windows = root.join("Windows");
        for path in [&local, &roaming, &windows] {
            fs::create_dir_all(path).unwrap();
        }
        let variables = BTreeMap::from([
            ("LOCALAPPDATA".into(), local.to_str().unwrap().to_owned()),
            ("APPDATA".into(), roaming.to_str().unwrap().to_owned()),
            (
                "USERPROFILE".into(),
                root.join("Profile").to_str().unwrap().to_owned(),
            ),
            ("WINDIR".into(), windows.to_str().unwrap().to_owned()),
            (
                "TEMP".into(),
                local.join("Temp").to_str().unwrap().to_owned(),
            ),
        ]);
        Self {
            root,
            local,
            paths: Paths::new(variables),
        }
    }

    fn old(&self, relative: &str, body: &[u8]) -> PathBuf {
        let path = self.local.join(relative.replace('/', "\\"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut file = File::create(&path).unwrap();
        file.write_all(body).unwrap();
        file.set_times(FileTimes::new().set_modified(SystemTime::now() - WEEK * 2))
            .unwrap();
        path
    }

    fn rule(&self, body: &str) -> Rule {
        let mut rule = rules::parse(&format!("[Fixture *]\n{body}"), "fixture.ini", true, 0)
            .unwrap()
            .remove(0);
        self.paths.audit(&mut rule);
        rule
    }

    fn cache_rule(&self) -> Rule {
        self.rule(r"FileKey1=%LocalAppData%\Example\Cache|*|RECURSE")
    }
    fn scan(&self, rules: &[Rule]) -> ScanReport {
        let report = scan(rules, &self.paths, WEEK, &Control::new()).unwrap();
        if report.files.is_empty() && report.directories.is_empty() {
            eprintln!("empty scan statuses: {:#?}", report.rules);
            eprintln!("empty scan notices: {:#?}", report.notices);
        }
        report
    }
    fn clean(&self, report: &ScanReport) -> CleanupReport {
        clean(
            report,
            &self.paths,
            &HashSet::new(),
            &Control::new(),
            &mut Vec::new(),
        )
        .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn imported_defaults_are_never_trusted_and_source_is_preserved() {
    let text =
        "[Example *]\rDefault=True\rWarning=检查内容\rFileKey1=%LocalAppData%\\Example\\Cache|*\r";
    let rules = rules::parse(text, "import.ini", true, 10).unwrap();
    assert_eq!(rules[0].id, 10);
    assert!(!rules[0].default_selected);
    assert_eq!(rules[0].warning.as_deref(), Some("检查内容"));
    assert!(rules[0].source.contains("Default=True"));
    assert_eq!(rules[0].name, "Example");
}

#[test]
fn registry_or_unknown_directives_block_the_entire_rule() {
    for directive in [
        "RegKey1=HKCU\\Software\\Example",
        "VolumeCache=Windows Update Cleanup",
        "DetectOS=10.0",
        "SpecialKey1=COMMAND",
    ] {
        let rules = rules::parse(
            &format!("[Example]\nFileKey1=%LocalAppData%\\Example\\Cache|*\n{directive}"),
            "import.ini",
            true,
            0,
        )
        .unwrap();
        assert!(!rules[0].selectable(), "{directive}");
        assert!(!rules[0].default_selected);
    }
}

#[test]
fn malformed_flags_exclusions_and_duplicates_fail_closed() {
    for directive in [
        "FileKey2=%LocalAppData%\\Example\\Cache|*|DELETEALL",
        "ExcludeKey1=UNSUPPORTED|%LocalAppData%\\Example|*",
        "ExcludeKey1=FILE|%LocalAppData%\\Example",
        "FileKey1=%LocalAppData%\\Other\\Cache|*",
    ] {
        let rules = rules::parse(
            &format!("[Example]\nFileKey1=%LocalAppData%\\Example\\Cache|*\n{directive}"),
            "import.ini",
            true,
            0,
        )
        .unwrap();
        assert!(!rules[0].selectable(), "{directive}");
    }
}

#[test]
fn repeated_bare_detect_fields_are_or_conditions_not_duplicate_cleanup_keys() {
    let fixture = Fixture::new();
    fixture.old("Example/Cache/old.bin", b"cache");
    let rule = fixture.rule("DetectFile=%LocalAppData%\\Missing\nDetectFile=%LocalAppData%\\Example\\Cache\nFileKey1=%LocalAppData%\\Example\\Cache|*");
    assert!(rule.selectable());
    assert_eq!(fixture.scan(&[rule]).files.len(), 1);
}

#[test]
fn recurse_removeself_and_pattern_lists_have_explicit_semantics() {
    let file = rules::file_key(r"%LocalAppData%\Example\Cache|*.log;*.tmp|RECURSE").unwrap();
    assert_eq!(file.patterns, ["*.log", "*.tmp"]);
    assert!(file.recurse);
    assert!(!file.remove_self);
    let file = rules::file_key(r"%LocalAppData%\Example\Cache|REMOVESELF").unwrap();
    assert!(file.recurse && file.remove_self);
    assert_eq!(file.patterns, ["*"]);
}

#[test]
fn utf8_and_utf16_are_strictly_decoded() {
    let text = "[缓存]\nFileKey1=%Temp%|*";
    let mut bytes = vec![0xff, 0xfe];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(rules::decode(&bytes).unwrap(), text);
    assert!(rules::decode(&[0xff, 0xfe, 0x00]).is_err());
    assert!(rules::decode(&[0xff]).is_err());
    assert!(rules::parse("[x]\nFileKey1=C:\\Cache|*\0", "x", true, 0).is_err());
}

#[test]
fn path_traversal_unc_device_ads_and_drive_relative_paths_are_rejected() {
    for path in [
        r"C:\Cache\..\Documents",
        r"\\server\share\Cache",
        r"\\?\C:\Cache",
        r"C:Cache",
        r"C:\Cache\item:stream",
        r"C:\Cache\NUL.txt",
        r"C:\Cache\name. ",
    ] {
        assert!(paths::normalize(path, true).is_err(), "{path}");
    }
    assert!(!within(r"C:\AppDataBackup\Cache", r"C:\AppData", false));
}

#[test]
fn windows_wildcards_are_case_insensitive_and_match_extensionless_files() {
    assert!(wildcard("*.*", "LOCK"));
    assert!(wildcard("*.LOG", "app.log"));
    assert!(wildcard("cache-?.*", "cache-a.bin"));
    assert!(!wildcard("cache-?.*", "cache-aa.bin"));
    assert!(wildcard("*a*b", "long-a-long-b"));
}

#[test]
fn personal_and_install_directories_and_broad_noncache_rules_are_blocked() {
    let fixture = Fixture::new();
    for path in [
        r"%UserProfile%\Downloads\Cache",
        r"C:\Program Files\Example\Cache",
        r"%WinDir%\System32\Cache",
        r"%LocalAppData%\Example",
        r"%LocalAppData%\Example\CachedSettings",
    ] {
        let rule = fixture.rule(&format!("FileKey1={path}|*"));
        assert!(!rule.selectable(), "{path}");
    }
    assert!(
        fixture
            .rule(r"FileKey1=%LocalAppData%\Example\Cache|*")
            .selectable()
    );
    assert!(
        fixture
            .rule(r"FileKey1=%LocalAppData%\Example\Code Cache|*")
            .selectable()
    );
    assert!(
        fixture
            .rule(r"FileKey1=%LocalAppData%\Example|*.log;*.tmp|RECURSE")
            .selectable()
    );
}

#[test]
fn unreadable_exclusion_variables_block_the_rule_instead_of_being_ignored() {
    let fixture = Fixture::new();
    let rule = fixture
        .rule("FileKey1=%LocalAppData%\\Example\\Cache|*\nExcludeKey1=PATH|%Unknown%\\Important");
    assert!(!rule.selectable());
}

#[test]
fn scans_are_read_only_and_recent_credentials_and_documents_are_protected() {
    let fixture = Fixture::new();
    let old = fixture.old("Example/Cache/old.bin", b"old cache");
    let cookie = fixture.old("Example/Cache/Cookies", b"private");
    let password = fixture.old("Example/Cache/Login Data-wal", b"private");
    let document = fixture.old("Example/Cache/important.pdf", b"document");
    let recent = fixture.old("Example/Cache/recent.bin", b"recent");
    File::options()
        .write(true)
        .open(&recent)
        .unwrap()
        .set_times(FileTimes::new().set_modified(SystemTime::now()))
        .unwrap();
    let report = fixture.scan(&[fixture.cache_rule()]);
    assert_eq!(report.files.len(), 1);
    assert_eq!(report.files[0].info.path, old);
    for path in [&old, &cookie, &password, &document, &recent] {
        assert!(path.exists());
    }
    assert_eq!(fixture.clean(&report).deleted, 1);
    for path in [&cookie, &password, &document, &recent] {
        assert!(path.exists());
    }
}

#[test]
fn file_exclusions_are_direct_only_and_path_exclusions_are_recursive() {
    let fixture = Fixture::new();
    let direct = fixture.old("Example/Cache/keep.log", b"keep");
    let nested = fixture.old("Example/Cache/Nested/keep.log", b"clean");
    let protected = fixture.old("Example/Cache/Protected/Nested/other.log", b"keep");
    let rule = fixture.rule("FileKey1=%LocalAppData%\\Example\\Cache|*.log|RECURSE\nExcludeKey1=FILE|%LocalAppData%\\Example\\Cache|keep.log\nExcludeKey2=PATH|%LocalAppData%\\Example\\Cache\\Protected");
    let report = fixture.scan(&[rule]);
    assert_eq!(report.files.len(), 1);
    assert_eq!(report.files[0].info.path, nested);
    fixture.clean(&report);
    assert!(direct.exists() && protected.exists());
    assert!(!nested.exists());
}

#[test]
fn detectfile_supports_files_and_or_detection() {
    let fixture = Fixture::new();
    fixture.old("Example/detect.ini", b"exists");
    fixture.old("Example/Cache/old.bin", b"cache");
    let rule = fixture.rule("DetectFile1=%LocalAppData%\\Missing\nDetectFile2=%LocalAppData%\\Example\\detect.ini\nFileKey1=%LocalAppData%\\Example\\Cache|*");
    assert_eq!(fixture.scan(&[rule]).files.len(), 1);
}

#[test]
fn overlapping_rules_count_and_delete_each_file_only_once() {
    let fixture = Fixture::new();
    fixture.old("Example/Cache/old.bin", b"cache");
    let first = fixture.cache_rule();
    let mut second = first.clone();
    second.id = 1;
    let report = fixture.scan(&[first, second]);
    assert_eq!(report.files.len(), 1);
    assert_eq!(report.bytes(), 5);
    assert_eq!(fixture.clean(&report).deleted, 1);
}

#[test]
fn cleanup_never_deletes_files_created_after_the_preview() {
    let fixture = Fixture::new();
    let original = fixture.old("Example/Cache/original.bin", b"old");
    let report = fixture.scan(&[fixture.cache_rule()]);
    let new = fixture.old("Example/Cache/new.bin", b"new");
    assert_eq!(fixture.clean(&report).deleted, 1);
    assert!(!original.exists());
    assert!(new.exists());
}

#[test]
fn changed_or_replaced_files_are_kept_after_preview() {
    let fixture = Fixture::new();
    let changed = fixture.old("Example/Cache/changed.bin", b"old");
    let replaced = fixture.old("Example/Cache/replaced.bin", b"old");
    let report = fixture.scan(&[fixture.cache_rule()]);
    fs::write(&changed, b"new and longer").unwrap();
    let backup = fixture.root.join("original.bin");
    fs::rename(&replaced, &backup).unwrap();
    fixture.old("Example/Cache/replaced.bin", b"old");
    assert_eq!(fixture.clean(&report).deleted, 0);
    assert!(changed.exists() && replaced.exists() && backup.exists());
}

#[test]
fn hard_links_are_skipped_both_before_and_after_scanning() {
    let fixture = Fixture::new();
    let first = fixture.old("Example/Cache/first.bin", b"keep");
    let second = fixture.old("Example/Cache/second.bin", b"keep");
    fs::hard_link(&first, fixture.root.join("first-link.bin")).unwrap();
    let report = fixture.scan(&[fixture.cache_rule()]);
    assert_eq!(report.files.len(), 1);
    fs::hard_link(&second, fixture.root.join("second-link.bin")).unwrap();
    assert_eq!(fixture.clean(&report).deleted, 0);
    assert!(first.exists() && second.exists());
}

#[test]
fn user_excluded_files_and_application_data_are_kept() {
    let mut fixture = Fixture::new();
    let keep = fixture.old("Example/Cache/keep.bin", b"keep");
    let log = fixture.old("Example/Cache/Roomy/history.log", b"audit");
    fixture.paths.protect(log.parent().unwrap());
    let report = fixture.scan(&[fixture.cache_rule()]);
    assert_eq!(report.files.len(), 1);
    let excluded = HashSet::from([key(keep.to_str().unwrap())]);
    let result = clean(
        &report,
        &fixture.paths,
        &excluded,
        &Control::new(),
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(result.deleted, 0);
    assert!(keep.exists() && log.exists());
}

#[test]
fn cancelled_incomplete_and_expired_reports_cannot_delete() {
    let fixture = Fixture::new();
    let file = fixture.old("Example/Cache/keep.bin", b"keep");
    let control = Control::new();
    control.stop();
    let report = scan(&[fixture.cache_rule()], &fixture.paths, WEEK, &control).unwrap();
    assert!(!report.complete);
    assert!(
        clean(
            &report,
            &fixture.paths,
            &HashSet::new(),
            &Control::new(),
            &mut Vec::new()
        )
        .is_err()
    );
    let mut report = fixture.scan(&[fixture.cache_rule()]);
    let result = clean(
        &report,
        &fixture.paths,
        &HashSet::new(),
        &control,
        &mut Vec::new(),
    )
    .unwrap();
    assert!(result.cancelled);
    assert_eq!(result.deleted, 0);
    report.created = SystemTime::now() - SCAN_LIFETIME * 2;
    assert!(
        clean(
            &report,
            &fixture.paths,
            &HashSet::new(),
            &Control::new(),
            &mut Vec::new()
        )
        .is_err()
    );
    assert!(file.exists());
}

#[test]
fn removeself_only_prunes_empty_previewed_cache_directories() {
    let fixture = Fixture::new();
    fixture.old("Example/Cache/Nested/old.bin", b"old");
    let rule = fixture.rule(r"FileKey1=%LocalAppData%\Example\Cache|*|REMOVESELF");
    let report = fixture.scan(&[rule]);
    let result = fixture.clean(&report);
    assert_eq!(result.deleted, 1);
    assert_eq!(result.directories, 2);
    assert!(!fixture.local.join("Example").join("Cache").exists());
    assert!(
        !fixture
            .paths
            .allow_directory_removal(fixture.local.to_str().unwrap())
    );
}

#[test]
// Windows-only fixture: restoring the attribute is what lets the fixture's
// recursive cleanup delete the file again.
#[allow(clippy::permissions_set_readonly_false)]
fn readonly_files_are_never_forced_to_be_writable() {
    let fixture = Fixture::new();
    let file = fixture.old("Example/Cache/readonly.bin", b"keep");
    let mut permissions = fs::metadata(&file).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&file, permissions.clone()).unwrap();
    assert!(fixture.scan(&[fixture.cache_rule()]).files.is_empty());
    assert!(file.exists());
    permissions.set_readonly(false);
    fs::set_permissions(&file, permissions).unwrap();
}

#[test]
fn a_junction_inserted_after_scanning_cannot_redirect_cleanup() {
    let fixture = Fixture::new();
    fixture.old("Example/Cache/keep.bin", b"original");
    let report = fixture.scan(&[fixture.cache_rule()]);
    let cache = fixture.local.join("Example").join("Cache");
    let backup = fixture.local.join("Example").join("OriginalCache");
    fs::rename(&cache, &backup).unwrap();
    let outside = fixture.root.join("Outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep.bin"), b"important").unwrap();
    let output = std::process::Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(&cache)
        .arg(&outside)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fixture.clean(&report).deleted, 0);
    assert_eq!(fs::read(outside.join("keep.bin")).unwrap(), b"important");
    assert!(backup.join("keep.bin").exists());
    fs::remove_dir(&cache).unwrap();
}

#[test]
fn recent_files_cannot_be_enabled_by_setting_a_zero_age() {
    let fixture = Fixture::new();
    assert!(
        scan(
            &[fixture.cache_rule()],
            &fixture.paths,
            Duration::ZERO,
            &Control::new()
        )
        .is_err()
    );
}

#[test]
fn no_file_is_deleted_when_the_log_cannot_be_created() {
    struct FailedLog;
    impl Write for FailedLog {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::other("fixture write failure"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let fixture = Fixture::new();
    let keep = fixture.old("Example/Cache/keep.bin", b"keep");
    let report = fixture.scan(&[fixture.cache_rule()]);
    assert!(
        clean(
            &report,
            &fixture.paths,
            &HashSet::new(),
            &Control::new(),
            &mut FailedLog
        )
        .is_err()
    );
    assert!(keep.exists());
}

#[test]
fn byte_formatting_uses_binary_units_without_fake_precision() {
    assert_eq!(format_bytes(0), "0 B");
    assert_eq!(format_bytes(1024), "1.0 KiB");
    assert_eq!(format_bytes(1024 * 1024), "1.0 MiB");
}
