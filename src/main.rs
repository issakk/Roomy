#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> impl std::process::Termination {
    use nsh_platform_windows as platform;

    let theme = nsh_base::Theme::from_json(include_str!("../theme.json"))
        .expect("the embedded Roomy theme is valid");
    let app_id = "io.github.issakk.roomy";
    platform::run_app(
        platform::AppSource::Rust(
            platform::Root::of::<roomy::App>()
                .tokens(theme.into_tokens())
                .app_id(app_id),
        ),
        platform::AppOptions {
            title: "Roomy".to_owned(),
            app_id: app_id.to_owned(),
            size: (1120, 760),
            ..Default::default()
        },
    )
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Roomy is a Windows application. Build and validate it in GitHub Actions.");
}
