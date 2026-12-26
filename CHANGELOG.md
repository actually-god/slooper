# Changelog

All notable changes to slooper are documented here, newest first.
Versions are the git tags (`v<X.Y.Z>`); builds live on
[the releases page](https://github.com/actually-god/slooper/releases).

## [Unreleased]

### Added

- **Every plugin in a VST3 suite.** A VST3 bundle that holds several plugins now
  lists each one under its own name, so all of LSP Plugins can be picked instead
  of only its first entry. Projects saved before this open the same plugin as
  they did.
- **Loading intro.** The wireframe sloop takes shape in the main window
  on your theme's window background while samples and scripts load. Click or
  press a key to skip the 3.7-second animation. If loading takes longer, the
  finished sloop stays on screen. The first launch always plays it in full;
  after that, **Settings ▸ GUI ▸ intro animation** switches it on (the
  default) or off.
- **Application icon.** A wireframe sloop on a transparent background replaces
  the plain slate square, with a simplified version at small sizes on Windows and
  in the Linux packages.
- **Mouse wheel in effect script editors.** A custom effect GUI or visualizer
  can read the wheel and `Ctrl` over its canvas (`gui_wheel`, `gui_use_wheel`);
  a wheel it uses no longer scrolls the editor window.
- **Bar 1 time section marker.** Every project shows the tempo and time
  signature at bar 1 on the ruler. Click it to edit the tempo, beats and beat
  value (1/2, 1/4, 1/8 or 1/16); it cannot be removed. The beat value sets the
  grid, metronome and count-in, and is saved with the project.
- **Asset rack search.** `Ctrl+F`, or the magnifier at the top of the rack,
  filters the rows by name or sub-folder as you type. Matches inside collapsed folders
  show, and `Esc` clears and closes the box.
- **Asset rack type filters.** Four ticks at the top of the rack (audio, MIDI,
  automation, project) hide that type of row, also while searching. Project covers
  the project assets section and the saved projects. All are on at startup.
- **Tool cursors.** Arranger Paint shows a brush, the piano roll's Paint notes
  a pencil and Velocity curve a crosshair with a curve, matching their toolbar
  icons, on Linux and Windows. `Esc` in the focused piano roll now turns off
  Paint notes and Velocity curve.
- **Track names.** Double-click a track's name in the arranger header, or pick
  **Rename…** in the track menu. Enter applies, Esc cancels, and an empty name
  brings back "Track N". Long names are cut short in the header (hover to read
  them in full), and Undo reverts a rename.
  Mixer column headers show the name too (an unnamed column still reads "Ch N").
- **The FM synth shows its operator routing.** A diagram above the output plots
  shows the modulator ratio, mod index, feedback and sub level as you move the
  sliders. A part set to zero is greyed out.
- **Track names in menus and dialogs.** "Move to track", the track templates
  window, the Export scope, the child-track removal question and new recordings'
  default names use a track's own name. A long name is cut in the menu and
  dialog; its "Move to track" submenu and the Export hover spell it out.
- **The additive synth shows its partial levels.** A bar chart above the output
  plots shows the level of each harmonic a new note starts with, following the
  partials, tilt, odd, morph and formant sliders.
- **The granular synth shows its grain window.** The sample is drawn above the
  output plots with one grain of C4 on it, following the grain size, spray,
  pitch, scan speed and window shape sliders.
- **tri_osc shows its oscillator mix.** One cycle of the main, detuned and
  sub oscillators is drawn above the output plots, following the waveform,
  sub and detune sliders.
- **Editor window titles show track names.** A renamed track keeps its name in
  the piano roll track picker, the synth, sampler, drum, FX chain, plugin and
  automation windows and the window lists. Long names are cut with `…`;
  unnamed tracks and Settings still show numbers.
- **The drum machine shows its hits.** A waveform and spectrum above the pad
  grid follow pad auditions and the pattern loop. Sample auditions play through
  the same preview output, so they show there too.
- **Quantize clips.** A new main-toolbar tool (right-click the toolbar to show
  it) snaps the start of every selected clip to the nearest snap grid line.
  Clip lengths stay as they are, and one Undo puts the clips back.
- **Paint tool in the arranger toolbar.** Turn on **Paint** (right-click the
  toolbar to show its icon), select an asset in the rack, and drag along a lane
  to place copies back to back, snapped to the grid. A click places one copy,
  occupied spots are skipped, one drag is one undo step, and Esc turns it off.
  While Paint is on, dragging with the right button deletes every clip the
  pointer crosses, as one undo step (the assets stay in the rack).
- **Shift delete in the arranger.** Hold Shift and right-click a clip to delete
  it, or right-drag to delete every clip you cross as one undo step. It works
  with Paint on or off and keeps the assets in the rack.
- **Shift paint in the arranger.** With a rack asset selected, hold Shift and
  drag along a lane to place copies without turning Paint on. This replaces
  Shift+click range selection of clips; Ctrl+click still selects several.

- **Track names in routing.** The Route list, the Route badge and its hover,
  the patch-cable chooser, and themed cable and track labels show a track's
  name. Long names are cut short where space is tight.
- **Sampler: per-recording envelope, with automatic click removal.** A
  recording that doesn't start or end at zero no longer clicks at the start
  or end of a note: slooper measures each recording's edges and fades over
  the shortest ramp that removes the step (at most 5 ms in, 10 ms out), so
  the attack stays intact. **Edit sample** gains an envelope section —
  attack, decay, sustain, release and curve per recording. A field you
  haven't set shows the automatic value marked "(auto)", and **auto**
  returns all five to automatic. **apply to all** copies the five values
  onto every other recording after a confirmation that lists them; sample
  edits are not covered by Ctrl+Z. (PRs #477, #478, #810, #813)

- **Analog theme: drag a patch cable to route.** With the bundled `analog`
  theme, press a track's jack plate (OUT or IN half) and drag to another
  track — its jack plate, strip or column body is the target — and a
  chooser opens at the drop point offering **Route** (audio) or
  **Sidechain** (the whole track, or each sidechain-capable effect on the
  target). Direction normalizes: the sender is the OUT side, the receiver
  the IN side, whichever way the cable is dragged. The normalled
  track→master route stays on the Route popup, themes without jack plates
  get no gesture, and every write rides the existing Route/SC toggles and
  their one status line. See docs/themes/analog.md § Patch cables.
  (PR #397)

- **The wheel goes to the window under the cursor.** Where windows
  overlap, the wheel acts on the topmost surface at the pointer — a synth
  window over the piano roll scrolls the synth while the roll stays put,
  and the roll's exposed part still scrolls the roll. The same rule guards
  the arrangement timeline (a floating window covering the pointer blocks
  its Ctrl/Shift+wheel gestures), and clicking a window's title hands the
  wheel over to it on the next frame. (PR #393)

- **The bundled analog theme's controls are now full replacement skins.**
  Faders, pan, mute/solo and REC draw as hardware — scale marks at unity,
  state readable by shape rather than color alone, knurled caps, lever
  switches, a REC bezel with lens and glow — and the master spectrum and
  meters gain a bezel, an LED-ladder mask and a phosphor trace, with the
  VU needle re-anchored clear of the dB labels. Every slider parameter row
  (stock FX editor, hosted plugin parameter windows, script `tr_slider`
  rows) shows a knob face under analog. Paint only: hit-tests, ranges,
  hover text and labels are untouched, and the built-in look is unchanged.
  See docs/themes/analog.md. (PRs #403, #419, #424, #427)

- **Theme skins paint into the host's own layer and take more inputs.**
  Skins clip to their rect ∩ the host clip and follow the host's z-order —
  a clipped strip no longer bleeds over the MASTER OUT header, and a
  floating window now covers a skin beneath it. Skin values bind `$hover`,
  `$active`, `$kind`, `$unity` and `$rect.x/.y/.w/.h` (a `sel($hover, …)`
  fill changes under the pointer), and `skins.<kind>.paint` adds up to 12
  primitives per skin; `"replace": true` suppresses the base rail/handle
  paint on faders, mute/solo and REC. Hit-testing and ranges are
  unchanged, and a theme without skins paints exactly as before. See
  docs/THEMING.md. (PRs #399, #404, #412)

- **Custom snap fractions in the grid header.** The snap and quantize
  combos end with a `1 / [N] save` row: type a denominator (1–1024) and
  press Enter to add the fraction to the saved list — shared by both
  combos, capped at 32, deduped and sorted — and the grid's snapping and
  nudges follow the pick, painting a custom 1/N grid tier of its own.
  Rejected input (empty, 0, non-numeric, outside 1–1024, or a fraction
  shorter than one sample) echoes "custom fraction rejected: …" and
  changes nothing. Picks persist across restarts and old configs load
  unchanged. (PRs #400, #406, #411)

- **Saved snap fractions can be deleted.** Every saved `1/N` row in the
  snap, quantize, piano-roll and automation selectors carries a ×; delete
  removes it from the one shared list and the config, and any selector
  still holding it falls back to its built-in, the status line naming each
  fallback. Built-in rows have no ×. (PR #417)

- **New MCP tool `settings.reload_themes`.** It rescans the themes folder like the "reload themes" command, so a theme file written after launch becomes a valid `ui_theme` choice, and it returns per-theme diagnostics (found / valid / rejected counts and each rejection's line, column and message). It never changes the active theme.

- **Playback through a look-ahead plugin now stays on the beat.** A track whose plugin chain reports latency reads its clips that many samples early, so it lines up with plain tracks while you listen, not just in exports. The live monitor input can't be read ahead and is unchanged; tracks that feed another track or a sidechain keep their old timing.

- **The mixer chain window shows the chain's total plugin latency.** A small "lat 100 smp (2.1 ms)" readout sits on the "Chain (top = first)" header row (hidden when no plugin reports latency, and it drops a bypassed slot's share as soon as you mute it), and the strip's FX chip hover carries the same line.
- **Exports and bounces through a look-ahead plugin now line up with the dry track.** slooper reads each hosted plugin's reported latency (VST2, VST3 and CLAP) and the offline renders (export, stems, selection, clip and preview bounces, instrument bounces) shift the plugin's output back by that amount, so a limiter or linear-phase EQ no longer lands late. The MCP `chain.list` now shows each slot's `latency_samples`. Live monitoring and playback are not compensated yet.

- **On Windows, the Routing Graph window now lists every device Windows reports.** Playback and capture endpoints (with channel counts) and MIDI inputs and outputs are listed in four groups, with "none reported" for an empty group. Wires between devices cannot be observed under WASAPI, so none are drawn, and the window says so. The list is read only while the window is open.
- **Track names in sidechain.** The mixer's SC badge, popup rows and hovers,
  and the effect editor's key readout show a track's custom name. Long names
  are cut short; hovers spell them out.

### Fixed

- **Quick clicks in the piano roll are heard.** A key or note clicked faster
  than one audio buffer could reach the instrument as nothing at all. A click
  now sounds for at least 100 ms.
- **Saving keeps what you changed in an open VST3 window.** Some plugins do not
  report every change to the host, for instance a cable added in Cardinal, so a
  project or track template saved with the window open kept the older patch. A
  save now asks each open VST3 window for its current state. If a plugin does
  not answer within 3 seconds, the save still completes and the status line
  names the plugin.
- **The full Cardinal CLAP no longer crashes slooper.** A CLAP plugin with more
  than one stereo input was handed empty buffers for the extra inputs, and
  Cardinal crashed on its first block. Every input a plugin declares now gets
  its full channel count, silent where slooper has nothing to feed. Cardinal
  itself stays silent until you load a patch.
- **Sound made in a VST3 plugin window is now heard.** Sample previews and
  on-screen keyboards inside the window play on the plugin's track or effect
  slot, also while the transport is stopped. The window now works on the
  instance you hear, so preset changes no longer reload the plugin on close.
- **Plugin notes survive a playhead jump.** Seeking releases the previous
  notes without silencing notes that start at the destination. Stop sends
  note-offs to VST2, VST3 and CLAP instruments so held notes don't get stuck.
- **Roll notes preview at their own velocity.** Placing, painting, clicking or
  dragging a note used to sound it at velocity 100 whatever its velocity, so a
  quiet note only sounded quiet in playback. Piano and sampler-map keys still
  play at 100.
- **VST3 plugins open faster.** Each open loaded the plugin a second time to
  read its name and type, and built a throwaway editor view; a plugin that has
  an editor is now asked only on its first open. The time the plugin spends
  creating itself is unchanged.
- **The pointer stays visible over plugin editors.** On Linux, an editor run
  through yabridge (seen with Analog Lab V) could leave the mouse pointer
  invisible. slooper now shows the arrow there. Cursor shapes a plugin sets
  itself are kept, and so is a pointer hidden while you drag a knob.
- **Previews of plugin instruments use the loaded sound.** Piano roll keys and
  pattern previews on a VST2, VST3 or CLAP track play through the track's own
  plugin, so they match the preset or patch loaded in its window. The first
  preview no longer stops to load a second copy of the plugin.
- **Removed VST3 plugins no longer stay in memory.** Every VST3 you removed or
  replaced was kept until slooper quit, some of them over 100 MB each. They are
  now closed in the background, and removing a slow VST2 effect no longer
  holds up the window.
- **The master spectrum readout stays while you hold the button.** The
  frequency and level readout vanished after about a second, or as soon as the
  pointer moved. It now follows the pointer until you let go.
- **Crash when the audio connection restarts (Linux).** slooper no longer aborts
  with `FATAL: exception not rethrown` when it closes its JACK client while an
  audio block is still running, for instance while a plugin is slow to answer.
- **Long pop-up menus scroll.** A menu or submenu taller than the window, such
  as **move to** with many folders, now stays on screen and gets a scrollbar.
- **The Parametric EQ spectrum no longer shows bright stripes or dark gaps.**
  Bars now leave a one-pixel gap instead of overlapping. On graphs wider
  than 720 px, bars that used to stay empty now read between neighbouring
  analyser bands.
- **The bar.beat position follows time sections.** After a section with its own
  tempo or time signature, the top-bar readout kept counting in the first
  section's grid and disagreed with the ruler. MCP `transport.get` and the
  `bar` seek of `transport.set` follow the sections too.
- **The FM synth's mod index now sets the modulation depth.** It used to be
  scaled down by pitch and sample rate, so the modulator was barely audible.
  **This changes how existing `fm` patches sound**, including the default
  (index 3): they are much brighter. Lower **mod index** to get closer to the
  old tone. The same patch now sounds the same at 44.1, 48 and 96 kHz.
- **The metronome keeps clicking when its spacing widens mid-play.** Lowering
  the tempo or choosing a longer beat value used to silence it until the
  playhead caught up.
- **A plugin that stalls the audio thread no longer drops the JACK
  connection.** A plugin call that holds audio for more than two seconds (seen
  with bridged plugins right after loading) was reported as "JACK server lost".
  slooper now keeps the connection, says once that the audio thread is blocked,
  and audio resumes when the plugin returns.
- **Moving a file in the rack keeps the "moved" status.** If the rack's
  background refresh was still running, it could replace that line with
  "rack updated".
- **Record arms every selected track.** With several tracks selected, the REC
  button on any of them (and the *record (selected)* MIDI binding) records all
  of them, each from its own ticked sources, and STOP ends them together. A
  selected track with no source ticked is skipped and named in the status
  line.
- **MIDI takes recorded on several tracks match.** Every track now starts and
  stops its take at the same playhead position, so one performance gives the
  same notes on each. Before, the positions drifted while the transport ran.
- **The FM synth's sub now sounds an octave below the note.** It used to add a
  buzzy tone at the note's own pitch, plus a DC offset. Projects that use
  **fm** with **sub** above 0 (the default is 0.2) will sound different.
- **Previews play through every selected track.** Piano keys, sampler-map keys,
  MIDI assets and the piano roll's preview now follow the whole track selection,
  including Ctrl+A and more than 12 tracks. Going back to one track no longer
  leaves previews on the old selection, and a sampler key no longer replaces the
  preview route you picked.
- **Piano roll previews play the selected track's instrument.** With one track
  selected, piano keys, new notes, the pattern preview and MIDI asset previews
  ignored it and played the bundled piano, or a track picked earlier. A pick in
  the roll's **preview:** list, including **default (piano)**, now holds until
  you select a track again.
- **Automation records on every armed track.** Arming write automation on one
  track no longer disarms the others, so one pass writes each track's own
  lanes from the controls you move on it. The same holds for
  `automation.record` over MCP.
- **Drum pads on the same step now sound together.** The drum machine used to
  play only the last pad of a step.
- **Parametric EQ controls no longer overlap.** Knob captions, graph labels and
  the pointer's frequency readout each keep their own space, and the window
  stops shrinking before controls would be cut off.
- **Parametric EQ controls stay put.** Changing a node's type, switching bands
  or changing values no longer shifts the buttons and knobs. A filter type
  without gain leaves its gain slot empty, marked "gain —".
- **Parametric EQ gain scale is even, labeled and zoomable.** Every gridline
  is labeled, the steps are equal and the analyser's right-hand scale reads in
  dBFS. **-** and **+** under the band name step the graph through ±6, ±12, ±30
  (the default), +30 to −60 and +30 to −120 dB, with the range shown between
  them; `Ctrl`/`Cmd` + wheel over the graph takes the same steps. Dragging a node sets the gain on the range in view. Zooming changes no
  setting and is not saved, and gains beyond the view draw on its edge.
- **Every effect with its sidechain on can pick its own sources.** The
  per-effect part of the mixer's **SC** popup and the cable chooser now lists
  ducked effects, Delay and Vocoder. An effect with its sidechain off is no
  longer listed; its saved picks are kept.
- **Live input is heard through every selected track.** With several tracks
  selected (Ctrl- or Shift-click), monitoring used to follow just one. Each
  selected track now passes the input through its own gain, effects and pan.
- **A MIDI keyboard plays every selected track.** With several tracks selected,
  live notes used to reach just one. Releases, pedals and the wheel follow a held
  key to the tracks it started on, so changing the selection leaves no hung notes.
- **Escape dismisses right-click menus and dialogs without moving the pointer.**
  One press dismisses one surface. The reserved F9 shortcut and an alternate
  mixer-layout binding also work while the piano roll has focus.

- **The velocity-curve status line now says when a selection limited the stroke.** With notes selected, a curve stroke sets only those notes; the line reads "velocity curve: 3 of 7 bar(s) under the stroke set · selected notes only — Ctrl+A or deselect for all" instead of a bare count.

- **Volume settings no longer shift down on the first launch of a
  hand-edited or tool-written config.** A config that did not explicitly
  say it came from the old pre-0.3 volume scale — e.g. one written by a
  script that only includes the keys it cares about — was treated as
  legacy, moved every master and track fader down about 0.9 dB, and
  rewritten at boot. Only files that explicitly carry the old-scale
  marker migrate now, still once and as before; partial files keep the
  volumes they were written with.

- **Patch cables no longer target tracks hidden by floating windows.** Dragging over a covering window no longer highlights the hidden track, and dropping there cancels without opening the routing chooser.

- **Letting go of Shift mid-stroke now pauses the piano-roll Paint and Sweep tools.** Previously, lifting Shift to steer around notes during a Shift+right-drag sweep deleted every note the pointer had crossed once Shift was pressed again, and a Shift+drag paint back-filled the whole gap. Now the stroke resumes from where the pointer is when Shift goes back down.

### Changed

- **Track names in messages.** Top-bar messages and hover tips that mention a
  renamed track now use its name. Long names are cut short. Unnamed tracks and
  the Settings window keep the numbers.
- **The whole track header is clickable.** Right-click any blank part of a
  track's header for its menu, or click it to select the track. This works in
  the arranger and on the mixer's columns.

- **Window menu from the whole header bar.** Right-click any blank part of a
  docked, tabbed or floating window's header to dock, tab or close it, not just
  the title. Dragging and double-click work from the same area; the header's
  own buttons behave as before.

- **Piano roll: its own icon toolbar.** **Paint notes** moved from the main
  toolbar to a new icon row in the piano roll, docked or floating.
  Right-click that row to show or hide its tools; the choice is saved apart
  from the main toolbar's. The roll's **quantize** text button is now the
  **Quantize notes** icon on that row.

- **Piano roll: velocity curve is a toolbar icon.** The **vel curve** switch
  moved from the roll's settings row to its icon row. Lit means curve mode, and
  your saved choice carries over. Hiding the icon returns the velocity lane to
  bars.

- **More room for controls in smaller windows.** Settings, the asset rack,
  built-in synth editors, and hosted plugin parameter windows use fewer
  header rows; the mixer, sample editor, MIDI Bindings, and MIDI Monitor
  scroll when their controls don't fit. Open Master Out and Drum Machine
  from the Windows menu, and use **Rescan Plugins** in Mixer Chain rather
  than the synth picker.

- **The synth, sampler and Drum Machine windows now have one scrollbar each.**
  The pad list, key map and step grid no longer scroll inside a second area:
  the window's thin scrollbar moves the whole body, docked or floating, and
  wide key maps and grids still scroll sideways.

- **The full test script now runs the live-audio slow-tier test.** `scripts/test-full.sh` gained an e2e slow-tier step, so the live-JACK routing test (`e2e_v186_rt_fanout_live_mix`) is no longer skipped by every gate. It runs when an audio server is up, and the step says plainly when it was skipped because none was.
- **Overdrive and Pitch Shifter use less CPU.** Overdrive runs about 20% faster and Pitch Shifter about 5% faster (measured per sample); their sound is bit-for-bit unchanged. Dead code and redundant `unsafe` blocks were also removed from the bundled effect scripts.
- **New clips follow the project's tempo-follow default.** Recorded takes,
  dropped files, drum steps and automation clips now start in the project's
  default mode (preserve time or preserve rhythm) instead of always preserve
  time. Copies and duplicates keep the mode of the clip they came from. With
  the default left on preserve time, nothing changes.

### Fixed

- **Setting the quantize or snap grid from MCP (or opening a project) now takes effect even when a custom 1/N fraction is picked.** `settings.set q_sub / snap_sub / auto_snap_sub` and project load used to be swallowed by the custom pick. A project now also remembers its custom quantize/snap fraction and brings it back on any machine.
- **Theme overlays now see the real parameter rows.** A theme reading the plugin-parameter rows got the wrong track, a row number instead of the row type, and a value of 0 every time. Each row now reports its owning track, whether it is a slider or a picker, and its current value.
- **Theme PNG images no longer vanish after one frame.** An `image` primitive or `chrome.src` picture in a user theme painted for a single frame and then disappeared (and the flat-fill fallback never kicked in). The theme now keeps each uploaded texture alive for as long as the theme is active.
- **The Analog theme's jack plates no longer show through windows dragged over the mixer.** With the Analog theme, a window floated over the mixer (or the master section or a parameters window) used to have the mixer's jack-plate sockets, meters and fader dressing painted on top of it. That dressing now sits in its own window's layer, so windows above it cover it and windows below it do not hide it.
- **Space, Home and End no longer act behind an open dialog, and Home / End work while the piano roll has focus.** The Save, Load, Load-options, Track templates, Export, Rename, New folder and Set value boxes and the drum "commit" notice now hold the keyboard like the confirm dialogs do, so a stray Space can't start playback behind them. Home and End used to do nothing while the piano roll was focused; they now move the playhead (Space stays the roll's preview key). A button reached with Tab no longer also starts playback when you press Space on it.
- **Analog parameter sliders fill their visible track from end to end.** Small nonzero values now show an accent instead of an empty rail, and maximum values fill the rail all the way to the right.
- **`settings.set n_tracks` accepts the full track range.** The MCP settings tools capped the track count at 16 (refusing 17–128 as out of range, and a track count above 16 set in the GUI listed with a maximum of 16), although the app allows up to 128 tracks. Both now use the same 1–128 range.
- **Right-click in the piano roll's velocity lane or ruler no longer deletes or menus the note hidden underneath.** Shift+RMB and the plain-RMB note menu now ignore both zones, matching the Shift+RMB sweep.
- **On Windows, a stalled MIDI callback can no longer overwrite a live MIDI event.** If a MIDI device's callback thread froze mid-event, was skipped, and woke up after the input queue had wrapped around, its stale message could replace a note you had just played, and the live note was never heard. The queue now lets only one side own each slot, so the late message is simply discarded.
- **Ctrl+Z / Ctrl+Y no longer die after a piano roll is collapsed or tabbed away.** A roll you had clicked in kept the keyboard even when it stopped being drawn, so undo, redo, Delete and Space did nothing until you clicked back into it. The roll now holds the keyboard only while it is on screen.
- **Delete and Backspace now work on three more selections.** With the
  pointer on the asset rack, the selected asset is removed from the project
  (it asks first if clips use it; the file on disk is never touched); on a
  sampler-map window the selected lane is dropped; on an FX-chain row that
  row is removed. Neither key acts while a text field has focus.
- **Alternative-tuning note names no longer flip at exact half-steps in 88-note-per-octave tuning.** With the root between A4 and C6 (MIDI 69-84), 16 keys were labelled as the upper note minus 50 cents instead of the lower note plus 50 cents. Every tuning, root and key now follows the same lower-note rule, checked against exact arithmetic.
- **A buggy MCP tool can no longer take the whole app down.** A panic inside a tool call is now caught and answered with a `-32000` error while the app and the MCP server keep running; before, the app's abort-on-panic safety net fired first and the whole DAW exited. A tool that panics part-way through a change can leave that one change half-applied, so re-read state after a `-32000`.
- **Ctrl+wheel over a docked panel no longer zooms the timeline behind it.** With the rack, bindings, MIDI monitor, mixer, drums, master, automation, effect chain or synth picker docked, Ctrl/Cmd+wheel over the panel used to zoom the arrangement timeline. It now leaves the timeline alone. Ctrl+Shift+wheel over the piano roll no longer pans the timeline either.
- **The playhead is no longer capped at the last bar.** It can be placed
  past the end of the content, and the transport keeps rolling until you
  stop it, whether the project is empty or not. The timeline grid grows
  with the playhead and the scroll. (PRs #490, #497, #513)
- **Hosted plugins now follow the project's tempo.** VST2, VST3 and CLAP
  plugins used to run at a fixed 120 BPM in 4/4 whatever the project said, so
  tempo-synced delays, LFOs and arpeggiators drifted off the beat. Slooper now
  tells every hosted plugin the tempo at the playhead (including tempo-map
  sections), the time signature, the bar position and whether the transport is
  playing — live, in instrument tracks, on the master chain, and in exports
  and bounces.
- **The master spectrum's bar (POINTS) view now fills the whole panel on 4K and ultrawide screens.** Above 3072 pt wide the bars stopped short and the right 20-44 % of the panel stayed empty; the bars now widen slightly instead so every one is painted. Panels up to 3072 pt are unchanged.
- **Non-12 EDO chords on VST2 / plain-MIDI plugins now sound every note in
  tune.** The EDO retune rides the channel pitch bend, which every note of a
  chord on one channel shared, so only the last note was exactly in tune.
  Notes whose retune differs now go onto their own MIDI channel with their
  own bend (MPE style); the note-off and any bend lane follow them. Single
  notes, mono lines and 12-EDO are unchanged, and an in-tune note after a
  bent one no longer inherits the old bend. A plugin that ignores MIDI
  channels plays the exact chord; one that routes by channel plays the
  rotated notes on other parts.
- **The MCP endpoint token now comes from the operating system's secure random generator.** It was derived from the clock, process id and an address, which left far fewer than 128 bits of real randomness. The token is still 32 lowercase hex characters, so nothing that reads it changes.

### Added

- **The Routing Graph window now draws every audio device and client on the server.** USB interfaces, system sinks and sources, MIDI bridges and apps appear as labelled nodes with their ports, in a dashed-outline group to the right of the slooper instances; a long list scrolls. MIDI ports follow the "MIDI wires" box. The empty and WASAPI messages are unchanged.
- **Five example automation scripts in `examples/scripts/`.** Mixer levels,
  song sections (bar positions), clip split/move/trim, an automation lane and
  per-track stem export, each a small `.slscript` with a header saying what it
  does, which `--var` inputs it takes and why it is deterministic. A test runs
  every file in the folder against a headless app and fails if one names a tool
  that does not exist.
- **`slooper --run-script <file|->` runs an automation script against the running app.**
  Start slooper with MCP ticked on in Settings > AUTOMATION, then run
  `slooper --run-script my.slscript` from a terminal (or pipe a script in with
  `-`). It prints a JSON-lines log and exits `0` on success, or `1`-`6` for a
  failed call, an invalid script, no running app, the read-only latch, a
  transport problem, or a failed check. Options: `--var name=value`,
  `--max-mode read|write|destructive`, `--log full|calls|none`, `--out <file>`
  (also writes the exit code to `<file>.exit`, handy on Windows), and
  `--dry-run [--live]` to preview the plan without changing anything.
- **Custom snap fractions in the piano roll and the automation manager.**
  The roll's snap dropdown and the automation manager's snap dropdown now
  list the same saved `1/N` fractions as the grid header, with the same
  `1 / [N] save` entry row. Save a fraction in any of them and it shows in
  all the others on the next open, without restarting. The roll's steps,
  paint and arrow-nudges follow the selected fraction; the automation
  manager snaps and nudges its curve nodes by its own pick. The metronome
  click subdivision keeps the six built-in rows.
- **Piano roll: Shift+drag paints a line of notes, Shift+right-drag sweep-deletes.**
  Hold **Shift** and drag with the left button to paint one note per snap step
  along the row you pressed on (FL paint-tool style; occupied steps are
  skipped, each new note sounds, one Ctrl+Z undoes the stroke). Hold Shift and
  drag with the **right** button to delete every note the pointer crosses —
  checked along the whole stroke, so fast flicks skip nothing — also one undo
  step. The cursor changes (pencil cell / not-allowed) the moment Shift is
  held, and the roll's hint line, hover text, note menu and the docs' Modifier
  cursors table all say so. Shift+click no longer range-selects: Ctrl/Cmd is
  the one select modifier in the roll.
- **Piano roll velocity lane: draw one curve, every bar snaps to it.** A new
  **vel curve** toggle in the roll's top row (or hold **Z** while
  dragging in the lane) turns the lane drag into a freehand curve stroke; on
  release each bar under the stroke takes the curve's height at its horizontal
  midpoint (selected notes only when a selection exists), as one undo step.
  Bars mode is unchanged.
- **Arrow keys nudge on every editing surface.** In the grid, Left/Right move
  the selected clips by the snap unit (one sample with snap off; Shift = one
  bar) and Up/Down do nothing. In the piano roll, Left/Right move note starts
  by one snap step and Up/Down by one semitone (Shift = a beat or an octave).
  Over the automation curve, the arrows move the selected node in time and
  value. The keys are rebindable in Settings ▸ editing. (PR #367)
- **Piano roll: Ctrl+X cuts the selected notes.** The roll's clipboard menu
  gains a *Cut notes (Ctrl+X)* row. (PR #360)
- **Delete and Backspace reach more items.** With the pointer over a bound
  MIDI or key control row, an automation node, a drum step or a roll pitch
  glide, Delete/Backspace removes that item — the same action as its remove
  button or right-click. Asset rack rows are unchanged. (PR #369)

### Fixed

- **Chords at a non-12-EDO tuning now play every note in tune on hosted VST3
  plugins that support per-note tuning.** Before, every note of a chord shared
  one pitch-bend value, so only one note could land on its exact pitch. A VST3
  plugin that advertises the Tuning note expression and actually responds to it
  (slooper checks by ear at load) now gets each note as its own voice with its own
  tuning. Other plugins keep the bend path, and 12-EDO output is unchanged.
- **The master spectrum keeps up under load and no longer freezes.** The display
  refreshes on the audio clock: each paint tier's worth of new audio triggers one
  refresh, and a late frame catches up in a single step instead of dribbling a
  backlog. Samples are no longer dropped when the UI runs hot. (PR #322)
- **A theme file that trips a bug in the theme resolver no longer aborts the app.**
  The resolver's panic guard was unreachable in the shipped build (the process
  panic hook aborted first); it now stands down for the guard, so a hostile or
  malformed theme degrades to the built-in look with a stated error.
- **Project assets no longer empty themselves after a take.** A committed
  take dropped out of the pinned project-assets section about two seconds
  after it was recorded. Membership is now stored on the asset, not inferred
  from the rack. (PR #337)
- **The MIDI monitor shows what fits in a narrow panel.** Rows stack their
  parts when the panel is too narrow instead of clipping to blank, so the
  timestamp and event name stay visible at the stock dock width. (PR #339)
- **Confirmation dialogs block the shortcuts behind them.** While a confirm
  dialog is open, Space, Delete, Backspace, Ctrl+S and the clipboard keys no
  longer act on the project behind it. Escape still cancels. (PR #358)
- **Pressing a tab or header control no longer flashes the dock ghost.**
  A header press is now a pending tap: the blue dock preview appears only
  once the pointer travels a few pixels or the press is held briefly.
  Dragging a docked panel still carries it as before.
- **Disabled sound cards are announced, not silently hidden.** When the
  only visible audio device is the dummy sink, the I/O panel says so and
  lists each disabled card with an **Enable** button (Linux, PipeWire).
- **Windows installer shows the GPL-2.0 license page.** The setup wizard
  now follows the MIT license page with the GPL-2.0 text covering the
  bundled piano samples (TimGM6mb-derived), matching the notice + full
  license text the deb, rpm and zip already carry.

### Changed

- **Settings no longer lists theme issues.** The per-theme "theme issues"
  list is gone from Settings. A theme file that fails to load is reported
  instead in the status line as `<file>:<line>:<col>: <message>`, on
  `reload` and when you select that theme.
- **Sidechain Compressor folded into Compressor.** The stock Compressor
  gains a **duck** slider (how much of the computed gain reduction is
  applied; 100% = the old behavior, so existing chains and presets sound
  identical). With **ext sc** at 100% the detector listens to the key only,
  which makes Compressor a full sidechain ducker — the new factory preset
  **Sidechain duck** reproduces the old Sidechain Compressor's defaults
  (at a hard knee — the two soft-knee curves differ slightly). The old *Sidechain Compressor* is deprecated: it no longer
  appears in the **+ effect** picker, but stays installed and loadable so
  every saved chain and project that uses it keeps working.

### Added

- **Modifier cursors.** While a held Shift, Ctrl/Cmd or Alt changes what
  the window under the pointer does, the cursor changes to match: Ctrl or
  Cmd over the timeline or piano roll shows a zoom cursor, Shift over the
  timeline, mixer or mix page shows a sideways-pan cursor, and Alt over the
  automation curve shows a precision crosshair. Releasing the key restores
  the previous cursor at once; a resize bar or roll hover mode keeps its own
  cursor. Table: [docs/USAGE.md](docs/USAGE.md#modifier-cursors).
- **Track color covers the whole track.** A track with a color set now
  tints its lane rows, mixer strip or mix-page column, and header plate, not
  only its clips. Opacity is set per theme (`tint.track_alpha`).
- **Analog theme: patch cables.** With the bundled `analog` theme every
  routing edge in the mixer — track→track routes, sidechain keys and
  per-effect sidechain picks — is drawn as a sagging patch wire between
  per-track jack plates, in both the docked strips and the column page.
  Kinds read by plug shape as well as color (route = disc, sidechain =
  ring, per-effect = square); the selected or hovered track's cables go
  thicker with a halo. Past 32 cables only the selected/hovered track's
  cables draw. The wires stay decoration — they never intercept a click
  and hide while the Route/SC menus are open — but each jack plate is a
  routing handle: press a plate and drag to another track to patch
  without opening a menu, and the Route/SC buttons remain the menu way.
  See docs/themes/analog.md § Patch cables — Interactivity.
- **Undo / redo.** `Ctrl+Z` undoes and `Ctrl+Shift+Z` (or `Ctrl+Y`) redoes
  — clip delete / cut / paste / split / merge / move and trims, the bare-`C`
  clear-track, lane add/remove, and MIDI / key binding clears. A whole drag
  is one step; history holds the last 100 steps and resets when you load a
  project or remove an asset from the rack. The piano roll keeps its own
  note-edit history while it has the keyboard. Both are rebindable rows
  (Settings ▸ editing); rack file removal stays confirm-gated and is not
  undoable. Design: `docs/UNDO-DESIGN.md`.
- **Timeline horizontal scrollbar.** The arrangement grid gets a visible
  horizontal scrollbar along its bottom edge: it appears only when the
  project is wider than the view, and dragging it pans the timeline —
  ruler, lanes and the culling window all follow the one pan offset the
  wheel already drives. It adopts the mixer's floating-scroll-bar chrome
  (dormant until the pointer is near, faint on hover, full grip on the
  bar) in the kit's scrollbar colors, and a project that fits the window
  shows no bar at all.
- **Bundled "analog" theme — hardware-console skin.** A warm, muted
  mixer-console look that ships inside the binary (Settings ▸ GUI ▸ ui
  theme, beside `minimal`): wood-grain end cheeks on the mix columns, a
  scribble-tape band on every strip and column header in the track's OWN
  color, grooved fader rails with tick scales, mute/solo as hardware
  switch plates, REC/STOP as a glowing lamp, and a VU needle on the master
  meter that reads the SAME published level as the numeric readouts.
  Everything is paint-only: each control keeps its hit-test, drag, ranges,
  hover text and labels (the "on"↔"mute" and "REC"↔"STOP" swaps re-paint
  over the plates, so state never depends on color alone), and selecting
  built-in restores the exact pre-theme shapes. Measured contrast stays
  above the 3:1 floor on every skin (worst pair 5.07:1, stated in the
  theme header), and the frame cost at 64 tracks stays inside the engine's
  2 ms overlay budget. Two additive engine features ride along: a
  `sel(cond, a, b)` conditional and per-track element iteration
  (`for: "tracks"` with `$track` bindings). See `docs/themes/analog.md`.
- **Fixed interactables.** Mixer controls (strip and column faders, chips,
  buttons, slider widths) keep a constant size and position when you resize a
  track or the mixer; only the blank space below or after them grows. A theme
  can opt back into proportional scaling with `layout.scale_interactables`.
  The bundled `minimal` theme follows the fixed rule; the built-in look does too.
- **Bundled 24-EDO notation pack.** A half-sharp / half-flat font pack
  ships in the app: `24edo-standard`, a two-glyph subset of the Bravura
  SMuFL music font (SIL OFL 1.1, renamed per its Reserved Font Name
  clause) carrying the standardized quarter-tone accidentals — a slashed
  sharp for the step 50 cents above an anchor, a reversed flat for the
  step 50 cents below one. At 24-EDO the pack is bound by default: the
  piano-roll rows and sampler key map paint the glyph beside the anchor
  name for intermediate steps, every other EDO is untouched, and picking
  "(default)" in Settings ▸ Tuning unbinds it — an explicit choice that
  sticks. The pack is re-seeded into the data folder when missing but a
  pack you placed there yourself under the same name is never touched;
  bring your own packs as before (font + optional `pack.toml` under
  `edo-fonts/<name>/`). The font's full OFL license text ships inside the
  pack folder and in every release artifact.
- **Subwindows remember the size they last had in every dock area.**
  Move a window to an edge, give it a size, move it away — and when it
  comes back to that same edge and position, even days later, the size
  you left there is restored (the blue ghost slot shows it before you
  drop). Every window — the four panels and every tool/plugin window —
  keeps a bounded most-recently-used history per dock area and per
  floating pocket; there is no time expiry, and the cache is capped so
  the config can never grow unbounded. A spot never used before opens
  with the default size exactly as before; hand-edited garbage in the
  saved history is sanitized, never a crash.
- **Custom UI elements and widget skins from themes.** A theme can now draw
  its own bounded overlay elements — rectangles, lines, circles, arcs,
  béziers, polylines, text and images — anchored to named surfaces (mixer
  column/head/fader/gain/pan/strip, parameter rows), following them when
  they move or resize, and re-skin the paint of mixer faders and FX
  parameter knobs without touching hit-testing, ranges or hover text.
  Overlays are declarative data — the same `<id>.theme.jsonc` file grows
  `overlay` and `skins` blocks — with bounded primitive counts, non-
  interactive by design (they never swallow a click), validated with the
  same `file:line:col` diagnostics, and hostile input degrades to a flat
  fill instead of a crash. See `docs/THEMING.md`.
- **Custom themes** — the built-in UI stays compiled in and byte-identical
  unless you pick a theme; a theme is one `<id>.theme.jsonc` data file in the
  `themes/` folder (Linux `~/.local/share/slooper/themes`, Windows
  `%LOCALAPPDATA%\slooper\themes`): chrome/surface colors, spacing, rounding,
  text scale, a small pure expression language (`mix`, `lighten`,
  `ensure_contrast`, …) and surface flags that FOLD secondary chrome away —
  never delete it. Select one in Settings ▸ GUI ▸ **ui theme** (with a
  **reload** button; theme errors and warnings are named in the status line), in `Ctrl+K`, or with
  `settings.set ui_theme`; the bundled **`minimal`** theme ships inside the
  binary as the worked example (flat buttons, one accent, hairline
  separators, 4/8/16-px rhythm, quieter chrome — `docs/themes/minimal.md`).
  A theme that fails validation — syntax error with `file:line:col`, a text
  tone below the 3:1 contrast floor, a cyclic or over-budget definition — is
  rejected with a stated message and the built-in look stays active; the
  active theme's own file hot-reloads, `SLOOPER_NO_THEME=1` forces built-in.
  The contract seeds itself next to your themes
  (`theme_schema.jsonc` + a worked `hello.theme.jsonc`); the author guide is
  `docs/THEMING.md`.
- **Instance routing window.** Settings ▸ AUDIO PORTS gains a **Routing
  Graph** button above the INPUTS list. It opens a floating "Instance
  routing" window: one column per slooper instance (this one in the accent
  tone) with its connected slots, and a wire per server connection between
  them (external clients appear as dimmed stub labels; hover a wire for the
  full port names). Refresh, a MIDI-wires toggle (off by default, MIDI is
  always auto-connected) and an all-slots toggle sit in the window's top
  row. With no other instance running it says so; on Windows WASAPI, which
  has no server-side graph, it lists the sibling instances and explains
  why no graph exists. Read-only; the server is read only while the window
  is open.
- **Dock corner priority.** Where the left/right dock strips meet the
  top/bottom strips, you can now choose which strip owns each of the four
  screen corners: the Windows menu grows a **dock corners** panel with a
  per-corner toggle (top-left, top-right, bottom-left, bottom-right — each
  independent). The side strips win by default (the historic layout, so
  existing arrangements never move); pick a corner and the chosen strip
  runs corner-to-corner there while the drag ghost keeps predicting the
  exact slot you land in. The setting survives restarts and rides window-
  layout templates.
- **Inter-instance graph, engine half (no UI yet).** Running several slooper
  instances now detects its siblings: each instance announces itself in a
  per-user registry (pid-liveness swept, stale entries vanish) and a
  server-side marker on its JACK/PipeWire-JACK client, and the new
  manager-thread graph reader returns a snapshot of slooper nodes (self,
  siblings, external clients) and the wires between their ports. Reads only
  happen while a graph view is watching (zero when closed), at most once
  per second, never on the realtime thread. See docs/INTER-INSTANCE.md.
- **Piano roll: a movable playback bar.** Click or drag the roll's ruler
  strip (the bar-number band) to set where the preview starts: the green
  bar parks there (snapping like note edits), the preview button and SPACE
  play from it, notes before it stay silent, a note spanning it sounds for
  the rest of its length, and pitch-wheel/CC state set earlier is carried
  over. Dragging mid-play re-seeks the preview on release; STOP returns the
  bar to the marker.
- **An agent can export audio, edit automation lanes and map MIDI controls
  (MCP).** Nine new tools (the registry is now 64). `export.render` runs the
  EXPORT window's own button body — whole project, one track, every track
  (one file each) or a clip selection, WAV / FLAC / MP3 / OGG — and answers at
  once with `rendering`; `export.status` is polled for the result (the
  worker's own line plus the file size on disk), and a render started from the
  GUI shows up there too. Existing files are never overwritten unless asked.
  `automation.list` / `get` / `write` read and write curves through the
  automation manager's own save bodies (new lane + clip, or overwrite in
  place; node values are refused outside the target's range rather than
  clamped) and `automation.record` arms / stops write-automation on a track —
  stopping bounces each moved control into its own lane. `bindings.list` /
  `set` / `remove` give the Settings MIDI-bindings table the learn commit
  without the learning. The GUI's MIDI-learn commit, binding-cell Delete, and
  the automation manager's save buttons were refactored to share one body
  with these tools, so mouse and agent cannot drift.

- **An agent can solo, mute and record-arm tracks (MCP).** `mixer.list` /
  `mixer.get` rows now carry the strip's three gates — `solo`, `mute` (the
  on/mute button's inverse) and `arm` (the REC/STOP button state) — and
  `mixer.set` takes them as booleans, riding the exact button seams: the
  v215 additive multi-solo, the track-on setter the mute button dispatches
  to, and the record button's ticked-sources arming (recording means
  playback — the transport rolls, and stopping commits the take and ends
  the pass). The gates persist with the project save, like the buttons.

- **An agent can arrange clips (MCP).** Five new tools: `clips.list` (every
  clip by track and lane — position, length, source trim, gain, fades,
  color), `clips.move` (new start, another lane, another track, or a new child
  lane), `clips.split`, `clips.delete` (one clip or an atomic batch) and
  `clips.trim` (left/right edge). They run the same code as the S key, the
  Delete key, the edge-resize drag and the *Move to track* menu — those paths
  were refactored to share one body each, so mouse and agent cannot drift.
  Clip numbers shift after a delete or split, so every write re-checks its
  address, accepts optional `expect_asset` / `expect_pos` guards, and answers
  with the clip's NEW address. The registry is now 55 tools.

- **An agent can play, seek and save what it builds (MCP).** Five new
  tools: `transport.get` / `transport.set` (play, stop, playhead by sample,
  second or bar, loop, bpm, beats per measure, metronome — validated as a
  whole, applied through the same code the PLAY, METRO and bpm boxes use) and
  `project.list` / `project.save` / `project.load` (save, save-as with an
  explicit `overwrite` yes, load with optional setup slices). The registry is
  now 50 tools; `docs/MCP.md` lists what is still hand-only (clip editing,
  export).

- **The master spectrum can be inspected.** Hold **left click** anywhere
  on the spectrum and the panel reads out the **frequency** at the cursor
  and the **current level** (dBFS) at that reading, with the
  **dominant frequency** of the current frame in the panel corner; the
  new **pk** button (beside **reset I**) arms **peak hold** — an amber
  trace that keeps the loudest reading at every frequency until you
  toggle it off (which clears it).

- **The master channel has an effect chain of its own.** Every track
  routed to MASTER contributes its post-fader output, and that sum now
  passes through a master FX chain before the master fader — the **FX · N**
  entry in the MASTER OUT window opens the chain window (add, reorder,
  mute, remove and edit script effects), so a master EQ can cut a
  universal noise floor or tune the whole mix for a room. The master bus
  carries script effects for now (plugin hosting is a documented
  follow-up); an empty chain is bit-identical to earlier releases, and
  the full-project export runs the master chain while stems stay
  per-track.

- **Pitch curves draw smarter.** A stroke on a note now commits as a *smart
  fit*: the fewest points that stay within 4 cents of what you drew, each
  with its own curvature. The roll's top row has a **draw mode** switch —
  **continuous** (the default) or **simple** (the whole stroke becomes one
  segment). Select a curve point and a **curve type** strip (straight /
  settle / rush) appears at the bottom; the **wheel over the point** bends
  its amount, in the automation manager's nodes too. Details:
  [docs/SAMPLER-PITCH.md](docs/SAMPLER-PITCH.md).

- **CLAP plugins open their own windows.** A CLAP that ships an editor
  (`clap.gui`) now gets its real plugin window exactly like a VST3 —
  identity in the title, open/close/raise, resize within the plugin's
  declared limits, and gestures in the plugin's GUI move the sound
  through the same parameter mirror the sliders use. The automatic
  parameter window stays as the honest fallback for CLAPs that carry no
  GUI (or whose window fails the paint deadline), and its wording now
  says which case you are in. (Earlier releases hosted CLAP window-less
  by design; this release amends that deliberately.) JUCE-built CLAP editors
  — which drive their repaints through the host's timer and file-descriptor
  services — now draw their content instead of a blank window, and editors
  that report `show()` wrongly after embedding are judged by what they
  actually paint. Docs: [docs/PLUGINS.md](docs/PLUGINS.md).

- **The mixer scrolls with a bar — and it moves the main GUI too.** The
  mixer's shared vertical scroll was wheel-only and invisible; the mixer
  panel now carries a real, draggable scrollbar on its right edge, docked
  or floating. It appears the moment the strip stack overflows and leaves
  no chrome when everything fits. While LINKED (the default), dragging it
  drives the MAIN GUI's track viewport and the mixer strips together —
  one shared position moves both views, and the bar's thumb follows the
  grid's own scrolling back. Unlink it (link: own layout) and the bar
  scrolls only the mixer's own view — now clamped to the content, so a
  shrunk panel can't strand you in dead space. Wheel gestures, including
  the shift+wheel sideways strip scroll, behave exactly as before.
- **A channel can now route to nowhere.** The Route popup grew a
  **None** choice (and every entry toggles freely — you can un-check the
  last one): a track with no destinations feeds no master and no bus, so
  it goes silent everywhere routing decides (live, exports and stems)
  while its sidechain sends keep keying as always. The `None` row shows
  selected exactly when nothing is picked, the strip badge reads `R0`,
  and the empty set saves and reloads exactly (an old project without
  route rows still loads every track routed to master). Re-pick master
  (or any bus) and the audio returns bit-for-bit — the silent state is a
  routing choice, never a mute.
- **The mixer carries its own link switch.** A compact `link: main GUI /
  link: own layout` toggle now sits in the mixer's window header right
  beside the float/dock buttons — the same switch whether docked or
  floating. Linked (the default) keeps the
  historic contract: while docked left/right the strips mirror the main
  GUI's track heights and scroll. Click to own layout and the mixer
  instantly becomes its own view — uniform strips, its own scroll — and
  re-linking re-adopts the grid's geometry on the spot. It drives the
  exact same remembered setting as the old Settings ▸ "mixer follows
  tracks" checkbox (now a live mirror, with the same status-line echo
  from either surface), so nothing new needs re-learning.
- **Route a track to several places at once.** Each mixer strip and MIX
  column has a **Route** popup: MASTER, any other track, any mix of them (a
  choice that would close a loop is greyed with the reason). A strip that is
  not plain "master only" wears an **R<n>** badge, and `mixer.set route`
  drives it over MCP. Default projects sound bit-for-bit as before.
  Design and rules: [docs/MIXER-ROUTING.md](docs/MIXER-ROUTING.md).
- **The mixer scroll mode is yours.** A **scroll: linked / per-strip** button
  decides whether the strips scroll together or only the one under the
  pointer; the choice is remembered (Settings mirrors it).
- **The note bar itself bends.** A note carrying a drawn pitch curve now
  renders DEFORMED along that curve — the bar's body rides the curve like
  Septabee — instead of a flat rectangle under a separate squiggle; the
  teal centerline and the grab-handles stay, and unselected curved notes
  now hint their editable dots faintly. Grabbing a handle on a cold note
  selects and grabs in ONE press (drag = live cents). Deeper bends land:
  drawing a curve deeper than your track's announced bend range now
  auto-raises that range (bump-only — it never shrinks; re-announced to
  the plugin via RPN0 and persisted), so the art dictates audible depth
  across the full ±24-semitone curve range.
- **Resize the velocity lane.** Drag the seam at the top of the piano roll's
  velocity lane to give the bars more room; the height persists. The lane
  always maps the full 0–127 range.
- **Overlapping clips crossfade on the same lane.** Stack two samples so
  they overlap on one track's primary lane and the meeting now blends
  instead of hard-summing: the later clip fades in while the earlier
  fades out across exactly the overlap span, at full sample accuracy and
  with the same curve applied everywhere clips meet (live, stems and
  exports). Pick the curve per track — **equal gain (linear)**, **equal
  power (sine — the default: power held across the crossover)**, **S-curve
  (cosine)**, **exponential in / out** and a new **log** arm — or choose
  one of your own **crossfade presets** from the sampler map's curve
  library (same presets, same editor — nothing new to draw). Child
  tracks (placement's automatic second voices) keep stacking additively
  as always. Right-click the track head → **Clip crossfade**; the choice
  is remembered with the project.
- **Which build is this?** The Settings footer now reads
  `internal version: v130 · build <git describe>` — the per-build part
  is baked at compile time from the checkout's git state (or `nogit` for
  builds without git metadata), so one screenshot proves which commit a
  running binary came from. The internal series stamp stays frozen.
- **Solo any number of tracks.** Every track gained a **solo** button
  (mixer dock strips, mix-page columns and the track-head menu): solo one
  track or five, and the mix plays their UNION while the solos are on —
  clear them all (or use *Unsolo all*) and everything sounds again. Solo
  is audition: mute still wins over solo, a sidechain key from a
  soloed-away track keeps ducking its target, recordings are never
  filtered, and per-track stem exports always come out complete. The
  project file remembers your solos. Bind `track solo` to any knob or
  switch in the MIDI BINDINGS window. A project export renders what you
  hear — with solos, exactly like mutes.

- **Export every track in one action.** The EXPORT window gained a
  fourth scope: **Every track (one file per track)**. Pick a destination
  folder and slooper renders each track that has clips on its own —
  `track-1.wav`, `track-3.wav`, … — full project length, effects and
  tails included, exactly what the single-track export does for one
  track. Empty tracks are skipped and the status line counts them.

- **The rack keeps up with the disk.** Copy a file into a rack folder —
  or finish a take, or a render — and it appears on its own: no hunting
  for `scan`. The rack quietly re-checks each folder about every two
  seconds and the moment you return to the window, re-reading only the
  folders that actually moved; files deleted outside slooper vanish from
  the rack the same way, and the status line says what arrived or left.
  Rows never rearrange while a drag or a rename is in progress.

- **The stock effects hear the sidechain now.** Compressor, Limiter and
  Multiband grew an `ext sc` slider: their detectors follow your slot's
  sidechain sources (pick them per effect — chain window: `listen`),
  so a bassline ducks a pad from the pad's own compressor. Filter is a
  keyed wah the same way, and Delay ducks its echoes on the chosen key.
  `ext sc` at 0 is exactly the old behavior; with no picks the mixer
  Sidechain-in bus answers, like always.

- **Sidechain lives in the mixer now.** Every mixer strip and MIX-page
  column carries a `SC` control beside `Route`: one popup picks which
  tracks key this chain (click to toggle, Shift+click to turn a run on,
  `none` clears them all), each routed source row carries its own
  receive level, and a small `SC2`-style badge on the strip tells you
  at a glance how many keys are live (an `SC+` means the keys are set
  per-effect). Individual sidechain-capable effects keep an override:
  their chain row carries its own `SC` button for what THAT effect
  listens to alone, with `track row` to hand it back to the track's
  list. The old sidechain section inside the effects window is gone —
  that window now just shows what is keyed where and points at the
  mixer control.

- **Hosted plugins hear the sidechain.** A VST3 with a side-chain input bus
  and a CLAP that declares a second input port now receive the keys you pick
  in the mixer's **SC** popup — scripts and plugins read the same rows.
  Sidechain is listen-only: you choose sources on the receiving track, and
  the old per-track send rows are gone (older projects migrate on load).
  Details: [docs/SIDECHAIN.md](docs/SIDECHAIN.md).
- **Sampler crossfade curves.** The sampler map's **xf curve** picker (linear,
  sine, cosine, exp in, exp out, or a custom curve) shapes how neighbouring key
  zones and velocity layers blend, with a live shape preview beside it; custom
  curves save as named presets you can apply, rename and delete. The same
  curve shapes a loop's seam. Details:
  [docs/SAMPLER-XFADE.md](docs/SAMPLER-XFADE.md).
- **Sampler sample-looping engine.** A sample asset can now carry a loop
  region — `loop` on/off plus `loop start` / `loop end` within the
  sample — stored per sample with the project. A looping voice plays to
  the region end, wraps back to the region start, and keeps looping as
  long as the voice lives (the v183 per-note release fades over the
  still-looping sample); the region is clamped to the sample with a minimum span, so
  a backwards or degenerate region is corrected into a valid loop rather
  than passed through, and a changed region applies live — no rebind, no
  restart. This lands as the engine
  and persistence layer (SAMP-LP-1); the loop controls in the sampler
  panel arrive with the matching UI update, so with nothing switched on
  every render is byte-identical to before.
- **Loop controls in the sample editor.** A looping sample now gets its
  controls where the other sample edits live: a `loop` switch, an
  `attack skip` and `tail cut` pair in milliseconds (sampler voices
  start at the skip and stop at the cut — leading silence or clicks
  never sound, and neither does the cut tail), and a `seam curve`
  picker choosing how each wrap smooths the loop seam — the same
  crossfade shapes and live shape preview as the sampler-map
  crossfades, sharing one renderer. The looped region is exactly the
  window between the skip and the cut. All four controls persist per
  sample with the project and take effect immediately, no rebind.
- **Every input device now records as its own clip.** Ticking three
  inputs in the INPUTS list and pressing record used to bounce ONE mixed
  mono take per armed track — and a long-standing flag bug planted that
  same take TWICE, which is why recordings always arrived as a pair.
  Now each ticked input device is captured separately and lands as its
  own clip on the armed track, named
  `project name-input device name-Track number` (e.g.
  `Live set-Motif M2-Track 3`); recording the same device again appends
  `-2`, `-3`, … so no take is ever overwritten. Nothing ticked, or only
  one thing ticked, behaves as before with one clip. Preview bounces,
  loop takes and MIDI recording keep their established behaviour, and
  the live take waveform keeps drawing while the recording rolls.
- **Removing a child track now asks first.** Pressing `−` on a track
  whose last child track still holds clips opens a confirmation that
  names what is lost (the clips on that lane) and what is kept (the
  assets, safe in the asset rack). Cancel — or the Escape key — keeps
  everything; *Never warn again*, checked at confirmation, is remembered
  across restarts. Empty child tracks still remove instantly. This
  dialog is the app's new STANDARD confirmation pattern: future
  "are you sure?" popups share its look, its safe-default Cancel and
  its persisted never-ask checkbox.

- **Drawn pitch curves gained a readable axis.** A bent note's curve
  trail now paints and drags at a constant cents-per-pixel: ±1200 cents
  fills the trail box and a wilder swing EXTENDS it — a ±2-octave curve
  paints fully, edits at the same precision, and the row-zoom wheel is
  the curve-zoom knob. Every aim now reads back: while drawing or
  dragging a curve point, the status line names the live pitch in the
  project's tuning (`E4`, or `D#4+50c` in 24-EDO) plus the cents,
  hovering a control dot reads its pitch on the canvas, and the release
  echoes carry the label too.

- **Microtonal tuning.** **Settings ▸ Tuning** sets 1–128 equal divisions of
  the octave and a root note; script synths, the drum kit, the sampler and
  hosted plugins retune to match (12 is exactly the old behavior). An
  optional notation font pack per tuning can draw its own glyphs on the key
  labels — a font plus `pack.toml` under `edo-fonts/<name>/` in the data
  folder.
- **Microtonal keyboards now read.** With the octave-divisions setting
  off 12-EDO, every note label stays a standard note name on the rows
  that coincide with 12-EDO ("anchor" rows — a 24-EDO C-sharp still
  says `C#4`, and sits exactly where 12-EDO's C#4 sits), while the
  other rows name their nearest standard note plus the signed deviation
  in cents (`C4+50c`) and print dimmed so the two classes are obvious
  at a glance. Piano-roll key rows, the sampler-map keyboard, status
  lines, MIDI-monitor echoes and the root picker all draw from ONE
  label builder, the root choice moves the anchor grid, and 12-EDO
  rendering is byte-for-byte what it always was.

- **The master spectrum can draw as one smooth line.** A
  "smooth spectrum line" toggle in SETTINGS — plus `points` / `line`
  words right above the panel in MASTER OUT — switches the trace from
  separate points to ONE continuous curve (Catmull-Rom through the
  same points, peak hold included; no polyline kinks). Both modes read
  one shared display pipeline; the choice is remembered across
  restarts, and points stay the default.
- **Where does the latency come from?** [docs/LATENCY.md](docs/LATENCY.md)
  records a measurement of the longest live route and a ranked budget: at the
  default quantum nearly all of it is the audio server's period, the engine
  adds well under a millisecond, and a hosted plugin adds its own reported
  delay. The measuring rig ships as `examples/latency_probe.rs`.

### Changed

- **Release-chain rpm leg moved off the EOL Fedora 40 image.** The `.rpm`
  packager job and the distro smoke matrix now run `fedora:45` (a supported
  release); the spec skips debuginfo generation so rpm 6 accepts the prebuilt
  binary. The package payload and the glibc 2.35 floor are unchanged.
- **F9 / the MIX toggle now flip the MIXER WINDOW's layout** (strip ⇄
  channel columns) instead of taking over the main GUI — the timeline
  grid is never replaced. The dock edge picks the default view
  (left/right → strips, top/bottom → columns, floating → the last view
  the mixer showed), every manual flip is remembered per edge class and
  survives restarts, and the main-GUI link now auto-off applies to ALL
  non-side docks (top docks included) while your stored link choice is
  remembered and re-applies when you dock to a side — the mixer header's
  chip shows the effective state and says so on hover while forced.
- **Master spectrum: the keep-peaks toggle is now visible and labelled.**
  The **keep peaks** checkbox and a one-click **clear** button ride the
  spectrum's top config row (next to the points / line switch, flow
  layout). The old bare "pk" glyph in the MASTER OUT volume column
  painted as unframed text while off and read as a label — the source of
  the "no toggle for displaying permanent peak" report. **clear** wipes
  the held peak readings WITHOUT disarming keep-peaks (the old contract
  only cleared by toggling the mode off); the hover copy states the
  permanent (infinite) max-hold semantics.
- **The master spectrum now resolves the low end for real.** The
  analyser's CAPTURE changed from one linear FFT to a bank of
  octave-band FFTs whose resolution follows the display grid: the low
  bands analyse with windows up to 65536 samples (0.73 Hz bins — 4×
  finer than before), the top bands with short, snappy windows. Each
  bar now reads its own frequency data — adjacent bars no longer
  duplicate one reading, so two close low tones show up as two bars
  instead of one wide plateau, and the grouped-bar look at the left
  end of the panel is gone. The bar geometry, the log grid and the
  smooth-line mode are unchanged; they now draw genuinely
  independent data.

- **The mixer's scrollbar now matches the main GUI's.** The mixer's
  vertical scrollbar was a solid 12 px bar; it is now the same thin
  floating bar the timeline's track stack uses: invisible until the
  pointer comes near the mixer, faint and thin while the pointer is over
  the panel, and expanding to a full grabbable bar when the pointer
  hovers its edge — still fully draggable in both linked and independent
  modes, and overflow stays one wheel-scroll away.

- **The master spectrum reads as discrete equal-width bars.** The points
  trace now aggregates the log-frequency projection into bars at a fixed
  3 px pitch (2 px bar + 1 px gap), so every bar is the same width at any
  panel size — instead of sub-pixel per-cell columns that blurred into a
  continuous haze. The smooth-line mode draws through the same data, and
  the parametric EQ analyser follows the same bar language; the
  display law is unchanged (equal-per-octave log cells,
  30 Hz…20 kHz, −120…0 dBFS — the capture behind the bars is the
  change described above).

- **Tabbed out, but still watching — the UI now breathes at ~20 fps.** With
  another window focused and the transport or audio running, slooper crawled
  at about 1 fps: v251's idle safety net (one repaint a second) fired
  because nothing wakes the frame loop when no input arrives. Focus is now
  part of the paint-tier decision: an unfocused window with a live scene
  (transport, recording, or audible input — anything with moving position,
  lamps or meters) repaints at a background tier of ~20 fps, so the show
  stays viewable across a second screen. A focused window always repaints at the full
  ~50 fps, even when quiet — only an unfocused, silent window falls back to
  the 1 s safety net: the background tier only exists while something
  actually moves.
- **Deprecated key/MIDI bindings swept out of the settings.** A sweep of
  every bindable action found one dead family: the per-track volume /
  gain / pan MIDI KNOB actions — v32 had already removed their Settings
  rows in favor of the project **MIDI BINDINGS** window (which binds the
  same values per project, with calibration), and since then nothing in
  the app could even create one. Their action slots are now gone (the
  binding table shrank 152 → 104): old config files still load cleanly —
  saved knob bindings are dropped on load (re-bind once in MIDI BINDINGS
  if you miss one), every other keyboard/MIDI binding keeps its exact
  slot, and saved knob CALIBRATIONS that belonged to live actions follow
  them. While at it: a config entry naming any removed action used to
  silently re-bind its controller message to RECORD SELECTED (slot 0) —
  such entries are now truly dropped. All other settings rows were
  audited LIVE (each dispatches to a feature reachable in the current
  UI); the MIDI BINDINGS target list came out clean.
- **Routes now feed the destination's EFFECTS (pre-chain tap).** Routing
  a track into another used to add only its finished, already-processed
  output alongside the destination's mix — the destination's effect
  chain never saw it, so chaining effects across tracks was impossible.
  A routed edge now carries the sender's raw post-fader signal (pre its
  chain, mono, pre-pan) straight into the destination's chain input:
  the destination's FX process everything it receives, its pan shapes
  it, and a cascade (A→B→C) forwards material before each node's own
  chain so C hears A raw. The sender's own sound and every
  master-routed contribution are unchanged — untouched projects stay
  bit-for-bit identical — and the destination fader still never rides
  material it received. Live and exports agree on the new law
  (docs/MIXER-ROUTING.md § 4 as amended 2026-12-03; pins `v253_*`).
- **The window finally sleeps.** An idle slooper used to redraw its whole
  interface ten times a second, forever — the quiet tax that made every
  other cost burn CPU and battery even while nothing moved. Backend
  events (transport, takes, port changes, plugin scans, exports, MCP
  calls, audition voices) now wake the frame loop the moment they land,
  and the heartbeat of an unfocused, silent window drops to a 1 s safety net
  behind them (a focused window keeps painting at ~50 fps); while
  playing, recording or auditioning the smooth ~50 fps path is exactly
  as before. Expect a cooler, quieter machine with a window that stays
  just as responsive.

- **The master meter only does the heavy math while you watch it.**
  Behind the scenes every frame ran the full loudness pipeline — LUFS
  K-weighting over the whole master-output drain plus the spectrum's
  FFT, 1024-point projection and smoothing — even when the MASTER OUT
  panel was closed and nobody could see the numbers. That work now runs
  only while the panel is on screen. The cheap half stays always-on:
  the peak-holds keep moving and the clip LED still catches any
  full-scale moment that happens with the panel closed. Accepted
  trade-off (same reset class as a sample-rate change): integrated
  loudness and the spectrum trace start fresh when you reopen the
  panel.
- **Cold first launches compile the bundled scripts in parallel.** A
  fresh effects/synth folder used to build its ~34 rustc cdylibs one at
  a time — a serial rescan loop, plus a process-global lock on the
  synth side — so a brand-new install (or the first test boot of a CI
  run) paid the full sum before the first scripted effect appeared.
  Missing artifacts are now built by a bounded worker pool sized to the
  machine (≤ 8; measurements show no further gain past that), while
  same-artifact builds stay fully serialized on their staging file —
  and the effects compiler, which previously had **no** same-stamp
  guard at all, now shares the same per-artifact lock. First cold boot
  lands in roughly a fifth of the old wall time (measured 2.55 s →
  0.48 s on 16 cores), Windows MSVC links most of all. Warm starts are
  untouched: the content-stamped caches still skip rustc entirely.
- **Selection highlighting stopped scanning the whole selection per
  primitive per frame.** Whether a grid clip — or a piano-roll note and
  its velocity bar — wears the selection treatment used to linearly
  search the ENTIRE selection for every painted primitive: a busy project
  with a few hundred selected clips paid hundreds of thousands of
  comparisons every frame just to draw. Membership now consults a small
  set rebuilt once per frame, so the cost tracks the selection size and
  never the product of primitives × selection. Clicking, Ctrl+clicking
  and marquee-selecting behave exactly as before.
- **The CI Linux job stopped building a binary nothing used.** Every
  push/PR spent several fat-LTO minutes on a shipping-profile release
  build whose output no step consumed — the test tiers build their own
  citest binaries, and the release-profile proof lives in the release
  pipeline (built per tag, with the portability-floor assert running on
  the actual shipped artifact). The step is retired; a pin now keeps the
  law so it cannot quietly return to the PR loop.
- **Waveform thumbnails stopped copying and recomputing themselves every
  frame.** Every waveform clip on the grid needs its asset's min/max column
  table — and used to fetch a fresh copy of the whole table (up to 32 KB)
  per frame per clip, while a single-entry-per-asset cache meant two clips
  of the SAME sample wanting column counts even one pixel apart evicted
  each other, re-scanning the entire asset twice a frame. The tables now
  live in one bounded shared cache keyed by sample AND width (eight
  variants deep): clips render straight out of it, and trimmed, extended
  or stacked copies of the same sample never re-pay the scan.
- **Long list rows stopped re-measuring themselves every frame.** The
  "is this row clipped?" probe that decides whether a truncated row hovers
  its full identity re-ran a text layout pass (plus two allocations) for
  every row of the drum-pad list, the mixer synth strip and the ♪ picker
  on EVERY frame; the answer now rides a small cross-frame memo keyed by
  the row text, its font and its slot size (measured steady-state cost per
  probe 108 -> 81 ns, zero allocations, and rows scrolled out and back keep
  their verdicts). Tooltips appear exactly when clipped — same as before,
  now without the per-frame churn.
- **The pitch-bend law lives in one place now.** How bends reach a
  plugin — roll bends rescaled to the track's announced range, drawn
  curves re-wiring it wider — plus the per-block MIDI due-split existed
  as four hand-copied twins across the VST and CLAP hosts, so every
  change had to land in all copies at once (and once silently didn't:
  CLAP's copy kept paying an extra per-message copy on the audio
  thread). The hosts now share a single implementation; no audible
  behavior changed.
- **Big projects scroll lighter.** Timeline lanes that are fully
  scrolled out of view no longer rebuild their clip lists and per-clip
  labels every frame — the grid now paints only the lanes you can
  actually see (a lane with a drag in flight is never skipped), while
  marquee selection and track alignment keep their exact hit-testing.
  On a 32-track project this removes thousands of per-frame copies and
  hundreds of string allocations, every frame, forever.
- **Offline exports got leaner.** Every scripted effect slot in the render
  chain re-read all 32 slider values for EVERY sample it processed, on top
  of the effect's own work — but a render pass runs on a private copy of
  the chain, so its sliders are frozen for the whole pass. The row is now
  read ONCE per slot per pass and every sample gets the same values.
  Exports are bit-identical (the export-identity pins guarantee it); the
  render pass's host-side cost measured 5.57 → 2.90 ns/sample per scripted
  slot on the bench rig.
- **Big imports got lighter.** Loading an audio file that needs
  resampling no longer copies the whole decoded buffer to feed the
  resampler's API — the decoded audio is MOVED straight in, so a long
  WAV/FLAC import peaks at roughly half the memory it used to. The
  identity path (file already at the engine rate) got the same free
  pass. Sound is bit-identical; only the footprint shrank.
- **The vocoder got a ~2.5× cheaper voice.** Its peakiness shaping used
  to run the full `env^peak` math — two transcendental calls per band —
  for every band on every sample: 36 expensive calls per sample at the
  default setting. Band envelopes move slowly (that's the whole point of
  an envelope), so each band's gain now recomputes its target once per
  16-sample window and glides linearly between targets — the sound is
  unchanged to within a tenth of a dB (pinned), the peak~1
  straight-through path stays bit-exact, and the stereo/mono fold laws
  still hold sample-for-sample. Per-sample cost drops from ~150 ns to
  ~58 ns (stereo path 188 → 80): plan roughly 2.5× more vocoder tracks
  per session.
- **The velocity lane under the piano roll got a readability pass.**
  Bars now fade with their own value — a soft 20 reads clearly dimmer
  than a hot 120 at a glance — and every bar wears a bright hairline
  cap exactly ON its velocity pixel, so the value you drag is the
  value you see; selected bars cap in amber. The lane sits on a darker
  cool field with its own step/beat/bar grid ticks, a solid baseline
  and faint ppp / mf / fff reference lines for dynamic targeting, and
  hovering a bar shows a guide line plus its exact number
  ("vel 84 · drag to set"). All 13 new lane tints live as named
  palette tokens, and the drag mapping law (pointer-y ↔ bar-top ↔
  velocity) is byte-for-byte untouched — its v127 pins pass unchanged.
- **Vendor plugin windows stopped stalling on preset dumps.** A VST3
  editor draining a whole-parameter-model burst — what a plugin's own
  UI fires on preset load or its init broadcast — looked every reported
  parameter id up the id list once per edit: quadratic at 8192 params,
  on the one pump thread every open editor shares, so one plugin's dump
  froze them all. Each editor now builds its id→cell index once and
  routes a dump in one pass (Linux and Windows).
- **The master loudness meter stopped growing.** It used to store every
  100 ms loudness window of the entire session (~300 KB/hour, even
  through total silence) and, four times a second, rebuild
  session-length worklists: integrated re-gated the whole list, LRA
  rebuilt **and re-sorted** it. Window powers now live in a fixed
  64-slot ring; integrated is handed its gating blocks pre-gated and
  pre-sorted the moment each window closes — still exact EBU R128 over
  the whole session since the last I-reset — and LRA keeps its
  short-term series incrementally sorted over the last six hours, so
  both readings are near-O(1) and allocation-free. The incremental
  path agrees with the old algorithm to <0.000001 LU on a pinned 60 s
  mixed-material replay (the old algorithm ships inside the test as
  the oracle).
- **Echo + Reverb now costs less than half as much.** The bundled
  room's per-sample inner loop was restructured: the sixteen modulated
  comb lines share one trigonometric evaluation per sample instead of
  running their own, the fixed air-absorption and feed-cap poles are
  computed once when the effect opens, the tone/damp coefficients are
  recomputed only when those knobs actually move, and the delay-line
  index wraps dropped their hardware divisions. Measured cost fell
  from ~280 ns to ~122 ns per frame (**2.3×**, dlopen bench, pinned
  core) with the audio replaying the recorded golden tail windows
  **bit-identically** — modulation, tap timing and tail are exactly
  the sound they were.

- **The mixer got dense and readable.** A strip's natural width drops
  from 375pt to **296pt** and every control shows at the minimum lane
  height — no more “… more” fold: identity row (name with color chip,
  **REC**, the five `a p l m x` source **toggles** — now buttons in the
  mute/solo language, **mute**, **solo**), vol / trim / pan rows with
  dB readouts, the FX chip row (+N cap lists the rest on hover), then
  synth, **Route**, **SC** and the lane `+`/`−` with counter, all
  painted inline. Six rows fill any strip height (leftover space
  becomes even gaps, not a dead band), the mix-page columns fill their
  width (the send `%` readout finally lands inside the column), and an
  old overflow bug is gone: at the default dock the lane `−` and the
  clips/lanes counter had been silently clipped out of existence.

- **Record groups live in the selection now.** The mixer strip's `G`
  checkbox is retired — the track HEAD MENU carries both directions for
  the whole selection at once: *REC group (selection)* joins every
  selected track (unchanged join order and shared loop selector), and a
  new *Leave group* removes the selected tracks that are members while
  the rest of the group stays. Joined tracks still arm and stop
  together from the top-bar **REC GROUP** master.

- **The master spectrum reads evenly now.** The analyzer window doubled
  to 16384 samples (bin spacing ≈2.9 Hz @ 48 kHz, 8192 bins), and the
  displayed trace is projected onto 1024 equal-per-octave points, so
  the points spread uniformly across the sweep instead of crowding into
  the high band and going sparse at the low band. Narrow peaks survive
  the projection at full resolution (per-cell max-hold, nearest-bin
  fallback below 2 kHz), and the added analysis stays off the audio
  thread entirely (measured: 291 µs per UI frame, zero RT-thread change).
- **The whole interface speaks with one voice.** A program-wide
  consistency pass took every surface — mixer strips and master out,
  the arrangement grid, piano roll and MIDI windows, the stock
  editors (drums, sampler map, sample editor), automation, dialogs,
  and the top bar — and gave them one law: every action echoes a
  plain-language verdict to the status line, every hover states what
  the control acts on, and a verb that can't run is *disabled with
  the reason in its hover* instead of clicking silently (an empty
  record group is the example you'll meet first). The top bar now
  folds its grid controls into a **More…** popup as windows shrink —
  nothing clips at any usable width. Status echoes fade after ~6 s
  and hand the line back to the engine summary at ~12 s; the full
  text always survives in the strip's tooltip. Color and geometry
  now live in single frozen homes, so two surfaces can no longer
  drift apart.
- **Confirmations are all the same dialog now.** Loading a project
  asks first and offers a one-step **Save current & load** escape
  hatch; saving under a name that belongs to another project asks
  before overwriting, with a remembered *Never warn again*; Settings
  ▸ Reset to Defaults names everything it clears and confirms first.
  All share the standard look, the safe-default Cancel, and `Esc`.

### Fixed

- **A malformed custom theme can no longer take the app down with it.**
  The custom-element overlay pass now runs behind its shipped panic
  guard: if painting a theme's elements or skins ever trips an internal
  error, that frame's overlay pass is skipped with a stated diagnostic
  and the app keeps running — painting the overlay again on the next
  frame. Well-formed themes see no change; the guard costs nothing.
- **The MIDI bindings window grows to any size.** Docked with few or no
  bound controls, the bindings subwindow refused to extend beyond its
  content: dragging the dock divider snapped the window back to the
  height of the list, and the size you reached never stuck. The body now
  always fills the window it is given — the space below the last bound
  control is simply empty — so the divider drag grows the window, the
  grown size is the one remembered for that dock area, and it behaves
  the same whether the window sits alone on an edge or stacked with
  other windows.
- **Pitch bends drawn in the piano roll now reach hosted plugins.**
  Per-note pitch curves (and glide-lane glides) were partially or wholly
  lost on the way to VST/VST3/CLAP instruments: right after a plugin was
  loaded or reloaded, the host re-announced the wheel-range notification
  for EVERY sample of the curve, flooding the plugin's per-block event
  buffer — the overflow silently dropped the bend messages themselves
  (and anything behind them in that block), so a short bent gesture could
  arrive as nothing at all. Announcements now fire once per channel per
  range change, and the first bend of each channel still carries its
  announcement ahead of it, so the plugin learns the wheel scale before
  its first bent note. A second fix makes the auto-widened range
  announcement exact: a curve demanding a whole-semitone depth (say +7)
  used to announce one semitone too deep from floating-point rounding.
- **The default piano no longer jumps octaves above D6.** Every key above
  D6 sounded about four and a half octaves sharper than played — a
  recording-extraction defect, not your MIDI: the built-in piano's top
  recorded zone (the samples covering everything above D6) carried a
  wrong "natural pitch" stamp, because the soundfont build tool's pitch
  scan topped out at 2400 Hz — below that zone's real 3262 Hz fundamental
  — and measured background noise instead. The scan now covers the full
  keyboard, the top zone's stamp is corrected, and the build tool now
  refuses to ship any sample whose measured pitch disagrees with the
  soundfont's own root key by more than two octaves. Keys at or below D6
  are untouched.
- **LINE-mode spectrum trace: batched renderer.** With every MASTER OUT
  analysis tool engaged (peak hold + hold-click readout + LINE draw
  mode) the display cadence degraded — the LINE trace redrew its curve
  as one shape per display cell (2046 per frame, a third when peak hold
  rides), each tessellated separately on the software-GL path. Each
  curve is now ONE batched mesh with identical geometry (knots still
  ride the uniform cell grid, the curve passes through the cell
  centres, same colours and stroke widths) at a fraction of the
  per-frame cost; the all-tools median display gap is back inside the
  no-tools band.
- **Settings version footer now shows the truth.** The footer previously
  rendered three version-ish numbers at once — the public version
  (`v0.24.0`), a build stamp based at the wrong release (`v0.8.0-…`), and a
  `dev chain: v130` row that was ~191 passes stale (the internal chain stamp
  was frozen at v130 in v217, but the label promised the current chain) —
  and reports kept reading the v130 row as "the app is old". The footer now
  carries exactly ONE version row (`version: v0.24.0 · build v0.24.0-…`):
  the stale dev-chain row is removed, and the build stamp's base is the
  latest release tag (git describe only considered annotated tags before;
  29 of the 30 release tags are lightweight, so the base stuck at v0.8.0).
- Piano roll / MCP: same-pitch notes can no longer overlap in memory — a paste, a move/resize drag, an octave nudge or `midi.note.set` over a same-pitch note now trims the earlier note (the later one wins) and says so in the status line, so a save + reload no longer silently shortens the earlier note.


- **MCP `windows.resize` / `windows.move` now actually move and resize
  floating windows.** The calls acknowledged the new rectangle, but the
  piano roll, drum machine, master out, chain and the other floating windows
  never changed on screen, so `windows.list` kept reporting the old rect and
  disagreed with the ack. The window toolkit only honours a requested size or
  position the first time a window is drawn, so every later request was
  silently ignored. Moves, resizes, undocking and layout restore now land the
  window on the requested rect, and a request below a window's minimum or
  beyond the viewport answers with the clamped rect the window really takes.
  Docked-window refusals are unchanged.
- **Pitch-bent notes no longer tank performance, and bends land on the right
  note in hosted instruments like Ultra.** A bent note used to push a bend
  event for every moving sample into a hosted VST/CLAP even when the plugin's
  14-bit wheel hadn't changed; repeated identical wheel values are now
  dropped at the host (the native sampler path is untouched). Plugins that
  ignore the bend-range announcement and scale by their own "Bend Range"
  control (Ultra) used to detune every bend deeper or shallower than their
  default 2 st; the host now finds that control and drives it to the track's
  bend range. When a bend is deeper than the plugin can bend, the piano roll
  says so instead of silently landing on the wrong note.

- **Dragging a note in the piano roll now previews the right pitch.** Holding the mouse and dragging a note up or down could leave the previous pitch ringing underneath the new one (a C sounding as a B-flat); a fresh click was always right. The held preview note is now always released when the drag moves it.
- **The master spectrum now moves at the same speed across the whole
  axis.** Low frequencies used to crawl (each band was one raw window of
  very different length — 1.4 s at the bottom, 10 ms at the top) while the
  highs redrew an independent noisy reading every frame and looked
  jittery. Every band is now averaged over the same ~0.25 s of *audio
  time* (not frame count, so a 144 Hz monitor behaves like a 60 Hz one),
  so steady noise is equally calm from bass to treble and a tone burst
  rises in a comparable few frames at both ends. Layout, points/line modes,
  peak hold and the hover readout are unchanged.
- **Importing a big folder no longer freezes the window.** Adding or dropping
  a rack folder (tens of thousands of files) used to walk the whole tree on
  the interface thread, so the frame loop stalled and an MCP call in flight
  could time out. The rack now indexes on a worker thread and rows appear as
  they land; `assets.import` answers at once with `"indexing": true`. The
  rescans that follow your own file writes (rename, move, delete, bounce,
  merge, recording) ride the same worker, so a big rack never stalls them.
- **Removing a plugin that is still loading no longer hangs the app.** Opening
  a CLAP plugin and removing it from the mixer mid-load could freeze the whole
  window until the process was killed. CLAP editors now run on one dedicated
  plugin-GUI thread, so the remove goes through.
- **Opening a project with plugins no longer stalls the GUI.** Restored VST
  and CLAP chain rows load on the plugin thread (the row shows *loading* and
  passes audio through until the plugin lands), and plugin editors are created
  off the interface thread — the first load of a heavy plugin used to freeze
  every window for 5–10 seconds.
- **Hosted VST3 plugins receive pitch bend, CCs, aftertouch and program
  change.** Only note on/off and poly pressure used to arrive, so bends and
  the RPN 0 range announcement were silently dropped.
- **A narrow window title ends in … instead of running under the buttons.**
  Docked and floating titles truncate into the width left of float, –, ×
  and the dock button.
- **The master spectrum's axis no longer collides with the panel caption.**
  At the default docked size (and any narrower panel) the "spectrum" words
  painted on top of the rightmost frequency tick ("spectr10k"). The caption
  now yields: it drops before any collision and returns beside the ticks on
  wide panels, while every axis label keeps its pixel.

- **MCP window opens no longer ack windows that cannot exist.** Opening
  `synth:<track>` on a track with no instrument bound — or bound to a
  hosted plugin — returned a success ack claiming the editor was open,
  while the window roster honestly never showed it (the ack violated the
  documented observed-then-ack contract). Those opens now answer with a
  typed error that names the binding path (the ♪ synth picker; instruments
  bind outside `chain.*`; a hosted plugin's own window is its parameter
  surface), and the automation window's ack status now describes the
  automation window instead of echoing whatever the previous action left.
- **Loading several plugins onto one track at once no longer mislabels the
  later ones as failed.** Plugins open asynchronously on the plugin thread,
  so a chain can hold several rows that are still "loading" at once. When two
  or more were opening together, the first row to finish could clear the
  "still loading" state of the rows behind it — freezing them on a **failed**
  badge even though every plugin had opened and was audible (the chain row,
  the chain list and the plugin instances all disagreed). Each row now tracks
  its own load, so a row only ever reaches **ready** or a genuine **failed**
  reason of its own.

- **The child-track dividers are visible.** Every child lane inside a track
  block is now separated by a high-contrast bar that reads clearly against
  the lane background. The separator between top-level tracks is back to
  its original hairline (the earlier widening had targeted the wrong
  element) and still drags to resize the track.

- **The mouse wheel works over the mixer again.** With the mixer docked
  and linked to the timeline (the default), the plain wheel over the
  mixer panel did nothing — the scroll gesture was only wired for the
  independent placements. It now scrolls the mixer in every placement,
  and while linked it drives the same shared scroll as the scrollbar
  drag, so the strips stay perfectly aligned with their tracks.

- **The Settings window states the real version.** Its footer used to lead
  with the internal development-chain stamp ("internal version: v130"),
  which reads as an ancient version number on every fresh build. The
  footer's first line now shows the release version the binary was built
  from, plus its git build provenance (unchanged there); the chain stamp
  survives, clearly labeled "dev chain", underneath.
- **Buttons and markers that drew empty boxes now draw their symbols.**
  The shipped font stack has no coverage for `→ ◀ ▶ ● ✕ ✎ ✂ └` — yet the
  UI painted them in 48 places, so every remove `✕`, mute dot, audition
  `▶`, route/bind/automation arrow in status lines, and the automation
  picker's selected-track marker rendered as a tofu rectangle (the
  picker's visible-selection marker drew literally NOTHING). All moved to
  glyphs that exist (a `>` for flow, `–` for ranges, `×` for remove, `♪`
  for audition, `·` for the rack tree and open mute) or to vector drawing
  (the picker marker is now an amber triangle, painted like the meters,
  never through the font). The automation picker and rack tree also read
  cleaner, and MIDI MONITOR's **Clear** now says what it did (with an
  honest *already empty* when there was nothing to do).
- **A long drum-pad sound name fits its combo again — and tells you what
  it says.** A pad whose sample name is wider than the 110-px pick combo
  painted the WHOLE stem in one enormous button: the row's trailing
  controls (import, gain, mute) were shoved out of the window, and the
  `sound "…" · click to change it` hover meant to recover the full name
  never fired, because the clip probe was measuring a wrapped-layout
  axis the combo never uses. The combo now truncates at its slot with
  an ellipsis, the row stays intact, and a clipped pick hovers its FULL
  sound name (the audition echo still shows it verbatim; a short name
  keeps the plain hover).
- **Auditions no longer go silent on the second click.** When a previewed
  note's note-off arrived in the very audio block where the note retired
  (the ordinary case), the engine skipped delivering that block and —
  if the preview stopped before the next block, as a click does — it
  also forgot its own pending event queue without clearing it. The next
  audition inherited that ghost note-off and released its fresh voice
  ~6 ms after starting: the second (and every later) piano-roll or clip
  audition played digital silence until the app was restarted. Queued
  audition events are now always delivered, and a stop always clears
  what it forgets.
- **The dock drop-preview now shows the slot you actually get.** While
  dragging a window over a dock edge the app paints a ghost outline of
  the slot it will take — but that preview still used the old equal-share
  splitting rule, while the real dock has scaled every member's saved
  size proportionally since the boot-compromise fix. On a crowded edge
  (e.g. the default right stack, MIXER + MASTER OUT) the ghost could
  sit ~180 px away from where the window really landed. The preview now
  runs the exact same math as the dock — same proportions, same
  minimum-share floors, same strip extents (side strips run the full
  height under the top bar; the bottom stack squeezes between them) —
  so the outline you release inside is the slot you get.
- **Plugin windows for bridged (yabridge) VST2s stopped throttling
  themselves.** Every half-second housekeeping beat pulled the plugin's
  whole parameter set back into the host's slider mirror — one dispatch
  per parameter, and each dispatch through a bridge is a socket
  round-trip: a thousand-parameter bridged plugin paid ~1000 serial
  round-trips per beat on the one pump thread that services every open
  editor. The beat now pulls a bounded window and rotates through the
  set, so per-beat cost is capped while the mirror still converges —
  plugins within the cap (practically all of them) behave exactly as
  before, and closing an editor still reads back every parameter, so
  nothing a plugin's own GUI set is ever lost (Linux and Windows).
- **Custom crossfade curves stopped paying their safety check per
  sample.** A custom curve used to re-verify every node of its table on
  every single weight lookup — once per SAMPLE inside each overlap
  window. The check now happens once, where a curve is handed to the
  engine, and a broken table degrades to a linear fade exactly as before
  (never a panic, never silence, and nothing audible changes at all) —
  the blend math now runs as lean for your own curves as for the
  built-ins.
- **Drag a thousand clips, hear nothing falter.** The live crossfade
  planner that maps which overlapping clips blend with which used to
  recompute its whole map inside the audio callback every time an edit
  landed — fine for ordinary sessions, but a lane packed with thousands
  of clips turned each drag frame into a race against the audio clock,
  and the recomputation allocated memory on the audio thread (a rule the
  rest of the engine never breaks). The map is now built where the edit
  itself lands and the audio thread merely adopts the finished result —
  constant work per block, allocation-free, note-for-note identical
  crossfades.
- **VST3 instruments stop hiccupping when the UI is busy.** Delivering
  MIDI to a VST3 instrument used to make the audio thread *wait* for the
  plugin editor's command channel — the lone exception to the try-and-go
  policy every other realtime path follows. If the interface thread
  happened to be preempted while holding that channel, the audio callback
  waited out a whole timeslice: a faint per-block stutter whenever a busy
  machine collided with a note. A lost race now re-queues that block's
  due notes untouched at the head of the queue and delivers them the very
  next block — sample-exact, one block late, nothing dropped, nothing
  reordered. And if a plugin's channel really is dead, the notes are
  counted as the drops they are after a few retries instead of jamming
  the queue forever.
- **Big libraries stay light at idle.** With the orchestral packs loaded,
  the asset rack used to compare every project asset against every file in
  every rack folder on EVERY repaint — hundreds of thousands of path
  comparisons ten times a second, most of it at idle. The rack now keeps a
  cached set of its file paths that updates exactly when the rack changes
  (scan, drop, remove, live refresh), so the pinned-assets section does one
  cheap lookup per asset per frame. Idle CPU and repaint latency in the
  rack improve with library size — the larger the library, the more you
  feel it.
- **Port lists stay smooth under PipeWire churn.** Every browser tab
  opening or closing a PipeWire port used to make slooper re-enumerate
  its whole remote-port list on JACK's notification thread — and every
  couple of seconds that first event also paid for three helper-process
  lookups behind the scenes, the kind of work that can stall the very
  thread that notices ports changing. Port changes now coalesce: the
  notification only raises a flag, and the manager thread refreshes the
  list once per beat with the latest state. The Settings port pickers
  update just as accurately — and audio-device churn can no longer
  tax the audio plumbing behind them.
- **Drum pads and the sampler map mark only the real drop target.** The
  move-by-drag fix from before was unfinished business: while a drag was
  armed, EVERY drum-pad row in the kit editor lit up (and OS-file drags
  painted nothing at all), and the sampler map framed all its lane rows
  plus the key strip at once — "everything looks like the target" again.
  Now only the pad, lane row, empty-state row or key strip the pointer
  actually sits on wears the destination frame; kit rows additionally get
  the arrow + `here` affordance, and OS-file drags paint a distinct
  DASHED frame on the single pad the drop will adopt (a genuinely
  window-wide landing, honestly shown). The frame == the landing by
  construction on every surface.
- **EDO key labels stop re-decoding your notation font pack every frame.**
  With a notation font pack bound to the live tuning, every painted key
  row of the piano roll and the sampler-map strip re-ran the label lookup
  and copied the ENTIRE pack along the way — the whole validated font
  file (hundreds of KB) per row per frame, tens of MB/s of GUI-thread
  churn at 60 fps. The names a tuning paints are static between tuning
  and pack changes, so slooper now builds the row names once per change
  and a repaint just reuses them: scrolling and repainting with a bound
  pack (especially zoomed out, all 128 rows showing) got dramatically
  lighter, and nothing about the names or the glyphs changed.

- **Plugin editor windows stop stuttering after your first knob twist.**
  Once you touched any parameter in a plugin's own window, slooper kept
  re-serializing that plugin's ENTIRE state every half second for as long
  as the window stayed open — harmless for small effects, but sampler-
  class plugins carry megabytes of state, and every heavy save ran on
  the one thread that pumps ALL plugin editors, so open/close actions
  queued and editors lagged. State still persists while the window is
  open — now once per change-burst (after a two-second pause), plus the
  full save at close, exactly as before.

- **Recordings capture your inputs, never slooper's own mix.** If an
  old setup had wired slooper's own output back into an input port, every
  plain (audio) recording gained a phantom extra clip named
  `...-slooper-out0-Track N` — a copy of the whole mix, and the port
  couldn't even be unticked because the picker hides own ports. Own
  outputs are never captured now: the connection is refused at apply
  (with a named notice telling you what was ignored) and the take
  shipper drops any such slot before it can become a clip. Capturing
  slooper's sound is what the **preview** recording source is for — it
  still works exactly as before, untouched.

- **Pitch bends no longer leak into the next note.** A note with a
  drawn pitch-bend curve that ended off-center (a slide, an 808 glide)
  left the channel bent, so the following note started — and stayed —
  at the old pitch. Bends are per-note now: the channel hands back to
  center the instant the bent note's life ends, while slides inside a
  note keep their shape untouched. Overlapping notes that own their own
  curves are unaffected, hand-drawn bends and the wheel keep their old
  held behavior, and SMF exports gained the same re-center so a DAW
  plays back what slooper plays.

- **Drag a docked panel, and it stays docked.** Grabbing a docked
  window's header used to pop it out into a fake float mid-drag: the
  layout re-flowed under your hand and a ghost window trailed the cursor
  whether you meant to move it or not. Now the dock holds its shape for
  the whole drag — the window you grabbed rides on a blue title chip at
  your cursor, and its slot keeps its outline — and it only lifts out
  when you let go in mid-screen. Let go over an edge and it docks,
  stacking where you dropped it, exactly as before.
- **The MIDI BINDINGS panel resizes again.** Its saved size was being
  clobbered by the phantom drag above: every docking cycle saved the
  shrunk ghost's dimensions as if you had resized it, so the panel lost
  rows until the divider seemed to do nothing. A saved size is now only
  recorded when you actually drag a divider — a plain header press can
  no longer rewrite your window sizes.

- **Every command can be bound to a key now.** The Settings ▸
  bindings menu had silently fallen behind the app: the editing
  commands — split, duplicate, merge, select-all, delete, copy, cut,
  paste, command palette, mix page, loop and snap — shipped only with
  their fixed Ctrl/F9 keys and had no row to rebind, and `S` for split
  was a hardcoded key that ignored your bindings entirely. All twelve
  got proper binding rows (with `S` and `F9` kept as shipped defaults,
  so nothing you type today changes); a bare-key binding no longer
  ghost-fires inside Ctrl/Alt chords, and clearing a binding in the
  menu now really clears it across restarts. While auditing, the
  de-dupe contract got teeth: track volume/gain/pan/mute bind in the
  MIDI bindings window (per project), master volume binds in exactly
  one place, and no action has two menu homes.

- **Moving a file now shows WHERE it will land.** While you drag a file
  (or a whole folder) over the rack, every folder used to light up with
  the same blue border, so the real destination was guesswork. Now just
  the one row under your pointer gets the accent frame and an arrow
  "here" label — and that exact row is where the drop lands.

- **Recording no longer resizes your tracks.** A take that landed where
  a track's first lane was busy opened a child lane — and the row then
  silently doubled its height to keep every lane the old size (a
  three-input fan-out tripled it), whatever size you had configured.
  A track's height now changes only when you drag its separator; lanes
  divide the fixed row instead — a new child lane makes every lane
  thinner, and removing one makes the rest thicker (the matching
  shrink-on-remove is retired too). One protection stays: a pile of
  lanes still floors the row at a minimum per-lane height so every lane
  stays clickable.

- **The go-to-start / go-to-end buttons say what they do — and their
  advertised keys work.** The two jump buttons' arrows pointed the wrong
  way: the go-to-start arrow aimed away from its bar. The hover also
  promised "key: Home" / "key: End" while both keys did nothing in many
  installs — older config files carry blank entries at those slots and
  the whole keyboard table was trusted as-is on load, silently unbinding
  exactly the keys being advertised. The arrows now point into the bar
  they name; the keyboard table repairs blanks at default-keyed slots on
  load; a deliberate unbind (clearing the cell in the keymap settings)
  survives restarts, and the hover tells the truth: the live key, or
  "unbound (default: Home)" when you cleared it.

- **Recordings land in the folder you chose.** Right-clicking a rack
  folder and picking "use for recordings" moved the `*` marker and every
  later write — except recorded takes, which silently kept landing in
  the primary folder's root. Live takes (and merged audio, the same
  oversight) now commit into the marked folder: the selected one, or —
  with no explicit pick — the primary folder's top sub-folder, exactly
  where the `*` says the next take goes.

- **Playback now rolls with the record pass — and ends with it.**
  Pressing record started the transport and then lost it again: the
  engine's park-at-the-project-end rule raced the recorder arming and
  killed the fresh transport (on an empty project, within the very first
  audio block — the playhead just sat there while you played your take).
  The record button now tells the audio engine "a recorder owns the
  timeline" before the transport opens, so the take rolls from the first
  block. And stopping the take used to leave the project playing over
  what you had just captured; STOP now ends the pass on the same click —
  transport included.

- **Sample edits can no longer evaporate — and the rack now says which
  samples carry one.** Edits made in **Edit sample** ride the project
  file, so they used to survive a save+reopen only as long as the source
  file stayed put; a recorded or edited take that was saved *with an
  edit applied* got its edit baked into the project's audio copy and
  frozen — the editor reopened blank, and *reset* could not bring the
  raw take back. Saving now keeps such takes pristine inside the
  project's own audio folder with the edit recorded on top, so a reopen
  re-derives exactly what you heard, the editor still shows the edit
  (adjust it or reset it — it stays a live edit), and the shared sample
  folders are never written by a save. Every rack row whose sample
  carries a project-side edit now wears a violet **edit** chip, in both
  the folder tree and the project-assets section.
- **What you watched is what got recorded.** The live recording ghost
  moved correctly — and then the committed clip came up SHORTER and
  sometimes LATER than the bar you had just watched: auto-quantize
  silently deleted the take's leading and trailing silence (seconds of
  it), and snap-on placement shifted the clip off the ghost's start by
  up to half a grid line. Now the ghost's promise is honored exactly:
  with auto-quantize off the clip lands at the arm position with the
  full captured length (snap never moves a recorded take), and with
  auto-quantize on the take's first transient still lands on the grid
  but the tail you watched is never trimmed — both edges of the clip
  agree with the ghost within one grid line.
- **Your project's own sounds now live in a fixed, unmissable place —
  and nothing removes them behind your back.** Recordings, edited
  samples and files whose library folder left the rack used to be
  listed at the very BOTTOM of the asset rack, in faded text, hidden
  under the folder tree the moment the library grew — they looked
  deleted. They now have a violet **project assets** section pinned at
  the TOP of the rack: always visible (even with every folder collapsed
  or scrolled away), counted, with its own little scroll so a big
  project never pushes the folders out of view. Removing one is always
  YOUR deliberate act: delete-file now opens the same standard
  confirmation as every other dangerous action (what is lost, what
  survives, Cancel loses nothing), the selected-asset *Remove* button
  confirms before it discards clips (files on disk always stay), and a
  re-scan — even one that hits an error mid-scan — can never touch a
  file on disk or drop an asset row again.
- **Recording one device lands one clip — unused inputs stay silent
  ghosts no more.** With several inputs connected but only one carrying
  signal, a live take became MULTIPLE clips: every connected-but-unused
  input port recorded a blank take, and the clips piled into child
  lanes — so the real recording often ended up off the main lane behind
  a phantom child lane. A take that captured nothing (the input's signal
  never reaches −100 dBFS) is now dropped instead of placed: exactly one
  clip per input that actually captured, and it lands on the track's
  base lane. Genuinely multi-device recording is unchanged — still one
  named clip per capturing device.
- **The smooth spectrum line is now actually smooth.** MASTER OUT's
  LINE trace still read spiky and square: the curve itself was fine,
  but it faithfully joined the analyzer's raw per-cell max-hold — a
  comb of 20–40 dB spikes, with stair-stepped plateaus in the low
  band. The LINE view now paints a power-spectral 1/12-octave
  smoothing (the standard analyzer smoothing width): genuine peaks
  and transients stay visible on the line, the pale peak-hold trace
  rides above it, and POINTS mode keeps the full-resolution raw
  picture exactly as before.
- **Releasing a sampler key stops only that note.** Held several keys on
  a sampler track and lifting one changed nothing — every note kept
  playing until the LAST key came up, then they all died together. Each
  key now owns its release: the note fades out over a short ~0.3 s
  envelope while the other held notes carry on. Hammering one key
  (retriggering before releasing) keeps the newest note sounding through
  the older key-ups, and the fade is identical live and in exported
  audio.
- **A rubber-band drag now selects across tracks.** Dragging from one
  track's lane down through another used to select only clips in the
  lane where the drag started. The box now collects every lane it
  sweeps through, and a Ctrl/Shift drag keeps the whole pre-drag
  selection — including clips on tracks it never touches. A drag that
  stays inside one lane behaves exactly as before.
- **The MPE settings tooltip now matches what ships.** It told users
  that built-in scripted synths get no pitch bend and no per-note
  aftertouch — true only before script ABI v2/v3. Bend has reached
  scripted synths since v100 (script ABI v2) and per-note pressure
  since v106 (script ABI v3), and all nine bundled scripts export the
  v3 table today. The hover now says both reach hosted plugins **and**
  the  built-in scripted synths.
- **Three clipping bugs, found by the same pass that unified the
  hovers.** Long MIDI-binding labels pushed the **relearn / ×** buttons
  off-screen, leaving bindings you could not edit or remove; the drum
  pad grid silently lost its bottom row of pads in short windows;
  and the kit pad row's tail (mute / unassign) was cut off at the
  synth window's default width. All three now render fully at any
  usable size, with the row layout and window defaults measured to
  prove it.

## [0.24.0] — 2026-11-24

The **expression release**: pitch curves you draw right on the notes,
per-note pressure (poly-AT) reaching every instrument, sidechain
send/receive levels, and an optional MCP server an agent can drive the
app through — on top of a sampler-workflow, recovery and copy-correctness
pass. 349 commits since 0.23.0, CI-green on Linux **and** Windows
throughout.

### Added

- **Draw pitch curves on the notes.** Z+drag paints a pitch curve right
  on a piano-roll note (release over another note for an 808-style
  slide); selected notes expose draggable control points, and every
  edit re-auditions as you draw. The curve is per-note engine data
  (up to 16 points, ±2 octaves) feeding VST, MIDI and scripted
  instruments from one source; glides in old projects migrate onto
  their notes on load, and the separate glide strip is retired.
  Details: [docs/SAMPLER-PITCH.md](docs/SAMPLER-PITCH.md).
- **Note pressure everywhere.** Per-note aftertouch now reaches
  scripted synths (new `poly_at` script-ABI v3 hook), the stock drum
  kit (chokes cymbals, brightens snares, tightens toms), the granular
  script, and CLAP instruments. Unpressed renders are byte-identical
  to before.
- **Optional MCP server (off by default).** Settings ▸ AUTOMATION (MCP)
  hosts a localhost-only server — token in `mcp-endpoint.json`, a
  read-only latch, changes apply live; stdio-only clients use
  `slooper --mcp-bridge`. **45 tools** drive settings, windows and
  layouts, the mixer, chains, rack assets, pattern notes and the
  built-in synths/effects. Tool table: [docs/MCP.md](docs/MCP.md).
- **Sidechain send and receive levels.** Every MIX column grows a
  **send** slider — set the ducking strength once, immune to that
  track's own fader and mute — and every routed "Sidechain in" chip a
  **receive** slider, so one source can key one chain hard and another
  barely. Details: [docs/SIDECHAIN.md](docs/SIDECHAIN.md).
- **JACK server-death auto-reconnect.** When the JACK/PipeWire server
  dies mid-session (DAC unplug, device-profile switch, PipeWire
  restart) the status line says **"JACK server lost —
  reconnecting…"** and audio comes back by itself: your exact ports,
  MIDI links and the live sample rate are re-wired the moment the
  server answers. Windows WASAPI recovery's Linux twin.
- **Multi-track workflow.** Shift-click track headers to build a
  selection and preview several tracks at once — a sidechain source
  and its target now audition as an audible ducking pair. Drag rack
  samples straight onto the sampler key map: drop on a lane for one
  velocity layer, on a key for all of them.
- **The version in plain sight.** The public version shows under the
  project name in the header; Settings ends with the internal build id
  for support requests.

### Changed

- The documentation that seeds into your `synths/` and `effects/`
  folders now matches the code: bundled script headers, the
  `synth_api.rs` key-map contract, and the convolver README's
  normalization model (plus its real Windows folder). The effect
  template now teaches the full plugin-ABI ladder, and
  [docs/PLUGINS.md](docs/PLUGINS.md) gained scripted-synth, CLAP and
  Presets sections. Existing installs pick the corrected files up
  automatically.

### Fixed

- **Sound correctness:** offline bounces no longer turn pitch bends and
  per-note pressure into ghost notes at hosted plugins; Chorus and
  Delay pass a true stereo image; fixed the Delay startup thump,
  chopped cymbal/tom tails, the reversed Echo+Reverb `damp` knob, and
  Auto Pan's dead `hold` shape and non-panning *centre* knob; the drum
  kit and granular scripts now answer velocity, glide and pressure
  lanes; dense sidechain routing and dense MIDI bursts are no longer
  silently truncated; a ducking source's fader and mute no longer
  weaken the duck.
- **Plugins:** a throwing CLAP plugin gets isolated (parked, silent),
  not fatal; per-track bend range programs each hosted instrument so
  drawn bends land at their written depth; automation curves and MIDI
  bindings retarget along with the chain when you remove or reorder
  rows.
- **Persistence:** docked-window sizes survive restarts; sampler key
  maps and drum kits re-link their samples through the rack after a
  restart instead of showing `(missing)`; renaming or moving a sample
  keeps its baked edits; names Windows would refuse now fold safely on
  both OSes.
- **Workflow:** repeated S walks the clip; the EXPORT scope choice is
  one radio again; velocity-lane drags land where you grab; the master
  CLIP LED is clickable to reset and the master meter follows
  sample-rate changes; the sampler key map scrolls vertically and its
  black keys follow the real 2+3 pattern; drum pickers show file names
  instead of Windows paths; "install Rust" notices appear/disappear
  without restarting slooper.
- **Licensing:** every release artifact now carries the GPL-2 license
  text and notice for the embedded piano sample.

## [0.23.0] — 2026-11-18

The **workflow release**: every sound gets a preset shelf, hosted
plugins expose their factory programs, the mixer grows a full-page
console, the grid grows color — and nearly every click now answers back.
152 commits since 0.22.0, CI-green on Linux **and** Windows throughout.

### Presets for everything

- **One preset bar, same shape everywhere**: a name box, **save**, a
  **load** picker (delete right inside it), and a reset to defaults.
- New preset kinds since 0.22: **script-synth presets** (per synth),
  **drum kits** (all 16 pad assignments as one named kit), **sampler
  key-map presets**, and **track templates** — a track's instrument +
  FX chain + mixer levels + color, saved once and applied to any track
  from the mixer strip's right-click menu.
- **VST2 / VST3 factory programs**: the PARAMETERS window grew a
  **program** picker for the plugin's own presets. Your pick saves
  with the project, is re-applied on load, and stays in sync both
  ways (pick it in the plugin's own editor → the picker follows).
  Multi-part VST3 instruments included.
- **CLAP presets**: a plugin loading a preset on its own is now echoed
  to the status line and persisted with the project, and the PARAMETERS
  window gained a **load preset…** file picker.
- **Per-slot chain bypass**: silence one effect or plugin inside a
  track's chain without removing it — live and in export alike.

### Mix page, color, and grid workflow

- **MIX page** (`F9` or the MIX toggle on the grid toolbar): the center
  area flips to a full-page mixer console — one channel column per
  track with color chip, record/mute, vertical faders, pan, and chain
  chips.
- **Clip & track colors**: right-click a clip or an empty lane for the
  **Color** submenu (named swatches). Tracks carry a default that their
  clips inherit, and a chip marks colored lanes and mixer headers.
  Colors ride copy/paste, duplicate, split, and the save file.
- **Record groups**: `grp` on any strip adds that track to the record
  group; the top-bar **REC GROUP** master arms and captures every
  member at once.
- **Vertical group drag**: dragging a multi-clip selection now moves it
  across lanes as well as sideways.
- **Mixer layout choice**: the *mixer follows tracks* setting toggles
  between strips mirroring the timeline's track heights and a uniform
  mixer-owned layout.
- **Piano roll upgrades**: right-click a note for the **length menu**
  (whole … 1/64, dotted and triplet columns, double/halve, delete);
  its own **snap** switch on the roll toolbar; **glide notes** — draw
  on the glide lane, or Z-drag from a note to chain slide-to-note;
  a **velocity lane** (bar height = velocity); note **copy/paste across
  tracks**; and double-clicking a MIDI clip opens it straight in the
  roll.

### Sampler & sample editor

- The **key map now lives inside the sampler window**: the full
  128-note range in a real piano layout, key clicks audition the track,
  per-row sample slots with **velocity layers**, and named map presets.
- **Velocity means recorded dynamic**: a layer's `v` value says "this
  sample was recorded at that dynamic" — harder hits push up to ×4
  louder instead of just re-firing the same amplitude.
- **Sample editor, built around the waveform**: a live waveform canvas
  with playhead and click-to-scrub, fades as draggable **curve handles
  right on the wave**, pitch/bend/stretch controls on the canvas — and
  every edit is **audible immediately** while you drag. Any audio clip
  on the grid opens it from its right-click menu; edits are per-clip
  and never touch the source file.
- The bundled **TR-808 pack grew to 24 one-shots**, and a ready-made
  **808-Kit** drum preset boots on first run — one click loads 16 pads.
  Any drum pad can also import its own `.wav`.

### Knobs that say what they mean

- All **23 bundled effects** now ship full parameter metadata: real
  **units** (Hz, ms, dB, ×, %) in readouts and tooltips, integer
  steppers where the effect snaps to steps, and **dropdown pickers**
  where a parameter is really a switch or a list.
- **Hosted plugins get the same treatment**: the host reads VST3/CLAP
  parameter metadata, so their sliders show true units and enum
  pickers.
- **The PARAMETERS window handles param-dense plugins**: the whole body
  scrolls, so deep rows can never hide off-screen; a filter box
  narrows the list with a live match count; and the list is honest
  about what it shows — "showing the first 400 of N" on huge plugins,
  an in-window "no parameters" on empty ones.
- **Right-click a hosted parameter** for its automation menu — bind it
  to an automation lane exactly like a stock effect parameter — and
  **double-click** any value to type it in.
- Plugin editors show **live value readouts** on knobs and follow the
  app theme (including the light theme).

### Everything answers you

- A hover-feedback pass across the app: dialogs, menus, pickers and
  action buttons explain themselves, and destructive actions
  (delete/clear/reset) always carry a warning tooltip.
- Every state-changing action echoes to the status line — rack, chain,
  windows, presets — with counts where they matter.
- The asset rack got honest: scan progress shows inside the browsers,
  plugins that failed to load are listed with the reason, and
  truncated names carry full-path tooltips.
- Truncation is honest **everywhere**, not just in the rack: shortened
  names in the chain window, the +effect / +VST browsers, the synth
  picker and the preset dropdowns reveal the full name on hover.
- Plugin editor windows are **titled** (`Name — track N`), raise
  themselves when opened, and report failures with the plugin and slot
  named.

### Stability & correctness

- **Windows**: VST2 plugins' refusal codes were misread as success (a
  32/64-bit ABI gap) — fixed, so failed program and parameter writes
  now correctly report and refuse.
- Plugins whose GUI library tears down the probe child at exit (sfizz
  is the known case) are **no longer falsely banned** from opening
  editors, and the app no longer aborts at quit because of them.
- Upgrades finish the effect re-brand: our old-named stock copies
  (echo3 / panmatic / goodizer) are purged from your effects folder
  instead of cluttering the **+Effect** menu as duplicates — any file
  of yours wearing those names is kept.
- Drum-machine commits outline exactly the clips they stamped and
  explain empty/silent attempts in a dialog instead of one quiet
  status line.

## [0.22.0] — 2026-11-13

The **public-release** build: slooper now ships fully native on
**Windows 10/11**, a 23-effect studio suite, a sample editor, a sampler
key map, and one-click installs for every mainstream package format.
156 commits since 0.21.0, every one covered by CI on **both** operating
systems (Linux suite + Windows-native suite + a cross-compile check).

### Windows 10/11, native

- **No bridge, no Wine**: the app runs as a native GUI on the
  **WASAPI** shared-mode stream (event-driven, realtime scheduling,
  device hot-unplug auto-reconnect). A **native JACK** backend is also
  built in for Windows machines that run a JACK server; the backend is
  selectable in Settings and swaps **live** without losing the session.
- **VST2/VST3 hosting with native editor windows**, embedded per-monitor
  DPI-correct, plus **Windows MIDI** (WinMM bus, a MIDI INPUTS picker,
  and sub-block event timing from the driver's own µs stamps).
- **Crash reporting**: fatal exceptions write a minidump (symbols ship
  as `slooper.pdb`), and a small report window points at the dump.
- Settings and projects round-trip across OSes — a project saved on
  Linux loads unchanged on Windows.

### New features

- **23 bundled studio effects** — every script in `effects/` is now
  part of one stereo-aware protocol (host-enforced ping-pong/fold pins):
  EQ, compressor, limiter, multiband dynamics, transient designer,
  delay, echo + reverb, convolution reverb, chorus, flanger, phaser,
  auto pan, gater, overdrive, wave shaper, crusher, filter, enhancer,
  pitch shifter (with tuner + chromatic correction), frequency shifter,
  stereo spread, vocoder, and a sidechain compressor. Roster with every
  effect's key parameters: [docs/EFFECT-SUITE.md](docs/EFFECT-SUITE.md).
- **Sidechain routing** — every mixer strip has an **SC** input picker;
  scripted effects and the ducking compressor/vocoder consume the key,
  and export ducks exactly like the live mix.
- **Sample editor** — per-asset reverse / ping-pong / fades / pitch /
  bend / time-stretch, live, saved with the project, never touching the
  source file.
- **Sampler key map** — up to 8 rack samples spread across the keyboard
  (draggable root blocks, chromatic or split modes); instant drum kits
  and multisamples.
- **Load `.mid` files into the rack** and drop them on any track; they
  render and export like any other asset.
- **MASTER OUT window** — master fader, peak/RMS meters, **BS.1770-4
  loudness** (momentary/short-term/integrated LUFS + LRA) and a
  real-time spectrum viewer.
- **Dock everything** — every panel and tool window docks to any edge,
  floats free, or **tab-groups**; **layout templates** capture the whole
  arrangement for one-click recall; **Ctrl+K** opens a command palette
  over every window and setting.
- **MPE** — pitch bend + per-note aftertouch reach track instruments
  and hosted plugins per channel; MIDI takes record both lanes.
- **Automation**: LFO / step / curve sources bind to any plugin, synth,
  mixer or effect parameter, live and in export.
- **Selective project load** — pick exactly which slices of a project to
  import (arrangement always; instruments, synths, bindings, mixer,
  effects, drum machine, tempo as checkboxes).
- **Preview bounce (`p`) and loop record (`l`)** — render a track's own
  post-effects bus to a clip, or stack additive passes inside the loop.

### Stability & correctness

- An **FFI exception firewall** around every call into a plugin library:
  a C++ throw inside a bridge or plugin becomes a parked, bypassed slot
  instead of a process death.
- Preview/audition voices are single replacing voices (no zombie
  listeners); native Wayland main window; RT→UI retire queues; xrun
  classification and recovery shared by both audio backends.
- Fixed a long-standing heap-corruption class (editor teardown ordering
  dropped a shared plugin instance before its GUI) — root-caused under
  valgrind, both release pins now run un-quarantined on both OSes.

### Packaging

- GitHub Releases now ship **`.exe` installer** (Windows), **`.deb`**,
  **`.rpm`**, and a portable `tar.zst` (usr/ layout) for Linux —
  each carries the binary, icon, desktop entry and bundled samples.
- The Linux binaries are built on the floor distro and gate-checked
  against it, and smoke-tested in Arch / Debian 12 / Ubuntu 22.04 /
  Fedora 40 containers before publish.
- AUR: the `slooper` package builds from the same release tarball
  (see [docs/INSTALL.md](docs/INSTALL.md)).

## [0.21.0] — 2026-10-31

Drum machine / pattern builder, automation-manager MIDI bindings,
multi-target write automation, clips move between tracks, asset-rack
management (reorder/collapse/rename), sub-folder rack, continuous-curve
automation, the automation manager (metronome lengths, one-click
curves), a UI pass over status honesty and chrome, plugin-window fixes
(8192-param cap, patch persistence, editor crash guard), and the yabridge
self-loop guard.

## [0.20.0] — 2026-10-29

Right-click automation-clip creation; VST3 state-chunk presets reaching
the sound; VST3 editor gestures relayed (parameter cell writes poll).

## [0.19.1] and earlier

The v0.1 loop-pedal model was replaced by the clip-based DAW in v0.2;
versions through v0.19 built the core: the 16-track arrangement model,
asset rack, takes (audio + MIDI), piano roll, script synths + VST2/VST3
hosting, effect scripts with custom GUIs, quantize/snap machinery,
`.slooper` projects, MIDI binding, and the export engine. See
`git log` between tags for the full detail.
