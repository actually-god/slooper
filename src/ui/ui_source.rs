#![cfg(test)]
//! v2750: the text that source-audit pins scan. Code moved out of `ui.rs`
//! leaves a marker comment; [`ui_src`] puts it back there, so a pin on
//! `ui.rs` still covers it, "must not contain" checks included.
//!
//! To move another `impl App` renderer: leave its marker in `ui.rs` and add
//! its file to [`MOVED`]. Line numbers past a marker are not those of `ui.rs`.

use std::sync::OnceLock;

/// Marker line in `ui.rs`, and the file that now holds the code.
const MOVED: &[(&str, &str)] = &[
    ("    // Moved to src/ui/auto_inner.rs: fn auto_inner\n", include_str!("auto_inner.rs")),
    ("    // Moved to src/ui/drum_grid.rs: fn drum_grid\n", include_str!("drum_grid.rs")),
    ("    // Moved to src/ui/sample_edit_window.rs: fn sample_edit_window\n", include_str!("sample_edit_window.rs")),
    ("    // Moved to src/ui/roll_body.rs: fn roll_body\n", include_str!("roll_body.rs")),
];

/// The methods inside a moved file's one `impl App` block, as they read in `ui.rs`.
fn methods(file: &str) -> String {
    let (_, rest) = file.split_once("\nimpl App {").expect("one `impl App` block");
    let (body, tail) = rest.split_once("\n}\n").expect("the block closes at column 0");
    assert_eq!(tail, "", "code after the `impl App` block would escape the source pins");
    // `body` starts with the newline, so the block's first line is renamed too.
    format!("{body}\n").replace("\n    pub(super) fn ", "\n    fn ")[1..].to_string()
}

/// `ui.rs` with the moved renderers back in their old places.
pub(crate) fn ui_src() -> &'static str {
    static SRC: OnceLock<String> = OnceLock::new();
    SRC.get_or_init(|| {
        let mut src = include_str!("../ui.rs").to_string();
        for &(mark, file) in MOVED {
            assert_eq!(src.matches(mark).count(), 1, "marker in ui.rs: {mark:?}");
            src = src.replace(mark, &methods(file));
        }
        src
    })
}

#[test]
fn v2750_source_pins_still_see_the_roll_body() {
    let prod = &ui_src()[..ui_src().find("\nmod tests").expect("tests module")];
    let at = |needle: &str| {
        assert_eq!(prod.matches(needle).count(), 1, "{needle:?}");
        prod.find(needle).unwrap()
    };
    // Same neighbours as before the move, so region scans keep their ends.
    let order = [
        at("\n    fn quantize_roll_notes("),
        at("\n    fn roll_body("),
        at("ComboBox::from_id_salt(\"roll_track_pick\")"),
        at("const VEL_PAD: f32 ="),
        at("\n    fn update_piano_roll_asset("),
    ];
    assert!(order.is_sorted(), "{order:?}");
    assert!(!include_str!("../ui.rs").contains(concat!("\n    fn roll", "_body(")), "one home");
}

#[test]
fn v2760_source_pins_still_see_the_sample_editor() {
    let prod = &ui_src()[..ui_src().find("\nmod tests").expect("tests module")];
    let at = |needle: &str| {
        assert_eq!(prod.matches(needle).count(), 1, "{needle:?}");
        prod.find(needle).unwrap()
    };
    // Same neighbours as before the move, so region scans keep their ends.
    let order = [
        at("\n    fn se_duration_captions("),
        at("\n    fn sample_edit_window("),
        at("audition = sample_header_tools::audition_button("),
        at("self.request_env_apply_all(&key, &aname, n_env_targets);"),
        at("\n    pub(crate) fn se_commit("),
    ];
    assert!(order.is_sorted(), "{order:?}");
    assert!(!include_str!("../ui.rs").contains(concat!("\n    fn sample_edit", "_window(")), "one home");
}

#[test]
fn v2770_source_pins_still_see_auto_inner() {
    let prod = &ui_src()[..ui_src().find("\nmod tests").expect("tests module")];
    let at = |needle: &str| {
        assert_eq!(prod.matches(needle).count(), 1, "{needle:?}");
        prod.find(needle).unwrap()
    };
    // Same neighbours as before the move, so region scans keep their ends.
    let order = [
        at("\n    fn auto_scrolled("),
        at("\n    fn auto_inner("),
        at("const AUTO_HINT: &str ="),
        at("\n    fn auto_commit("),
    ];
    assert!(order.is_sorted(), "{order:?}");
    assert!(!include_str!("../ui.rs").contains(concat!("\n    fn auto", "_inner(")), "one home");
}
