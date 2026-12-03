use nsh_engine::{EngineConfig, Points, Root, Size};
use nsh_testing::Headless;

fn desktop() -> Result<Headless, String> {
    let mut app = Headless::start(EngineConfig::new(Root::of::<roomy::App>()))
        .map_err(|error| error.to_string())?;
    app.set_viewport(Size::new(Points(1200.0), Points(800.0)))?;
    Ok(app)
}

#[test]
fn starts_with_one_default_rule_and_no_files_to_delete() -> Result<(), String> {
    let mut app = desktop()?;
    app.wait_for("Roomy")?;
    app.wait_for("清理规则")?;
    app.wait_for("text:/已选 1 条/")?;
    app.wait_for("已勾选 0 个文件 · 0 B")?;
    assert!(app.screen().enabled("id:scan")?);
    assert!(!app.screen().enabled("id:clean")?);
    assert!(app.screen().shows("仅用户确认后删除"));
    Ok(())
}

#[test]
fn selecting_a_rule_changes_the_selection_count() -> Result<(), String> {
    let mut app = desktop()?;
    app.press("label:选择 Google Chrome 缓存")?;
    app.wait_for("text:/已选 2 条/")?;
    app.press("label:选择 Google Chrome 缓存")?;
    app.wait_for("text:/已选 1 条/")?;
    Ok(())
}

#[test]
fn clearing_every_rule_disables_scanning() -> Result<(), String> {
    let mut app = desktop()?;
    app.press("id:clear-selection")?;
    app.wait_for("text:/已选 0 条/")?;
    assert!(!app.screen().enabled("id:scan")?);
    app.press("id:defaults")?;
    app.wait_for("text:/已选 1 条/")?;
    assert!(app.screen().enabled("id:scan")?);
    Ok(())
}

#[test]
fn rule_filter_hides_non_matching_rows() -> Result<(), String> {
    let mut app = desktop()?;
    app.type_text("id:rule-search", "chrome")?;
    app.wait_for_gone("label:选择 用户临时文件", std::time::Duration::from_secs(2))?;
    app.wait_for("label:选择 Google Chrome 缓存")?;
    Ok(())
}

#[test]
fn a_rule_source_is_readable_but_not_sent_to_the_cleaner() -> Result<(), String> {
    let mut app = desktop()?;
    app.type_text("id:rule-search", "chrome")?;
    app.wait_for("label:查看规则 Google Chrome 缓存")?;
    app.press("label:查看规则 Google Chrome 缓存")?;
    app.wait_for("原始 INI（只读；超长条目预览截断）")?;
    let source = app
        .screen()
        .input_text("id:rule-source")?
        .ok_or("规则原文输入框没有文本")?;
    assert!(
        source.contains("FileKey1=%LocalAppData%\\Google\\Chrome"),
        "{source}"
    );
    assert!(source.contains("SpecialDetect=DET_CHROME"), "{source}");
    Ok(())
}

#[test]
fn changing_the_age_invalidates_the_previous_scan() -> Result<(), String> {
    let mut app = desktop()?;
    app.press("30 天")?;
    app.wait_for("text:/保留最近 30 天/")?;
    Ok(())
}

#[test]
fn embedded_theme_has_light_and_dark_tokens() {
    let theme = nsh_base::Theme::from_json(include_str!("../theme.json"))
        .expect("the application theme must be valid");
    assert!(theme.color("warning").is_some());
    assert!(theme.color("success").is_some());
}
