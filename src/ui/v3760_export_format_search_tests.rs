//! v3760 (card t_d46cad38): the format dropdown of the export window has the
//! shared search box. The pins drive that window through `ui_root`, with the
//! app's own key handling.
use super::v3190_preset_load_search_pins::Rig;
use crate::audio_io::ExportFormat;

const WAV: &str = "WAV (PCM 16-bit)";
const FLAC: &str = "FLAC (lossless)";
const MP3: &str = "MP3 (via ffmpeg)";
const OGG: &str = "OGG Vorbis (via ffmpeg)";
const ALL: [&str; 5] = ["search", WAV, FLAC, MP3, OGG];
const NOTE: &str = "MP3 / OGG encoding needs ffmpeg on PATH.";

/// The export window, set to WAV.
fn export_rig(tag: &str) -> Rig {
    let mut rig = Rig::new(tag);
    rig.app.show_export = true;
    rig.settle();
    assert_eq!(format(&rig), "wav");
    rig
}

/// The chosen format, as its file extension.
fn format(rig: &Rig) -> &'static str {
    ExportFormat::ALL[rig.app.export_fmt].extension()
}

fn notes_ffmpeg(rig: &Rig) -> bool {
    rig.texts.iter().any(|(t, _)| t == NOTE)
}

#[test]
fn v3760_export_format_search_picks_the_original_format() {
    let mut rig = export_rig("v3760-pick");
    let status = rig.app.status.clone();
    let closed = rig.button(WAV);

    rig.click(WAV);
    assert_eq!(rig.listed(), ALL, "a click opens the search box above every format");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");

    // Typing narrows; neither that nor Enter applies a format. Escape cancels.
    rig.type_text("FFMPEG");
    assert_eq!(rig.listed(), ["FFMPEG", MP3, OGG]);
    rig.key(egui::Key::Enter, None);
    assert_eq!(rig.listed(), ["FFMPEG", MP3, OGG], "Enter picks nothing");
    rig.key(egui::Key::Escape, None);
    assert!(rig.list.is_empty(), "Escape closes the list: {:?}", rig.listed());
    assert!(rig.app.show_export, "and not the export window");
    assert!(!rig.ctx.text_edit_focused(), "and gives the keyboard back");
    assert_eq!((format(&rig), &rig.app.status), ("wav", &status), "nothing was applied");
    assert_eq!(rig.button(WAV), closed, "closed, it keeps its place and size");

    // The next opening starts clean. The second row found is the fourth format.
    rig.click(WAV);
    assert_eq!(rig.listed(), ALL, "no search left from the last time");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");
    rig.type_text("FFMPEG");
    assert!(!notes_ffmpeg(&rig), "WAV needs no ffmpeg");
    rig.click(OGG);
    assert!(rig.list.is_empty(), "a pick closes the list");
    assert_eq!(format(&rig), "ogg");
    assert!(notes_ffmpeg(&rig), "the note of this format shows");

    // Back to WAV, by name.
    rig.click(OGG);
    rig.type_text("WAV");
    assert_eq!(rig.listed(), ["WAV", WAV]);
    rig.click(WAV);
    assert_eq!(format(&rig), "wav");
    assert!(!notes_ffmpeg(&rig), "the note goes with its format");
    assert_eq!(rig.button(WAV).size(), closed.size(), "the closed size is the same again");
}

#[test]
fn v3760_a_found_format_names_the_exported_file() {
    let mut rig = export_rig("v3760-file");
    let dir = std::env::temp_dir().join(format!("v3760-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    rig.app.export_path = dir.join("mix").to_string_lossy().into_owned();
    rig.click(WAV);
    rig.type_text("QQ");
    assert_eq!(rig.listed(), ["QQ", "no matches"]);
    rig.key(egui::Key::Escape, None);
    assert_eq!(format(&rig), "wav");

    rig.click(WAV);
    rig.type_text("LOSSLESS");
    assert_eq!(rig.listed(), ["LOSSLESS", FLAC]);
    rig.click(FLAC);
    assert_eq!(format(&rig), "flac");
    assert!(!notes_ffmpeg(&rig), "FLAC needs no ffmpeg");
    rig.click("Export");
    assert!(!rig.app.show_export, "the export started");
    assert!(rig.app.status.contains("mix.flac"), "{}", rig.app.status);
    let _ = std::fs::remove_dir_all(&dir);
}
