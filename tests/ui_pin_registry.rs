#[test]
fn v1150_ui_pin_modules_stay_out_of_ui_rs() {
    let ui = include_str!("../src/ui.rs");
    assert!(
        !ui.lines().any(|line| {
            line.trim_start()
                .strip_prefix("mod v")
                .is_some_and(|name| name.starts_with(|ch: char| ch.is_ascii_digit())
                    && name.trim_end().ends_with(';'))
        }),
        "register versioned UI pin modules in src/ui/pins.rs, not src/ui.rs"
    );
}
