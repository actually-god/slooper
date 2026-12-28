//! v472 pins (card t_fb375b55) — `settings.reload_themes`. Pins drive the
//! REAL dispatcher (`rpc::dispatch`) like every MCP family.

use serde_json::{json, Value};

use crate::mcp::testkit::{call, is_error, structured};
use crate::ui::headless_app;

/// A sandboxed themes folder + the registry it must leave behind: the env
/// var and the published registry are PROCESS state (RUST_TEST_THREADS=1),
/// restored on drop so a later pin never sees this one's themes.
struct ThemeSandbox {
    dir: std::path::PathBuf,
    saved_env: Option<String>,
    saved_reg: Vec<crate::theme::Entry>,
}

impl ThemeSandbox {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("sp-v472-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let saved_env = std::env::var(crate::theme::THEMES_DIR_ENV).ok();
        std::env::set_var(crate::theme::THEMES_DIR_ENV, &dir);
        Self { dir, saved_env, saved_reg: crate::theme::registry() }
    }
    fn write(&self, id: &str, body: &str) {
        std::fs::write(self.dir.join(format!("{id}.theme.jsonc")), body).unwrap();
    }
}

impl Drop for ThemeSandbox {
    fn drop(&mut self) {
        match &self.saved_env {
            Some(v) => std::env::set_var(crate::theme::THEMES_DIR_ENV, v),
            None => std::env::remove_var(crate::theme::THEMES_DIR_ENV),
        }
        crate::theme::set_registry(std::mem::take(&mut self.saved_reg));
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const GOOD: &str = r##"{"slooper-theme":1,"name":"Fresh"}"##;

fn per_entry<'a>(r: &'a Value, id: &str) -> &'a Value {
    r["per_entry"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == json!(id))
        .unwrap_or_else(|| panic!("per_entry has {id}: {r}"))
}

fn has_choice(r: &Value, id: &str) -> bool {
    r["choices"].as_array().unwrap().contains(&json!(id))
}

#[test]
fn v472_reload_themes_registered_as_idempotent_write() {
    let d = crate::mcp::tools::table()
        .into_iter()
        .find(|d| d.name == "settings.reload_themes")
        .expect("settings.reload_themes registered");
    assert!(!d.read && !d.destructive && d.idempotent);
}

/// The authoring loop, headless: a theme written AFTER the registry was
/// published is refused by `settings.set ui_theme` until the reload tool
/// runs; afterwards it is a live choice and the set lands.
#[test]
fn v472_reload_themes_makes_new_file_selectable() {
    let sb = ThemeSandbox::new("sel");
    let mut app = headless_app("v472sel");
    crate::theme::rescan(&crate::theme::default_dir());
    sb.write("fresh", GOOD);

    let e = is_error(&mut app, "settings.set", json!({"name": "ui_theme", "value": "fresh"}));
    assert_eq!(e["error"], json!("out_of_range"), "not selectable before reload: {e}");
    assert_ne!(app.ui_theme, "fresh");

    let r = structured(&mut app, "settings.reload_themes", json!({}));
    assert!(has_choice(&r, "fresh"), "{r}");
    let row = per_entry(&r, "fresh");
    assert_eq!(row["valid"], json!(true), "{row}");
    assert_eq!(row["name"], json!("Fresh"));
    assert_eq!(r["found"].as_u64().unwrap(), r["per_entry"].as_array().unwrap().len() as u64);
    assert_eq!(
        r["found"].as_u64().unwrap(),
        r["valid"].as_u64().unwrap() + r["rejected"].as_u64().unwrap()
    );
    assert_eq!(r["rejected"], json!(0));
    assert_eq!(r["first_error"], Value::Null);
    assert_eq!(r["active"], json!(app.ui_theme), "reload never changes ui_theme");

    structured(&mut app, "settings.set", json!({"name": "ui_theme", "value": "fresh"}));
    assert_eq!(app.ui_theme, "fresh");
}

/// A rejected theme's reason is fetchable: structured diag with position,
/// the rendered D7 line, `first_error`, and the status echo equals the
/// GUI's own `theme::echo` — the two surfaces cannot drift.
#[test]
fn v472_reload_themes_explains_rejection() {
    let sb = ThemeSandbox::new("rej");
    let mut app = headless_app("v472rej");
    sb.write("good", GOOD);
    sb.write("broken", "{ this is not json");
    let r = structured(&mut app, "settings.reload_themes", json!({}));
    assert_eq!(r["rejected"], json!(1), "{r}");
    assert_eq!(per_entry(&r, "good")["valid"], json!(true));
    let bad = per_entry(&r, "broken");
    assert_eq!(bad["valid"], json!(false));
    let d = &bad["diags"][0];
    assert_eq!(d["severity"], json!("error"));
    assert!(d["line"].as_u64().unwrap() >= 1 && d["col"].as_u64().unwrap() >= 1, "{d}");
    assert!(!d["msg"].as_str().unwrap().is_empty());
    let rendered = d["rendered"].as_str().unwrap();
    assert!(rendered.starts_with("theme \"broken\": "), "{rendered}");
    assert!(rendered.contains("broken.theme.jsonc"), "{rendered}");
    assert_eq!(r["first_error"], json!(rendered));
    assert_eq!(r["status"], json!(app.status));
    assert_eq!(app.status, crate::theme::echo(&crate::theme::registry()));
    assert!(app.status.contains("1 rejected"), "{}", app.status);
    // Rejected themes stay selectable (design D5) — the choice list says so.
    assert!(has_choice(&r, "broken"));
}

#[test]
fn v986_reload_themes_preserves_diagnostics() {
    let sb = ThemeSandbox::new("v986-diags");
    let mut app = headless_app("v986diags");
    sb.write("warned", "{\n  \"slooper-theme\": 1,\n  \"mystery\": true\n}");
    sb.write("rejected", "{\n  \"slooper-theme\": 2\n}");
    let r = structured(&mut app, "settings.reload_themes", json!({}));
    assert_eq!(r["rejected"], json!(1));
    for (id, valid, severity, line, col, msg) in [
        ("warned", true, "warning", 3, 3, "unknown key \"mystery\""),
        ("rejected", false, "error", 2, 20, "needs slooper-theme ABI 2, this build supports 1"),
    ] {
        let row = per_entry(&r, id);
        assert_eq!(row["valid"], json!(valid));
        let file = sb.dir.join(format!("{id}.theme.jsonc"));
        let rendered = format!("theme \"{id}\": {}:{line}:{col}: {msg}", file.display());
        assert_eq!(row["diags"], json!([{ "severity": severity, "line": line, "col": col,
            "msg": msg, "rendered": rendered }]));
        if !valid {
            assert_eq!(r["first_error"], json!(rendered));
        }
    }
}

/// Removing a file then reloading drops it from the choices (a stale entry
/// would let `settings.set` pick a theme that no longer exists).
#[test]
fn v472_reload_themes_drops_deleted_file() {
    let sb = ThemeSandbox::new("del");
    let mut app = headless_app("v472del");
    sb.write("gone", GOOD);
    let r = structured(&mut app, "settings.reload_themes", json!({}));
    assert!(has_choice(&r, "gone"));
    std::fs::remove_file(sb.dir.join("gone.theme.jsonc")).unwrap();
    let r = structured(&mut app, "settings.reload_themes", json!({}));
    assert!(!has_choice(&r, "gone"), "{r}");
}

#[test]
fn v472_reload_themes_honours_read_only_latch() {
    let _sb = ThemeSandbox::new("latch");
    let mut app = headless_app("v472latch");
    app.mcp_read_only = true;
    let gen = crate::theme::generation();
    let r = call(&mut app, "settings.reload_themes", json!({}));
    assert_eq!(r["error"]["code"], -32003, "latch refuses the rescan");
    assert_eq!(crate::theme::generation(), gen, "nothing rescanned");
}
