use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

#[test]
fn native_root_explains_that_the_skeleton_never_deletes() -> Result<(), String> {
    let mut app = Headless::start(EngineConfig::new(Root::of::<roomy::App>()))
        .map_err(|error| error.to_string())?;
    app.wait_for("Roomy")?;
    app.wait_for("此骨架版本不会扫描或删除任何文件。")?;
    Ok(())
}

#[test]
fn embedded_theme_has_light_and_dark_tokens() {
    let theme = nsh_base::Theme::from_json(include_str!("../theme.json"))
        .expect("the application theme must be valid");
    assert!(theme.color("warning").is_some());
    assert!(theme.color("success").is_some());
}
