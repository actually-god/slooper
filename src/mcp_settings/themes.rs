//! v472 (card t_fb375b55) — `settings.reload_themes`: the MCP twin of the
//! palette's "reload themes" command and Settings ▸ GUI's reload button.
//!
//! Before this tool an agent could set `ui_theme` but a theme file written
//! AFTER boot was never selectable (the `ui_theme` choices read the
//! already-published registry) and a rejected one was never explained (the
//! first-error status line is the only GUI surface). The tool rides the
//! SAME seam the GUI uses — `theme::rescan(default_dir())` publishes the
//! registry, `theme::echo` words the status line — so the two paths cannot
//! drift, and returns the structured per-entry diagnostics the status line
//! cannot hold. Observed-then-ack: the result is read back from the
//! published registry (`theme::registry()`), not from rescan's return.

use serde_json::{json, Value};

use crate::mcp::tools::{ToolDef, ToolResult};
use crate::theme::{self, Entry};
use crate::ui::App;

pub fn register(v: &mut Vec<ToolDef>) {
    v.push(ToolDef {
        name: "settings.reload_themes",
        description: "Rescan the themes folder (the 'reload themes' palette command's \
                      own seam) so a theme file written after boot becomes a valid \
                      `ui_theme` choice, and return the diagnostics: found / valid / \
                      rejected counts, the first rejection's error (null when none), \
                      the status-line echo, the live `choices`, and per_entry rows \
                      {id, name, file, valid, diags[{severity, line, col, msg, \
                      rendered}]} — a rejected theme's reason is fetched here, a \
                      valid theme's warnings too. Never changes `ui_theme`.",
        schema: json!({"type": "object", "properties": {}}),
        read: false,
        destructive: false,
        idempotent: true,
        execute: reload_themes,
    });
}

fn diag_row(e: &Entry, d: &theme::schema::Diag) -> Value {
    json!({
        "severity": match d.severity {
            theme::schema::Severity::Error => "error",
            theme::schema::Severity::Warning => "warning",
        },
        "line": d.line,
        "col": d.col,
        "msg": d.msg,
        "rendered": d.render(&e.id),
    })
}

fn reload_themes(app: &mut App, _args: &Value) -> ToolResult {
    let entries = theme::rescan(&theme::default_dir());
    app.status = theme::echo(&entries);
    // Observed-then-ack: what the registry now publishes.
    let seen = theme::registry();
    let valid = seen.iter().filter(|e| e.valid).count();
    let rejected = seen.len() - valid;
    let first_error = seen.iter().find(|e| !e.valid).and_then(|e| e.first_error());
    let per_entry: Vec<Value> = seen
        .iter()
        .map(|e| {
            json!({
                "id": e.id,
                "name": e.name,
                "file": e.file,
                "valid": e.valid,
                "diags": e.diags.iter().map(|d| diag_row(e, d)).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json!({
        "found": seen.len(),
        "valid": valid,
        "rejected": rejected,
        "first_error": first_error,
        "status": app.status,
        "choices": theme::choices(),
        "active": app.ui_theme,
        "per_entry": per_entry,
    }))
}
