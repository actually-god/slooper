//! MIDI message parsing and display formatting for slooper.
//!
//! The realtime audio thread hands us already-split raw messages (JACK's
//! `jack_midi_event_get` handles running status internally), so each message
//! parsed here is self-contained.

/// A parsed, owned MIDI message.
#[derive(Clone, Debug, PartialEq)]
pub enum MidiMsg {
    NoteOn {
        channel: u8,
        note: u8,
        velocity: u8,
    },
    NoteOff {
        channel: u8,
        note: u8,
        velocity: u8,
    },
    PolyPressure {
        channel: u8,
        note: u8,
        pressure: u8,
    },
    ControlChange {
        channel: u8,
        number: u8,
        value: u8,
    },
    ProgramChange {
        channel: u8,
        program: u8,
    },
    ChannelPressure {
        channel: u8,
        pressure: u8,
    },
    PitchBend {
        channel: u8,
        value: i16,
    },
    SystemRealtime(u8),
    /// SysEx / system common — kept as raw bytes.
    SystemCommon {
        data: Vec<u8>,
    },
}

impl MidiMsg {
    /// Parse a single raw MIDI message. Returns `None` for malformed input.
    pub fn parse(bytes: &[u8]) -> Option<MidiMsg> {
        let b0 = *bytes.first()?;

        // Real-time messages are single bytes (0xF8..=0xFF).
        if b0 >= 0xF8 {
            return Some(MidiMsg::SystemRealtime(b0));
        }
        // SysEx start/end and other system common.
        if b0 == 0xF0 || b0 == 0xF7 {
            return Some(MidiMsg::SystemCommon {
                data: bytes.to_vec(),
            });
        }

        let channel = b0 & 0x0F;
        let kind = b0 >> 4;
        let b1 = *bytes.get(1)?;
        let b2 = bytes.get(2).copied().unwrap_or(0);

        match kind {
            0x8 => Some(MidiMsg::NoteOff {
                channel,
                note: b1,
                velocity: b2,
            }),
            0x9 if b2 == 0 => Some(MidiMsg::NoteOff {
                channel,
                note: b1,
                velocity: 0,
            }),
            0x9 => Some(MidiMsg::NoteOn {
                channel,
                note: b1,
                velocity: b2,
            }),
            0xA => Some(MidiMsg::PolyPressure {
                channel,
                note: b1,
                pressure: b2,
            }),
            0xB => Some(MidiMsg::ControlChange {
                channel,
                number: b1,
                value: b2,
            }),
            0xC => Some(MidiMsg::ProgramChange {
                channel,
                program: b1,
            }),
            0xD => Some(MidiMsg::ChannelPressure {
                channel,
                pressure: b1,
            }),
            // Raw 14-bit value (LSB | MSB<<7), re-centered so 0 = no bend.
            0xE => Some(MidiMsg::PitchBend {
                channel,
                value: (((b2 as i16) << 7) | (b1 as i16)) - 8192,
            }),
            _ => None, // status bytes 0x0..=0x7 are invalid without running status
        }
    }

    /// Short type name for display ("NOTE ON", "CC", ...).
    pub fn type_name(&self) -> &'static str {
        match self {
            MidiMsg::NoteOn { .. } => "NOTE ON",
            MidiMsg::NoteOff { .. } => "NOTE OFF",
            MidiMsg::PolyPressure { .. } => "POLY PRES",
            MidiMsg::ControlChange { .. } => "CC",
            MidiMsg::ProgramChange { .. } => "PC",
            MidiMsg::ChannelPressure { .. } => "CH PRESS",
            MidiMsg::PitchBend { .. } => "PITCH BEND",
            MidiMsg::SystemRealtime(_) => "REALTIME",
            MidiMsg::SystemCommon { .. } => "SYSEX",
        }
    }

    /// Human-readable one-line description (channel, data, values).
    pub fn describe(&self) -> String {
        match self {
            MidiMsg::NoteOn {
                channel,
                note,
                velocity,
            } => format!(
                "ch {:02}  note {} ({})  vel {}",
                channel + 1,
                note_name(*note),
                note,
                velocity
            ),
            MidiMsg::NoteOff {
                channel,
                note,
                velocity,
            } => format!(
                "ch {:02}  note {} ({})  vel {}",
                channel + 1,
                note_name(*note),
                note,
                velocity
            ),
            MidiMsg::PolyPressure {
                channel,
                note,
                pressure,
            } => format!(
                "ch {:02}  note {} ({})  press {}",
                channel + 1,
                note_name(*note),
                note,
                pressure
            ),
            MidiMsg::ControlChange {
                channel,
                number,
                value,
            } => format!(
                "ch {:02}  CC {} ({})  val {}",
                channel + 1,
                number,
                cc_name(*number),
                value
            ),
            MidiMsg::ProgramChange { channel, program } => {
                format!("ch {:02}  program {} (bank-relative)", channel + 1, program)
            }
            MidiMsg::ChannelPressure { channel, pressure } => {
                format!("ch {:02}  press {}", channel + 1, pressure)
            }
            MidiMsg::PitchBend { channel, value } => {
                format!("ch {:02}  bend {} (center 0)", channel + 1, value)
            }
            MidiMsg::SystemRealtime(code) => format!("real-time status 0x{:02X}", code),
            MidiMsg::SystemCommon { data } => format!("sys common / sysex, {} bytes", data.len()),
        }
    }
}

/// Standard note name for a physical key, routed through the single label
/// home (edo-2, card t_cdca60c1): the name follows the LIVE tuning — at
/// 12-EDO byte-identical to the historical naming (`v166_12edo_all_anchors_
/// identical` in tune.rs), in other EDOs anchor keys keep their standard
/// name and intermediates render relative `<name>±cents` labels. Callers
/// that need pure 12-EDO naming use [`crate::tune::std_name`].
#[inline]
pub fn note_name(note: u8) -> String {
    crate::tune::label_text_live(note)
}

/// Standard names for the most common CC numbers; "GENERIC" otherwise.
pub(crate) fn cc_name(number: u8) -> &'static str {
    const TABLE: [(u8, &str); 47] = [
        (0, "BANK SEL MSB"),
        (1, "MODULATION"),
        (2, "BREATH"),
        (3, "FOOT CTRL"),
        (4, "PORTAMENTO TIME"),
        (5, "DATA ENTRY"),
        (6, "VOLUME"),
        (7, "BALANCE"),
        (8, "PAN"),
        (9, "EXPRESSION"),
        (10, "EFFECTS 1"),
        (11, "EFFECTS 2"),
        (16, "BANK SEL LSB"),
        (17, "MOD FINE TUNE"),
        (20, "NRPN HI"),
        (21, "NRPN LO"),
        (32, "GENERIC SLIDER 1"),
        (64, "SUSTAIN"),
        (65, "PORTAMENTO ON/OFF"),
        (66, "TREMOLO"),
        (67, "VIBRATO DEPTH"),
        (68, "THICKNESS"),
        (69, "RELEASE TIME"),
        (70, "ATTACK"),
        (71, "BRIGHTNESS"),
        (72, "DECAY TIME"),
        (73, "VIBRATO RATE"),
        (74, "VIBRATO DEPTH 2"),
        (75, "RELEASE/ATTACK"),
        (79, "ARP RATE"),
        (84, "REGISTER UP"),
        (85, "REGISTER DN"),
        (91, "HOLD 2"),
        (92, "SOUND VAR"),
        (93, "HARMONIC CONTENT"),
        (94, "ADDITIVE TIMBRE"),
        (95, "NOISE LEVEL"),
        (96, "EFFECTS SPACE"),
        (97, "ECHO TIME"),
        (98, "FEEDBACK"),
        (99, "REVERB DEPTH"),
        (100, "TREMOLO RATE"),
        (120, "ALL SOUND OFF"),
        (123, "ALL NOTES OFF"),
        (124, "RESET CONTROLLERS"),
        (125, "MONO ON"),
        (126, "POLY ON"),
    ];
    TABLE
        .iter()
        .find(|(n, _)| *n == number)
        .map(|(_, s)| *s)
        .unwrap_or(
            if number < 32 || (40..=64).contains(&number) || (91..=120).contains(&number) {
                "GENERIC"
            } else {
                "RESERVED"
            },
        )
}

/// Space-separated uppercase hex, e.g. `90 3C 64`.
pub fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{:02X}", b))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A bindable MIDI trigger: message type + channel + first data byte.
///
/// Only the three most useful live-controller triggers are bindable:
/// NOTE ON (note number), CC (controller number) and PC (program). The second
/// data byte (velocity / CC value) is deliberately ignored so a pedal or knob
/// fires regardless of its exact position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MidiBind {
    /// 0 = NOTE ON, 1 = CC, 2 = PC.
    pub ty: u8,
    pub ch: u8,
    pub d1: u8,
}

impl MidiBind {
    pub const TYPE_NAMES: [&'static str; 3] = ["NOTE", "CC", "PC"];

    /// Extract a binding from a parsed message, if the type is bindable.
    pub fn from_msg(m: &MidiMsg) -> Option<MidiBind> {
        match m {
            MidiMsg::NoteOn { channel, note, .. } => Some(MidiBind {
                ty: 0,
                ch: *channel,
                d1: *note,
            }),
            MidiMsg::ControlChange {
                channel, number, ..
            } => Some(MidiBind {
                ty: 1,
                ch: *channel,
                d1: *number,
            }),
            MidiMsg::ProgramChange { channel, program } => Some(MidiBind {
                ty: 2,
                ch: *channel,
                d1: *program,
            }),
            _ => None,
        }
    }

    /// True when an incoming message would fire this binding.
    pub fn matches(&self, m: &MidiMsg) -> bool {
        MidiBind::from_msg(m) == Some(*self)
    }

    /// Short label for the settings UI, e.g. `CC 64 ch01`.
    pub fn label(&self) -> String {
        match self.ty {
            0 => format!(
                "NOTE {} ({}) ch{:02}",
                note_name(self.d1),
                self.d1,
                self.ch + 1
            ),
            1 => format!("CC {} ({}) ch{:02}", self.d1, cc_name(self.d1), self.ch + 1),
            _ => format!("PC {} ch{:02}", self.d1, self.ch + 1),
        }
    }

    /// True when two bindings sit on the same AXIS: message TYPE + CHANNEL.
    /// A continuous (knob) binding owns its whole axis — it deliberately
    /// does NOT bind the data byte, so a controller whose CC number changes
    /// mid-sweep still drives it, and the min/max wizard can learn "any
    /// 0..=127 value" without freezing on the first message it saw.
    pub fn same_axis(&self, o: &MidiBind) -> bool {
        self.ty == o.ty && self.ch == o.ch
    }

    /// Axis name for the knob learner: message TYPE + CHANNEL only. The
    /// data byte (CC number for normal knobs, velocity for notes) is the
    /// VALUE the learner reads — never part of the axis identity, so a
    /// controller that changes numbers mid-sweep still tracks.
    pub fn axis_label(&self) -> String {
        match self.ty {
            0 => format!("NOTE ch{:02}", self.ch + 1),
            1 => format!("CC ch{:02}", self.ch + 1),
            _ => format!("PC ch{:02}", self.ch + 1),
        }
    }
}

/// Rescale a raw controller value from a learned axis range onto 0..=127.
///
/// `lo`/`hi` are the raw values captured at the control's minimum and
/// maximum positions. A full-range knob (`0`, `127`) is the identity; a
/// knob that only ever sends, say, 9..=110 is stretched so 9 still means
/// "fully off" and 110 "fully on". A control wired backwards (min sends the
/// HIGHER number) scales inverted, which is exactly right — the axis still
/// reads low→high as the user moves the control.
pub fn scale_axis(raw: u8, lo: u8, hi: u8) -> u8 {
    if lo == hi {
        // Degenerate calibration (min == max): no usable span. Treat the
        // raw value as already being in program space.
        return raw;
    }
    let (lo, hi) = (i32::from(lo), i32::from(hi));
    let span = hi - lo; // negative when the axis is wired inverted
    let num = (i32::from(raw) - lo) * 127;
    // Integer round-to-nearest; works for either sign of span because
    // truncating division rounds toward zero.
    let q = (num + span / 2) / span;
    q.clamp(0, 127) as u8
}

/// A bindable *action* a MIDI trigger can fire. Mirrors the keyboard
/// shortcuts (selected-track actions) plus direct per-track actions and the
/// global transport controls.
///
/// The removed v0.1 actions (overdub, import, dependent mode, undo/redo) and
/// the v255 sweep's per-track knob trio (VolLoop/GainLoop/PanLoop — superseded
/// in v32 by the project MIDI BINDINGS window) are gone from the table; a
/// persisted config that still names one deserializes to
/// [`MidiAction::Reserved`] and the binding is dropped on load. DROPPED is
/// literal: the loaders filter Reserved explicitly, because `idx()` falls back
/// to 0 and pre-v255 a dead name silently RE-BINDING to slot 0 (RecSelected)
/// was a live bug — never let that pattern return.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum MidiAction {
    /// Record the *selected* track (capture starts now; the take becomes an
    /// asset placed at the playhead when recording stops).
    RecSelected,
    ClearSelected,
    /// Toggle the selected track's play/stop (its lane in the transport).
    PlaySelected,
    /// Open the export prompt (one track or the whole project).
    Export,
    /// Select track `i` (0-based).
    Select(usize),
    /// Direct per-track actions (independent of selection).
    RecLoop(usize),
    ClearLoop(usize),
    PlayLoop(usize),
    /// Toggle the metronome (click goes to the outputs only, never recorded).
    Metronome,
    /// Select the next track (wraps around).
    SelectNext,
    /// Select the previous track (wraps around).
    SelectPrev,
    /// Start the global transport (all *sounding* tracks play together).
    PlayAll,
    /// Stop the global transport (playhead holds its position).
    StopAll,
    // v255 (card t_56670810): the per-track knob trio VolLoop(i)/GainLoop(i)/
    // PanLoop(i) is GONE from the enum. v32 deleted their SETTINGS rows in
    // favor of the per-project MIDI BINDINGS window (v29 R7) but kept the
    // slots live for old configs; six versions later they were unreachable in
    // every UI (continuous actions get no key home; the BINDINGS window binds
    // the SAME values through its own `value_binds` table). A config that
    // still names one deserializes to Reserved and is dropped — re-bind once
    // in MIDI BINDINGS (track volume / gain / pan targets). Conversion to
    // value_binds was REJECTED on purpose: the two tables apply different
    // laws (raw u8 fader dB law vs automation amplitude law), so converting
    // would silently remap a working knob. History: this skill's
    // references/state-history.md + the v255 CHANGELOG entry.
    /// Toggle MIDI-pattern recording on track `i`: while armed, every
    /// incoming MIDI message that is NOT bound to an action is captured
    /// into a pattern; disarming bounces it to an asset + clip (like an
    /// audio take).
    MidiRec(usize),
    /// Set the MASTER volume from a continuous controller (0 = -inf dB,
    /// 127 = the top of the master slider's range). The one standard
    /// global knob every project wants (v32). Value-driven: fires on the
    /// message VALUE (CC / note velocity, 0..=127); a keyboard binding
    /// carries no value and never fires it. Since the v255 sweep retired
    /// the per-track knob trio this is the ONLY continuous action.
    VolMaster,
    /// v35 R3: jump the playhead to the START of the selected clips, else
    /// (no selection) the loop-region start while loop is on, else the
    /// project start. (Also the Home-key default.)
    GotoStart,
    /// v35 R3: jump the playhead to the END of the selected clips, else
    /// (no selection) the loop-region end while loop is on, else the
    /// project end. (Also the End-key default.)
    GotoEnd,
    /// v210 (card t_7f56fc97): split the selected clip(s) at the playhead.
    /// The bare `S` shipped hardcoded for ages — this slot makes it the
    /// default, so the key is rebindable (and honestly unbindable).
    SplitSelection,
    /// v210: duplicate the selection at the playhead (default Ctrl+D).
    DuplicateSelection,
    /// v210: merge the selected same-kind clips into one asset (default Ctrl+M).
    MergeSelection,
    /// v210: select every clip (default Ctrl+A).
    SelectAllClips,
    /// v210: remove the selected clips (default Delete; Backspace always).
    DeleteSelection,
    /// v210: copy the selection (default Ctrl+C).
    CopyClips,
    /// v210: cut the selection (default Ctrl+X).
    CutClips,
    /// v210: paste the clipboard at the playhead (default Ctrl+V).
    PasteClips,
    /// v210: open/close the command palette (default Ctrl+K).
    CommandPalette,
    /// v210: flip the grid ↔ full-page mix view (F9 stays fixed).
    ToggleMixPage,
    /// v210: toggle playhead looping.
    ToggleLoop,
    /// v210: toggle the snap-to-grid master switch.
    ToggleSnap,
    /// v363 (card t_07fb45bd): arrow-key nudge family — one slot per
    /// direction, default key = the matching arrow. Context-sensitive like
    /// every edit key: a focused piano roll nudges its selected notes
    /// (Left/Right = one snap step, Up/Down = one semitone), else the
    /// open automation canvas nudges its selected node (time / value),
    /// else Left/Right nudge the selected grid clips by one snap unit.
    /// Shift = the coarse step (bar / beat / octave / 10 %).
    NudgeLeft,
    /// v363: nudge later (see [`MidiAction::NudgeLeft`]).
    NudgeRight,
    /// v363: nudge up — roll pitch +1 semitone / automation value up.
    NudgeUp,
    /// v363: nudge down — roll pitch −1 semitone / automation value down.
    NudgeDown,
    /// v377 (card t_ab112cd0): step the project history back (default key
    /// Z; fires with Ctrl/Cmd held — docs/UNDO-DESIGN.md).
    Undo,
    /// v377: step the project history forward again (default key Y;
    /// Ctrl+Shift+<undo key> is the fixed alias).
    Redo,
    /// v2400 (card t_6190fb02): save the project (default Ctrl+S).
    SaveProject,
    /// v2400: save under a new name (default Ctrl+Shift+S).
    SaveProjectAs,
    /// v2400: open the asset rack's search box (default Ctrl+F).
    SearchRack,
    /// v2400: interface zoom, 10 % per step (default Ctrl+=; Ctrl++ too).
    ZoomIn,
    /// v2400: the other way (default Ctrl+-).
    ZoomOut,
    /// v2400: interface zoom back to 100 % (default Ctrl+0).
    ZoomReset,
    /// v3470 (card t_6aa33f89): play only the selected audio clip, from the
    /// playhead; again to stop (no default key).
    AuditionClip,
    /// v3580 (card t_1d2cbd0b): pick a `.slscript` file and run it on the open
    /// project; again to stop it (no default key).
    RunScript,
    /// Catch-all for action names this build no longer knows (see the enum
    /// doc); never bindable, never fired.
    #[serde(other)]
    Reserved,
}

impl MidiAction {
    /// Every bindable action, in UI order. `ALL[i]` is the action stored at
    /// index `i` of the binding table: selected-track globals, one `Select`
    /// per track, record/clear/play for each of the 16 tracks, the metronome
    /// and selection movers, the global transport (play all / stop all), the
    /// per-track MIDI-record family, then the master-volume knob and the
    /// go-to / edit-command families. (Pre-v255 the transport block was
    /// followed by per-track volume/gain/pan KNOB bindings — retired; see the
    /// v255 note below.)
    ///
    /// v0.2 reshaped this table when overdub/import/dependent/undo/redo were
    /// removed; the old positional tables (widths 25 / 137 / 138 / 140 / 152
    /// and the later widths 104 / 108 / 110 / 116 / 117) are remapped on load by
    /// [`migrate_shortcuts`] below; any other width (e.g. the first
    /// release's 9-slot table) is unrecognized and the caller starts from
    /// the defaults. New actions must be APPENDED.
    /// v255 (card t_56670810): the bindings sweep REMOVED the per-track
    /// knob trio (VolLoop/GainLoop occupied old slots 73..=104 interleaved,
    /// PanLoop 105..=120), shrinking the table 152 → 104. This is the ONE
    /// documented exception to the append-only law, legal only because the
    /// drop is a contiguous dead region plus a width migration
    /// (`migrate_shortcuts` widths 152/140/138/137 → drop 73..=120, shift
    /// ≥121 by −48). The append law holds for everything still in the table:
    /// new actions APPEND at the end; nothing in 0..104 ever moves again.
    pub const ALL: [MidiAction; 118] = {
        // const-friendly construction: the layout is fully arithmetic.
        let mut a = [MidiAction::Reserved; 118];
        a[0] = MidiAction::RecSelected;
        a[1] = MidiAction::ClearSelected;
        a[2] = MidiAction::PlaySelected;
        a[3] = MidiAction::Export;
        let mut i = 0usize;
        while i < 16 {
            a[4 + i] = MidiAction::Select(i);
            a[20 + i * 3] = MidiAction::RecLoop(i);
            a[21 + i * 3] = MidiAction::ClearLoop(i);
            a[22 + i * 3] = MidiAction::PlayLoop(i);
            // v255: MIDI-rec moved 121..136 → 73..88 (knob region retired).
            a[73 + i] = MidiAction::MidiRec(i);
            i += 1;
        }
        a[68] = MidiAction::Metronome;
        a[69] = MidiAction::SelectNext;
        a[70] = MidiAction::SelectPrev;
        a[71] = MidiAction::PlayAll;
        a[72] = MidiAction::StopAll;
        // v255 relocated tail (old 137..151 → 89..103; see migrate_shortcuts).
        a[89] = MidiAction::VolMaster;
        a[90] = MidiAction::GotoStart;
        a[91] = MidiAction::GotoEnd;
        // v210 edit-command family (old 140..151 → 92..103).
        a[92] = MidiAction::SplitSelection;
        a[93] = MidiAction::DuplicateSelection;
        a[94] = MidiAction::MergeSelection;
        a[95] = MidiAction::SelectAllClips;
        a[96] = MidiAction::DeleteSelection;
        a[97] = MidiAction::CopyClips;
        a[98] = MidiAction::CutClips;
        a[99] = MidiAction::PasteClips;
        a[100] = MidiAction::CommandPalette;
        a[101] = MidiAction::ToggleMixPage;
        a[102] = MidiAction::ToggleLoop;
        a[103] = MidiAction::ToggleSnap;
        // v363 (card t_07fb45bd): the nudge quartet APPENDS (position law).
        a[104] = MidiAction::NudgeLeft;
        a[105] = MidiAction::NudgeRight;
        a[106] = MidiAction::NudgeUp;
        a[107] = MidiAction::NudgeDown;
        // v377 (card t_ab112cd0): the history pair APPENDS after the v363 nudge quartet.
        a[108] = MidiAction::Undo;
        a[109] = MidiAction::Redo;
        // v2400 (card t_6190fb02): save, rack search and interface zoom.
        a[110] = MidiAction::SaveProject;
        a[111] = MidiAction::SaveProjectAs;
        a[112] = MidiAction::SearchRack;
        a[113] = MidiAction::ZoomIn;
        a[114] = MidiAction::ZoomOut;
        a[115] = MidiAction::ZoomReset;
        a[116] = MidiAction::AuditionClip; // v3470
        a[117] = MidiAction::RunScript; // v3580
        a
    };

    /// Position of `a` in [`MidiAction::ALL`] (binding-table index).
    pub fn idx(a: MidiAction) -> usize {
        Self::ALL.iter().position(|x| *x == a).unwrap_or(0)
    }

    /// [`Self::label`] for the status line: a named track reads by name.
    /// The settings table keeps [`Self::label`] and its numbers.
    pub fn status_label(self, arr: &crate::arrange::Arrangement) -> String {
        let track = |i: usize| arr.track_label(i, crate::arrange::LabelForm::Phrase("track "));
        match self {
            MidiAction::Select(i) => format!("select {}", track(i)),
            MidiAction::RecLoop(i) => format!("{}: record", track(i)),
            MidiAction::ClearLoop(i) => format!("{}: clear", track(i)),
            MidiAction::PlayLoop(i) => format!("{}: play / stop", track(i)),
            MidiAction::MidiRec(i) => format!("{}: MIDI record", track(i)),
            other => other.label(),
        }
    }

    /// Short label for the settings UI.
    pub fn label(self) -> String {
        match self {
            MidiAction::RecSelected => "record (selected)".into(),
            MidiAction::ClearSelected => "clear (selected)".into(),
            MidiAction::PlaySelected => "play / stop (selected)".into(),
            MidiAction::Export => "export".into(),
            MidiAction::Select(i) => format!("select track {}", i + 1),
            MidiAction::RecLoop(i) => format!("track {}: record", i + 1),
            MidiAction::ClearLoop(i) => format!("track {}: clear", i + 1),
            MidiAction::PlayLoop(i) => format!("track {}: play / stop", i + 1),
            MidiAction::Metronome => "metronome on / off".into(),
            MidiAction::SelectNext => "select next track".into(),
            MidiAction::SelectPrev => "select previous track".into(),
            MidiAction::PlayAll => "play all".into(),
            MidiAction::StopAll => "stop all".into(),
            MidiAction::MidiRec(i) => format!("track {}: MIDI record", i + 1),
            MidiAction::VolMaster => "master volume (knob)".into(),
            MidiAction::GotoStart => "go to start (selection/loop/project)".into(),
            MidiAction::GotoEnd => "go to end (selection/loop/project)".into(),
            MidiAction::SplitSelection => "split clips at playhead".into(),
            MidiAction::DuplicateSelection => "duplicate selection".into(),
            MidiAction::MergeSelection => "merge selection".into(),
            MidiAction::SelectAllClips => "select all clips".into(),
            MidiAction::DeleteSelection => "delete selected clips".into(),
            MidiAction::CopyClips => "copy selection".into(),
            MidiAction::CutClips => "cut selection".into(),
            MidiAction::PasteClips => "paste at playhead".into(),
            MidiAction::CommandPalette => "command palette".into(),
            MidiAction::ToggleMixPage => "mixer layout flip".into(),
            MidiAction::ToggleLoop => "loop on / off".into(),
            MidiAction::ToggleSnap => "snap on / off".into(),
            MidiAction::NudgeLeft => "nudge selection earlier / left".into(),
            MidiAction::NudgeRight => "nudge selection later / right".into(),
            MidiAction::NudgeUp => "nudge selection up (pitch / value)".into(),
            MidiAction::NudgeDown => "nudge selection down (pitch / value)".into(),
            MidiAction::Undo => "undo".into(),
            MidiAction::Redo => "redo".into(),
            MidiAction::SaveProject => "save project".into(),
            MidiAction::SaveProjectAs => "save project as".into(),
            MidiAction::SearchRack => "search the asset rack".into(),
            MidiAction::ZoomIn => "interface zoom in".into(),
            MidiAction::ZoomOut => "interface zoom out".into(),
            MidiAction::ZoomReset => "interface zoom 100%".into(),
            MidiAction::AuditionClip => "audition clip from playhead".into(),
            MidiAction::RunScript => "run script file".into(),
            MidiAction::Reserved => String::new(),
        }
    }

    /// True for value-driven actions (knobs): they fire with the message's
    /// second data byte and keyboard bindings can never fire them (a key
    /// press carries no value). Since v255 the per-track knob trio is gone —
    /// the master-volume knob is the ONLY continuous action.
    pub fn is_continuous(self) -> bool {
        matches!(self, MidiAction::VolMaster)
    }
}

/// Number of bindable actions — `MidiAction::ALL.len()`.
pub const N_ACTIONS: usize = MidiAction::ALL.len();

/// The v255 shrink map: slot `i` of a pre-v255 (width 137..=152) positional
/// table → slot in the 104-slot table, or `None` if `i` was one of the
/// retired per-track knob slots (73..=120: VolLoop/GainLoop interleaved,
/// then PanLoop). Below 73 nothing moves (the AC "live bindings' slots
/// unchanged" law); ≥121 shifts by −48.
pub(crate) fn drop_shift_slot(i: usize) -> Option<usize> {
    if i < 73 {
        Some(i)
    } else if i < 121 {
        None
    } else {
        Some(i - 48)
    }
}

/// Remap one persisted `midi_axis` calibration slot (positional, like the
/// shortcut table) onto the v255 layout. The persisted table carries no
/// width of its own — the era comes from the sibling `shortcuts` table
/// width, which every save writes from the same generation: widths
/// 137/138/140/152 are the pre-v255 layouts (remap: knob-slot calibrations
/// drop, the tail shifts −48); anything else (104 = current, or an
/// untrusted width) passes through unchanged.
pub fn migrate_axis_slot(slot: usize, shortcuts_len: usize) -> Option<usize> {
    match shortcuts_len {
        137 | 138 | 140 | 152 => drop_shift_slot(slot),
        _ => Some(slot),
    }
}

/// Remap a persisted keyboard-shortcut table onto the v255 action layout.
///
/// The table is positional, so a config from an older build arrives with the
/// old layout. v255 (card t_56670810) RETIRED the per-track knob trio, so
/// every known legacy width now maps through [`drop_shift_slot`]: slots below
/// 73 (the entire live transport/record/select region — identity, nothing
/// shifts) and the tail shifted by −48; the 48 retired knob slots simply
/// disappear (their keys could never fire anyway — continuous actions are
/// keyless).
/// Width **152** is the v210..v254 layout, **140** the v35..v209 layout,
/// **137** (v32) and **138** (v34) map forward the same way. Widths
/// **104** (v255..v362), **108** (v363..v376), **110** (v377..v2399),
/// **116** (v2400..v3469) and **117** (v3470..v3579) are prefixes of the current table (identical slots,
/// the new tail starts unbound). Width **25**
/// (early v0.0.x, the 1-4-loop era) predates the knob region entirely — its
/// few globals all live below 73, so its remap table is unchanged. Any other
/// width cannot be trusted — the caller starts from the new defaults
/// instead.
///
/// Returns exactly `N_ACTIONS` entries.
pub fn migrate_shortcuts<T: Clone>(old: &[Option<T>]) -> Vec<Option<T>> {
    let mut out = vec![None; N_ACTIONS];
    match old.len() {
        n if n == N_ACTIONS => return old.to_vec(),
        // The widths since v255, each a prefix of the current table: later
        // actions only append, and the loader gives their slots the default
        // keys. WITHOUT this arm those tables hit the unknown-width default
        // and every user key silently reset.
        104 | 108 | 110 | 116 | 117 => out[..old.len()].clone_from_slice(old),
        137 | 138 | 140 | 152 => {
            // The only difference between these widths is how far the tail
            // reaches; below the knob region every slot is the SAME action
            // across all of them, and the v255 law ("live slots unchanged")
            // demands the tail keep byte-identity on its NEW slot.
            for (i, k) in old.iter().enumerate() {
                if let Some(ni) = drop_shift_slot(i) {
                    out[ni] = k.clone();
                }
            }
        }
        25 => {
            for (o, n) in [(0, 4), (1, 5), (2, 6), (3, 7), (4, 0), (6, 1), (7, 2)] {
                out[n] = old[o].clone();
            }
            for i in 0..4 {
                out[20 + i * 3] = old[8 + i * 4].clone(); // record
                out[21 + i * 3] = old[10 + i * 4].clone(); // clear
                out[22 + i * 3] = old[11 + i * 4].clone(); // play
            }
        }
        _ => return vec![None; N_ACTIONS], // unknown layout: caller applies defaults
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_on_off() {
        let m = MidiMsg::parse(&[0x90, 60, 100]).unwrap();
        assert_eq!(
            m,
            MidiMsg::NoteOn {
                channel: 0,
                note: 60,
                velocity: 100
            }
        );
        // Note-on with velocity 0 is a note-off.
        let m = MidiMsg::parse(&[0x93, 64, 0]).unwrap();
        assert_eq!(
            m,
            MidiMsg::NoteOff {
                channel: 3,
                note: 64,
                velocity: 0
            }
        );
    }

    #[test]
    fn cc_and_pc() {
        let m = MidiMsg::parse(&[0xB2, 7, 128]).unwrap();
        assert_eq!(
            m,
            MidiMsg::ControlChange {
                channel: 2,
                number: 7,
                value: 128
            }
        );
        let m = MidiMsg::parse(&[0xC4, 11]).unwrap();
        assert_eq!(
            m,
            MidiMsg::ProgramChange {
                channel: 4,
                program: 11
            }
        );
    }

    #[test]
    fn pitch_bend_14bit() {
        // Centered: raw 0x2000 -> 0.
        let m = MidiMsg::parse(&[0xE0, 0x00, 0x40]).unwrap();
        assert_eq!(
            m,
            MidiMsg::PitchBend {
                channel: 0,
                value: 0
            }
        );
        // Max positive: raw 0x7FFF -> +8191.
        let m = MidiMsg::parse(&[0xE0, 0x7F, 0x7F]).unwrap();
        assert_eq!(
            m,
            MidiMsg::PitchBend {
                channel: 0,
                value: 8191
            }
        );
        // One below center: raw 0x1FFF -> -1.
        let m = MidiMsg::parse(&[0xE0, 0xFF, 0x3F]).unwrap();
        assert_eq!(
            m,
            MidiMsg::PitchBend {
                channel: 0,
                value: -1
            }
        );
        // Min: raw 0x0000 -> -8192.
        let m = MidiMsg::parse(&[0xE0, 0x00, 0x00]).unwrap();
        assert_eq!(
            m,
            MidiMsg::PitchBend {
                channel: 0,
                value: -8192
            }
        );
    }

    #[test]
    fn system() {
        assert_eq!(MidiMsg::parse(&[0xF8]), Some(MidiMsg::SystemRealtime(0xF8)));
        let m = MidiMsg::parse(&[0xF0, 0x7F, 0x09, 0x01, 0xF7]).unwrap();
        assert!(matches!(m, MidiMsg::SystemCommon { .. }));
    }

    // ---- v166 (card t_cdca60c1): echoes follow the label home ----

    #[test]
    fn v166_note_name_delegates_home() {
        // Single-home contract (edo-2): midi.rs keeps NO name table —
        // note_name is a thin delegate to the label home in tune.rs.
        let src = include_str!("midi.rs");
        let i = src.find("pub fn note_name").expect("fn present");
        let j = i + src[i..].find("pub fn cc_name").expect("next fn");
        assert!(src[i..j].contains("tune::label_text_live"), "must delegate");
        // Sabotage polarity: re-forking the table in THIS file turns the
        // count RED (concat! split keeps the pin's own text away from
        // the assembled needle — source-pin doctrine).
        let table = concat!("\"C\", \"C#\"", ", \"D\", \"D#\"");
        assert!(
            !src.contains(table),
            "the note-name table has exactly one home: tune.rs"
        );
    }

    #[test]
    fn v166_midi_echo_follows_tuning() {
        // The MIDI monitor's one-line description is a labeled surface:
        // it names the key through the live builder, identical at N=12.
        let back = crate::tune::get();
        let m = MidiMsg::NoteOn {
            channel: 0,
            note: 61,
            velocity: 99,
        };
        crate::tune::set(12, 60);
        assert_eq!(m.describe(), "ch 01  note C#4 (61)  vel 99");
        crate::tune::set(24, 60);
        assert_eq!(m.describe(), "ch 01  note C4+50c (61)  vel 99");
        crate::tune::set(back.0, back.1);
    }

    #[test]
    fn scale_axis_full_range_is_identity() {
        for v in 0..=127u8 {
            assert_eq!(scale_axis(v, 0, 127), v);
        }
    }

    #[test]
    fn scale_axis_stretches_partial_travel() {
        // A slider wired 9..=110 still spans the program's whole range.
        assert_eq!(scale_axis(9, 9, 110), 0);
        assert_eq!(scale_axis(110, 9, 110), 127);
        let mid = scale_axis(60, 9, 110);
        assert!((mid as i16 - 64).abs() <= 1, "midpoint got {mid}");
        // Out-of-travel values clamp, they never wrap or go negative.
        assert_eq!(scale_axis(0, 9, 110), 0);
        assert_eq!(scale_axis(127, 9, 110), 127);
    }

    #[test]
    fn scale_axis_handles_inverted_wiring() {
        // Min position sending the HIGHER number just inverts the axis.
        assert_eq!(scale_axis(110, 110, 9), 0);
        assert_eq!(scale_axis(9, 110, 9), 127);
    }

    #[test]
    fn scale_axis_degenerate_passthrough() {
        assert_eq!(scale_axis(64, 42, 42), 64);
    }

    #[test]
    fn midi_bind() {
        // NOTE ON: note number binds, velocity is ignored.
        let note = MidiMsg::parse(&[0x90, 60, 100]).unwrap();
        let b = MidiBind::from_msg(&note).unwrap();
        assert_eq!(
            b,
            MidiBind {
                ty: 0,
                ch: 0,
                d1: 60
            }
        );
        assert!(b.matches(&note));
        assert!(b.matches(&MidiMsg::parse(&[0x90, 60, 3]).unwrap())); // same note, new vel
        assert!(!b.matches(&MidiMsg::parse(&[0x91, 60, 3]).unwrap())); // other channel
        assert!(!b.matches(&MidiMsg::parse(&[0x90, 61, 3]).unwrap())); // other note

        // CC: controller number binds, value is ignored (pedals/knobs).
        let cc = MidiMsg::parse(&[0xB1, 7, 128]).unwrap();
        let bcc = MidiBind::from_msg(&cc).unwrap();
        assert_eq!(
            bcc,
            MidiBind {
                ty: 1,
                ch: 1,
                d1: 7
            }
        );
        assert!(bcc.matches(&MidiMsg::parse(&[0xB1, 7, 0]).unwrap())); // any value
        assert!(!bcc.matches(&MidiMsg::parse(&[0xB2, 7, 0]).unwrap())); // other channel
        assert!(!bcc.matches(&note)); // different type

        // PC: program binds.
        let pc = MidiMsg::parse(&[0xC2, 11]).unwrap();
        let bpc = MidiBind::from_msg(&pc).unwrap();
        assert_eq!(
            bpc,
            MidiBind {
                ty: 2,
                ch: 2,
                d1: 11
            }
        );
        assert!(bpc.matches(&pc));

        // Non-bindable types.
        assert!(MidiBind::from_msg(&MidiMsg::parse(&[0xE0, 0x00, 0x40]).unwrap()).is_none());
        let off = MidiMsg::parse(&[0x80, 60, 0]).unwrap();
        assert!(MidiBind::from_msg(&off).is_none());

        // Labels carry the essentials for the settings UI.
        assert!(bcc.label().contains("CC 7"));
        assert!(bpc.label().contains("PC 11"));
    }

    /// v32: master volume is a global standard action — continuous (a knob
    /// owns its whole axis), bindable in SETTINGS, and every legacy
    /// shortcut-table width carries its binding forward on migration.
    #[test]
    fn v32_volmaster_appended_migrated_and_continuous() {
        // v255 (card t_56670810): the knob-region retirement shifted the
        // tail 137..151 -> 89..103 (drop_shift_slot); the LAW this pin
        // existed for — VolMaster continuous + SETTINGS-bindable, every old
        // width migrates its binding, current width trusted — is unchanged,
        // only the slot NUMBER moved with the documented v255 shrink.
        assert_eq!(MidiAction::ALL.len(), crate::ui::N_ACTIONS);
        assert_eq!(MidiAction::idx(MidiAction::VolMaster), 89);
        assert!(MidiAction::VolMaster.is_continuous());
        assert_eq!(MidiAction::VolMaster.label(), "master volume (knob)");
        // Positions preserved: the old last row and the first row moved
        // nowhere (the MIDI-rec block sits at 73..88 post-shrink).
        assert_eq!(MidiAction::ALL[0], MidiAction::RecSelected);
        assert_eq!(MidiAction::ALL[88], MidiAction::MidiRec(15));
        // A pre-v32 137-slot table keeps every live binding; the knob's own
        // slot starts unbound (the 137-width era never stored a key there);
        // a current-length table passes through trusted.
        let old: Vec<Option<egui::Key>> = (0..137)
            .map(|i| if i == 5 { Some(egui::Key::R) } else { None })
            .collect();
        let m = migrate_shortcuts(&old);
        assert_eq!(m.len(), N_ACTIONS);
        assert_eq!(m[5], Some(egui::Key::R));
        assert_eq!(m[89], None);
        let mut cur = m.clone();
        cur[89] = Some(egui::Key::Z);
        assert_eq!(migrate_shortcuts(&cur)[89], Some(egui::Key::Z));
    }

    /// v210 (card t_7f56fc97): widening N_ACTIONS 140 -> 152 must NOT
    /// re-expose width-140 tables (every config written v35..v209) to the
    /// dead pre-v0.2 remap arm. Since v35, width 140 was TRUSTED as the
    /// current layout; the identity copy onto the first 140 slots preserves
    /// that de-facto law, and the 12 appended edit slots start unbound.
    /// This pin reddens if the width-140 arm ever regains a remap (the
    /// exact sabotage this widening had to defuse).
    #[test]
    fn v210_migrate_width140_shrinks_to_104() {
        let mut old: Vec<Option<egui::Key>> = vec![None; 140];
        old[0] = Some(egui::Key::R);
        old[4] = Some(egui::Key::Num1);
        old[71] = Some(egui::Key::Space);
        old[137] = Some(egui::Key::V); // a rebound VolMaster knob key
        old[138] = Some(egui::Key::Home);
        old[139] = Some(egui::Key::End);
        let m = migrate_shortcuts(&old);
        assert_eq!(m.len(), N_ACTIONS);
        assert_eq!(m.len(), 118);
        // v255 retarget of this pin: the width-140 trust law (no dead
        // remap; live region byte-identity) survives the shrink ON the new
        // slots — below 73 positions are UNCHANGED, the tail shifts −48.
        for (i, k) in [(0, egui::Key::R), (4, egui::Key::Num1), (71, egui::Key::Space), (89, egui::Key::V), (90, egui::Key::Home), (91, egui::Key::End)] {
            assert_eq!(m[i], Some(k), "slot {i} survived the v255 shrink unchanged");
        }
        // A DEAD-REMAP sabotage signature (v210 law kept): the old remap
        // arm would drop slot 71's Space (it mapped from old slot 89).
        assert_eq!(&m[..73], &old[..73], "the live region maps 1:1, no remap");
        assert_eq!(&m[73..92], &old[121..140], "the tail keeps byte-identity on its shifted slots");
        assert!(m[92..].iter().all(|k| k.is_none()), "edit slots start unbound (140-era had none)");
    }

    /// v210: every other legacy width still lands on the CURRENT table —
    /// 137 (v32) and 138 (v34) map through the v255 drop/shift (identical
    /// below the retired knob region), the current width passes through,
    /// and an unknown width yields the all-None "apply defaults" table of
    /// the NEW length (never a stale one).
    #[test]
    fn v210_migrate_all_widths_land_on_current() {
        let w137: Vec<Option<egui::Key>> = (0..137)
            .map(|i| if i == 3 { Some(egui::Key::E) } else { None })
            .collect();
        let m = migrate_shortcuts(&w137);
        assert_eq!(m.len(), 118);
        assert_eq!(m[3], Some(egui::Key::E));
        let w138: Vec<Option<egui::Key>> = (0..138)
            .map(|i| if i == 71 { Some(egui::Key::Space) } else { None })
            .collect();
        let m = migrate_shortcuts(&w138);
        assert_eq!(m.len(), 118);
        assert_eq!(m[71], Some(egui::Key::Space));
        assert!(m[89..].iter().all(|k| k.is_none()));
        let cur = migrate_shortcuts(&[Some(egui::Key::T); N_ACTIONS]);
        assert!(cur.iter().all(|k| *k == Some(egui::Key::T)), "current width trusted");
        // v377: a v363-era (108-wide) table keeps EVERY key and the new pair
        // starts empty for the loader to default.
        let mut w108: Vec<Option<egui::Key>> = vec![None; 108];
        w108[0] = Some(egui::Key::Q);
        w108[104] = Some(egui::Key::ArrowLeft);
        w108[107] = Some(egui::Key::ArrowDown);
        let m = migrate_shortcuts(&w108);
        assert_eq!(m.len(), 118);
        assert_eq!(m[0], Some(egui::Key::Q));
        assert_eq!(m[104], Some(egui::Key::ArrowLeft));
        assert_eq!(m[107], Some(egui::Key::ArrowDown));
        assert!(m[108..].iter().all(|k| k.is_none()), "the pair starts unbound");
        let junk = migrate_shortcuts(&[Some(egui::Key::R); 141]);
        assert_eq!(junk.len(), 118, "unknown width defaults at the NEW width");
        assert!(junk.iter().all(|k| k.is_none()));
    }

    // ═════════ v255 (card t_56670810): the bindings-sweep shrink ═════════

    /// AC3-table half: the retired knob trio is GONE from the table — the
    /// 104 slots hold exactly the live families in declared order, and the
    /// master-volume knob is the ONLY continuous action left.
    #[test]
    fn v255_knob_slots_retired_from_table() {
        assert_eq!(MidiAction::ALL.len(), 118);
        // Spot positions across every relocated block.
        assert_eq!(MidiAction::ALL[72], MidiAction::StopAll);
        assert_eq!(MidiAction::ALL[73], MidiAction::MidiRec(0));
        assert_eq!(MidiAction::ALL[88], MidiAction::MidiRec(15));
        assert_eq!(MidiAction::ALL[89], MidiAction::VolMaster);
        assert_eq!(MidiAction::ALL[90], MidiAction::GotoStart);
        assert_eq!(MidiAction::ALL[91], MidiAction::GotoEnd);
        assert_eq!(MidiAction::ALL[92], MidiAction::SplitSelection);
        assert_eq!(MidiAction::ALL[100], MidiAction::CommandPalette);
        assert_eq!(MidiAction::ALL[103], MidiAction::ToggleSnap);
        // No hole (Reserved) and exactly one continuous slot in the table.
        let cont: Vec<_> = MidiAction::ALL.iter().filter(|a| a.is_continuous()).collect();
        assert_eq!(cont, vec![&MidiAction::VolMaster], "only the master knob is continuous");
        assert!(!MidiAction::ALL.contains(&MidiAction::Reserved));
        // idx() has no fallback victim left: every non-Reserved variant is
        // IN the table, so the loaders' Reserved filter is the whole story.
        for a in MidiAction::ALL.iter() {
            assert_eq!(MidiAction::ALL[MidiAction::idx(*a)], *a);
            assert!(!a.label().is_empty(), "{a:?} needs a settings label");
        }
    }

    /// AC2 helper law: the drop/shift map on its documented domain — the
    /// live region below 73 never moves, the retired knob region vanishes,
    /// the tail shifts exactly −48.
    #[test]
    fn v255_drop_shift_slot_law() {
        for i in [0usize, 67, 68, 71, 72] {
            assert_eq!(drop_shift_slot(i), Some(i), "live slot {i} unchanged");
        }
        for i in [73usize, 104, 105, 120] {
            assert_eq!(drop_shift_slot(i), None, "retired knob slot {i} dropped");
        }
        for (old, new) in [(121usize, 73usize), (136, 88), (137, 89), (139, 91), (151, 103)] {
            assert_eq!(drop_shift_slot(old), Some(new), "tail slot {old} -> {new}");
        }
    }

    /// AC2: a full 152-wide (v210..v254) table migrates with LIVE KEYS
    /// BYTE-IDENTICAL below 73, knob-region keys gone, and the tail landed
    /// on its shifted slots — the whole table, not just probe points.
    #[test]
    fn v255_migrate_full_table_live_keys_unchanged() {
        let mut old: Vec<Option<egui::Key>> = vec![None; 152];
        old[0] = Some(egui::Key::R);
        old[71] = Some(egui::Key::Space);
        old[72] = Some(egui::Key::Q); // last live slot keeps its slot
        old[73] = Some(egui::Key::W); // retired knob keys vanish
        old[104] = Some(egui::Key::X);
        old[120] = Some(egui::Key::J);
        old[121] = Some(egui::Key::K); // first shifted tail slot
        old[137] = Some(egui::Key::V); // VolMaster's rebound key
        old[151] = Some(egui::Key::Z); // last
        let m = migrate_shortcuts(&old);
        assert_eq!(m.len(), 118);
        assert_eq!(&m[..73], &old[..73], "live region byte-identical");
        assert!(m[73..89].iter().all(|k| *k == Some(egui::Key::K) || k.is_none()));
        assert_eq!(m[73], Some(egui::Key::K), "old 121 lands on 73");
        assert!(m[74..89].iter().all(|k| k.is_none()), "74..89 have no 152-era source");
        assert_eq!(m[89], Some(egui::Key::V), "old 137 lands on 89");
        assert_eq!(m[103], Some(egui::Key::Z), "old 151 lands on 103");
        // The three retired keys survived nowhere: scan the whole table.
        for dead in [egui::Key::W, egui::Key::X, egui::Key::J] {
            assert!(!m.contains(&Some(dead)), "retired key {dead:?} must not survive");
        }
    }

    /// AC2: the era-detected midi_axis slot migration — old-era widths
    /// remap (knob calibrations drop, tail −48), the current (104) and any
    /// unknown width pass through untouched.
    #[test]
    fn v255_axis_slot_migration_era() {
        for era in [137usize, 138, 140, 152] {
            assert_eq!(migrate_axis_slot(137, era), Some(89), "VolMaster cal in era {era}");
            assert_eq!(migrate_axis_slot(121, era), Some(73));
            assert_eq!(migrate_axis_slot(73, era), None, "knob cal dropped in era {era}");
            assert_eq!(migrate_axis_slot(120, era), None);
            assert_eq!(migrate_axis_slot(5, era), Some(5));
        }
        assert_eq!(migrate_axis_slot(89, 104), Some(89), "current era is identity");
        assert_eq!(migrate_axis_slot(120, 104), Some(120), "current era NEVER re-shifts");
        assert_eq!(migrate_axis_slot(9, 0), Some(9), "unknown width: identity");
    }
}
