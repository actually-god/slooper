# Changelog

All notable changes to slooper are documented here, newest first.
Versions are the git tags (`v<X.Y.Z>`); builds live on
[the releases page](https://github.com/actually-god/slooper/releases).

## [Unreleased]

### Changed

- **The fade sliders in the clip row are now the sample's fades.** Fade in and
  fade out show the same length and curve as the sample editor, and a change in
  either place affects every clip that uses the sample. MIDI clips keep their
  own fades. Clip fades saved in older projects still play, and **reset**
  clears them. Right-click the row's **sample** caption to hide either fade.
  Merged clips that are not saved yet now each keep their own sample settings.
- **Copy, cut and paste use the key shown in Settings.** The three rows now
  start at `Ctrl+C`, `Ctrl+X` and `Ctrl+V`, and changing one changes it for
  clips, piano roll notes and automation nodes. If you had already given a row
  its own key, that key is now the only one. Text fields keep the system keys.
- **Duplicate, merge, select all, delete and the command palette do too.** Their
  rows now start at `Ctrl+D`, `Ctrl+M`, `Ctrl+A`, `Delete` and `Ctrl+K`, and the
  old key stops when you change one. `Backspace` always deletes.
- **Save, save as, rack search and interface zoom have rows too.** They start at
  `Ctrl+S`, `Ctrl+Shift+S`, `Ctrl+F` and `Ctrl` with `=`, `-` and `0`, and can
  also run from a MIDI pad.
- **Status lines and hovers name your own keys.** Move undo to `Ctrl+U` and the
  piano roll says `Ctrl+U undoes the stroke`. Clear a key and it is no longer
  mentioned.

### Added

- **Several effect editors can stay open at once.** Opening one no longer closes
  another. Clicking the row of an open editor brings its window to the front,
  and a new window does not open on top of another one's title bar. An editor
  stays open, in its place, while you add, move or mute effects, pick a
  sidechain source, undo a chain change or start the audio. It closes when you
  close it, when its effect is removed or its script is gone, and when a project
  or a track template replaces the chain.
- **Keyboard shortcuts can include Ctrl and Shift.** Click a key cell in
  Settings and press, for example, `Ctrl+J`. `J` and `Ctrl+J` can run different
  actions. Existing shortcuts are kept.
- **Undo covers effect chains.** `Ctrl+Z` reverts adding, removing, moving or
  muting an effect or plugin. A removed plugin comes back in its slot with its
  settings.
- **Undo covers instruments.** `Ctrl+Z` reverts choosing, swapping or removing a
  track's instrument. The previous one comes back with its settings, also when
  it is a plugin.
- **Undo covers track templates and track colors.** One `Ctrl+Z` after loading a
  template brings back the instrument, effect chain, volume, pan, gain and color
  the track had. It also works while the template window is still open.
- **Undo covers the project tempo.** `Ctrl+Z` takes back a change to bpm or beats,
  made in the top bar, in the bar 1 marker on the ruler, with "Set value" or over
  MCP. Tempo moves from a MIDI knob or a tempo curve are not undo steps.
- **The ruler's tempo marker keeps what you typed.** Clicking a beat value button
  right after typing a bpm no longer drops the bpm, and an open marker follows
  the tempo when a MIDI knob moves it.
- **Undo covers the sample editor.** `Ctrl+Z` takes back a change to a sample's
  fades, pitch, stretch, loop, trims or envelope, a sample reset and **apply to
  all**, and to **Trim** and **Quantize** on a rack asset. One drag is one step.
  The source file is never changed. Trimming or quantizing an edited sample now
  keeps the result when you change a setting afterwards.
- **Undo covers automation curves.** `Ctrl+Z` takes back the latest curve edit in
  order with your other changes. It used to work only with the pointer over the
  curve. A freehand stroke is one step. Saved edits can still be undone after you
  close the automation window; closing without saving discards them.
- **Undo covers VST2, VST3 and CLAP plugins.** `Ctrl+Z` takes back a knob you
  turned in the plugin's own window or in slooper's parameter window. One drag
  is one step.
- **Undo, redo, copy, cut and paste work inside plugin windows.** Turn a knob in
  a VST2, VST3 or CLAP window and press `Ctrl+Z` right there. The keys are the
  ones shown in Settings, and they act on your project even if the plugin has
  its own undo or a text box. All other keys still go to the plugin.

### Fixed

- **Hiding tracks closes all their windows.** Lowering **tracks:** in Settings
  left effect editors and plugins' own windows of the hidden tracks open. They
  now close too, and the plugins keep their settings. A number you type there
  counts when you press Enter or leave the field, not after each digit.
- **A click on a window no longer reaches the effect graph behind it.** A script
  effect's own graph and knobs used to take clicks and drags through a window
  stacked over them.
- **No more hum from effects on a selected track while it plays.** With an audio
  input connected, slooper ran the track's effects twice, once for the clips
  and once for the input, which added a low buzz to many VST2, VST3 and CLAP
  plugins and disturbed built-in effects too. Clips and live input now go
  through the effects together. During a preview bounce (**p**) you hear your
  input without that track's effects.
- **Effects past the eighth slot of a chain work.** With eight slots already in
  use, a built-in effect added below them was silently skipped: it did not
  change the sound, and clicking it opened nothing. Every slot now plays and
  opens, on tracks and on the master.
- **Dragging a clip you hadn't selected no longer moves it to another track.**
  Pressing it showed the clip row, which pushed the grid down under the
  pointer. The row now waits until you let go of the button.
- **Windows:** slooper now starts on machines without OpenGL 2.0 (virtual
  machines, Remote Desktop, no GPU driver) by drawing with Direct3D 12. It
  used to exit at launch without any message; a startup failure now shows one.
- **Windows:** with Rust installed, slooper no longer opens an empty console
  window while it builds its effects and instruments.
- **Effects and instruments survive a power cut.** If the computer went down
  just after slooper built one, it could stay unavailable ("invalid ELF
  header") or crash slooper at every start. slooper now builds it again.
- **Exports play your mixer automation.** Automation clips for track volume,
  gain, pan and mute, and for the master volume, were missing from every
  exported file. They now sound as in playback, for the whole project, single
  tracks, every track and a selection. A selection uses only the automation
  clips you selected.
- **Exports play your plugin automation too.** Automation clips for instrument
  and effect parameters, built in or VST/CLAP, were missing from every exported
  file. The export plays them on its own copies, so your open plugins keep their
  settings.
- **An export no longer depends on the playhead.** Playing a project with
  automation moved faders, tempo and plugin knobs, and the next export started
  from wherever they had stopped. It now uses the values you set, so the same
  project gives the same file whether you export stopped, playing or after
  moving the playhead.
- **Exports use the preset a VST2 or CLAP plugin is playing.** After you picked
  a preset in the plugin's own window, an export could play the old sound,
  because it copied the knob positions but not the rest of the patch.
- **The Granular window has its own controls again.** It hid the gain slider and
  the preset bar and showed the sampler's key map, which Granular never plays.
  An audio file dropped from your file manager while the window is open now
  becomes its sample; it used to land in that map and change nothing.
- **A CLAP plugin reopened from its saved state keeps that state's knob
  values.** slooper used to send it the default ones.
- **Piano roll:** a click places a note as long as the last one you drew or
  resized, also after a restart. With snap off it used to be almost too short
  to see.
- **Piano roll:** dragging the start or end of a selected note now changes every
  selected note by the same amount. It used to change only the note you dragged.
- **Granular synth previews in the piano roll no longer stall or click.** Each
  key you pressed or dragged across made a private copy of the whole sample,
  which could drop out the audio with samples of a few minutes. Letting go of
  a held key, or dragging to another row, now fades over 5 ms instead of
  cutting mid-wave; this applies to every instrument that previews on its own
  copy. Previews with short, sparse grains now sound like playback, and a held
  key keeps sounding on a track whose play button is off.
- **Sampler previews in the piano roll no longer stall on long samples.** Each
  key copied every sample in the key map first, which could drop out the audio
  with a few minutes of samples in total. The sampler now plays them from the
  rack without copying, and sounds the same.

### Before you update

- **The default piano sounds different**, including in existing projects that
  use it. It is now synthesized instead of played from recordings, so it sounds
  more synthetic. Held notes stay louder for the first few seconds, then keep
  fading instead of settling into a quiet loop. Check any mix that uses it.

### Added

- **Granular: a *start %* slider** moves where grains read the sample, from
  -100% to +100% of its length, counted from the spot each key picks. Held
  notes follow it. Existing projects and presets keep their sound.
- **Granular: drag on the waveform.** The grain window has dots for start (on
  its line), grain length (at the grain's end) and spray (at either edge of the
  shading). Dragging one moves that setting's slider, and is saved, recorded as
  automation and undone the same way.
- **Granular: much wider settings.** Grain 1 to 2000 ms, density 0.1 to 500 Hz,
  spray up to 2000 ms, pitch ±48 semitones, scatter up to 48, and scan speed -4
  to 4, where negative moves backwards. Grain, density and spray have
  logarithmic sliders, so small values stay easy to set. Existing projects keep
  their sound: automation curves and MIDI bindings made before this keep the
  old range and are marked *(old range)*. Make a new one to reach the full range.

### Changed

- **One undo for the project and the piano roll.** `Ctrl+Z` takes back the
  latest change whichever window you are in, note edits included. It used to
  reach notes only while the roll had focus. Saved note edits can still be
  undone after you close the roll; closing without saving discards them.
- **Ctrl+Z covers the mixer.** Volume, gain, pan, mute, solo, sidechain keys and
  their levels, routing and the master volume can be undone and redone. One
  fader drag is one step. Moves from a MIDI controller are not recorded.
- **Undo covers built-in effects and instruments.** `Ctrl+Z` takes back a slider
  you moved, a value you typed or a preset you loaded, in order with your other
  edits. Knobs you turn on a MIDI controller are not added to the history.
- **Sliders in the sample editor.** Pitch, pitch bend, fades, attack skip, tail
  cut and the envelope now have a slider next to the box you type in. The fade,
  skip and cut sliders end at the length of the sample.
- **Piano license.** The new piano is MIT-licensed, like slooper itself. Its
  string model is adapted from
  [fan455_piano_synthesis](https://github.com/fan455/fan455_piano_synthesis).
  It replaces the GPL-2 TimGM6mb samples, and slooper no longer bundles any
  recorded piano samples.
- **Windows:** WASAPI audio now works. A wrong system class ID, a rejected
  device format and a stream that was never started each left it silent, with
  the playhead stuck.
- **A recorded pitch wheel survives saving and reloading.** After two reloads
  most of the ride was gone: it became glides, then one short pitch curve. It
  now stays as recorded, also when you edit notes or curves in the same
  pattern. Files saved by 0.25.0 get the recording back if only that first
  conversion had happened.
- **A saved pitch curve no longer adds pitch-wheel messages.** One was left at
  the end of the note after a reload, and it reached the plugin.
- **The playhead is easy to drag back to the start.** Dragging past the left
  edge of the ruler now takes it to that edge instead of leaving it short, and
  with snap on it snaps to the start from less than a 32nd note away.
- **Merging MIDI clips keeps each note's pitch curve.**
- **Parametric EQ opens zoomed all the way out**, showing +30 to -120 dB
  instead of ±30 dB. Zoom in with **+** or `Ctrl`/`Cmd` + wheel.
- **Pitch shifter mode is a dropdown** with *shift*, *correct* and *tune*,
  instead of a slider from 0 to 2. Effect scripts can draw the same dropdown
  with `gui_picker`.
- **More effect settings are dropdowns** instead of sliders: Auto Pan *pan
  shape*, *vol shape* and *host*, Stereo Spread *flip R*, and *voices* in the
  Chorus and the Flanger. Dropdowns in the standard effect and plugin parameter
  windows now show the name of their setting.
- **Convolver impulses are picked by file name** from a dropdown, instead of a
  slider from 0 to 7. Only impulses that loaded are listed, and the plot title
  shows the same name.

## [0.25.0] — 2026-12-28

The **mixing and arranging release**: route any track anywhere, key
sidechains from the mixer, give the master its own effect chain, change
tempo mid-song, undo project edits and restyle the whole app with themes.
Recording, hosted plugins and the piano roll got a long round of fixes.

### Before you update

Some existing projects will sound or behave differently:

- **FM synth:** *mod index* now sets the real modulation depth, so `fm`
  patches are much brighter (lower it to get closer to the old tone), and
  *sub* sounds an octave below the note.
- **Tri-osc and pad:** their low-pass filters no longer boost the sound
  around the cutoff.
- **Piano:** notes above D6 play at the right pitch instead of octaves sharp.
- **Automation and MIDI bindings on script effects and synths** now cover
  each control's full range. Check any you made earlier.
- **Overlapping clips on the same lane** crossfade instead of adding
  together. Clips on different lanes still add.
- **Sidechain send sliders are gone.** You pick sources and levels on the
  receiving track; older projects are converted when they load.
- **Old MIDI bindings for track volume, gain and pan** made under Settings
  are dropped. Bind them again in the **MIDI bindings** window.
- **Playback no longer stops at the end of the project.** With looping off it
  rolls on until you press STOP.
- **Shift+drag paints clips** in the arranger. It replaces Shift+click range
  selection; Ctrl+click still selects several.

### Added

- **Routing.** Each track's **Route** popup sends it to MASTER, other
  tracks, several at once or nowhere, and the receiving track's effects
  process what arrives. [docs/MIXER-ROUTING.md](docs/MIXER-ROUTING.md)
- **Sidechain from the mixer.** The **SC** popup picks which tracks key a
  whole chain or a single effect. VST3 and CLAP plugins with a sidechain
  input hear it too. [docs/SIDECHAIN.md](docs/SIDECHAIN.md)
- **Master effects.** The master channel has its own chain for script
  effects.
- **Undo and redo.** `Ctrl+Z` and `Ctrl+Shift+Z` cover clip, lane, tempo,
  track-name and binding edits, up to 100 steps.
- **Time sections.** **+ time** starts a new tempo and time signature at any
  bar. Each clip can keep its speed or follow the beat.
- **Solo, names and colors.** Solo any number of tracks, rename them, and
  see a track's color across its whole row and strip.
- **Arranger tools.** Paint clips along a lane, sweep-delete with
  Shift+right-drag, quantize clip starts, and right-click the toolbar to
  choose which icons it shows.
- **Piano roll.** Paint and sweep-delete notes with Shift, draw a velocity
  curve across many notes, start playback from a movable bar, and draw pitch
  curves that are reduced to a few editable points.
- **Piano-roll toolbar.** One row of buttons for note editing: Paint, Select,
  Erase and Pitch curve modes, cut, copy, paste, duplicate, delete, undo,
  redo, select all, deselect, quantize and Velocity curve. Right-click it to
  add invert selection, nudge, transpose, octave, split, join, legato and zoom
  to fit. [Every button and its key](docs/USAGE.md#piano-roll-toolbar)
- **Pitch-curve points.** Double-click a note to add a point, right-click a
  point to remove it, and turn the wheel over a point to shape the bend into
  it, from straight to an almost instant jump.
- **Snap and nudge.** Save your own `1/N` snap fractions, and move clips, notes
  and automation points with the arrow keys.
- **Automation.** Hold `Z` and drag to draw a curve, pick each segment's curve
  type, and copy, cut and paste points.
- **Recording.** Each ticked input records its own clip, REC arms every
  selected track, and **COUNT-IN** plays 1, 2 or 4 bars of clicks first.
- **Sampler.** Loop samples, shape the crossfades between zones, and set an
  envelope per recording. Clicks at sample edges are removed automatically.
- **Sample editing from the clip.** Reverse, pitch, stretch, fades, envelope
  and loop controls can sit in the selected clip's row. Right-click its
  **sample** caption to choose them.
- **FOLLOW** in the top bar keeps the playhead in view.
- **Microtonal tuning.** 1–128 equal steps per octave, a root note and an
  adjustable A4, with note labels to match. A 24-EDO notation font is
  included.
- **Themes.** Restyle the app with one file. `minimal` and `analog` are
  bundled; `analog` adds patch cables you can drag to route.
  [docs/THEMING.md](docs/THEMING.md)
- **Effect and synth displays.** The bundled effects and script synths show
  what they are doing: levels, curves, spectra or waveforms. Parametric EQ
  has a labeled, zoomable gain scale.
- **Chain on/off.** The mixer's **fx** button bypasses a track's whole chain.
- **Sequencer and arpeggiator plugins can play other tracks.** A VST3 plugin
  that generates notes, such as Stochas, sends them to the instrument on the
  track you pick under **Route ▸ Plugin notes**.
- **CLAP plugin windows**, and every plugin in a multi-plugin VST3 file, such
  as LSP Plugins.
- **Latency compensation.** Clips and exports stay in time through plugins
  that report latency.
- **Asset rack.** Search with `Ctrl+F`, filter by type, and see new files
  appear without a rescan.
- **Export every track** to its own file in one go.
- **Windows and layout.** Choose which dock strip owns each corner, bring
  windows back at their last size, and scroll the timeline and mixer with
  visible scrollbars.
- **Routing Graph.** A window in **Settings ▸ AUDIO PORTS** shows your audio
  devices and any other running slooper. On Linux it also draws the
  connections between them.
- **Agents and scripts.** The MCP server grew from 45 to 73 tools, adding
  transport, projects, clips, tempo, automation, instruments and export.
  `slooper --run-script` runs repeatable automation files.
  [docs/MCP.md](docs/MCP.md) · [docs/SCRIPTING.md](docs/SCRIPTING.md)
- **Loading animation and a new app icon.** Click or press a key to skip the
  animation, or turn it off in **Settings ▸ GUI** after the first launch.
- **Keyboard editing.** `Home` and `End` jump to the start and end, `Ctrl+A`
  selects every mixer track, `Escape` clears a selection or closes the top
  menu, `Delete` removes what the pointer is on in more places, `Ctrl+X` cuts
  piano-roll notes, and more commands can be given shortcuts.
- **More controls.** A resizable piano-roll velocity lane, peak hold on the
  master spectrum, plugin folders in the synth picker, an optional **Audition
  Asset** toolbar button, and a selection box that spans tracks.
- **Project assets** have their own section in the rack and stay in the
  project until you remove them.
- **More feedback.** The effects chain shows its total plugin latency, and
  **Settings ▸ AUDIO PORTS** explains a list that holds only dummy devices.

### Changed

- **The mixer is denser**, and `F9` flips it between strips and columns
  without covering the timeline.
- **Selecting several tracks applies to all of them:** live input, MIDI
  keyboards and previews play through every selected track.
- **The Meter and Drums buttons are gone.** Open **master out** and **drum
  machine** from the top bar's **Windows** menu.
- **LOOP REC is one top-bar button** for all tracks; the per-track **l**
  toggle is gone.
- **Sidechain Compressor is now part of Compressor** (*ext sc* and *duck*).
  Saved chains still load and sound the same.
- **The master spectrum** resolves low notes better, moves evenly across the
  range, can draw one smooth line, and reads out frequency and level while
  you hold the mouse button.
- **Less CPU use** when idle, in large projects, and in Echo + Reverb,
  Convolver, Vocoder and Overdrive.
- **Safer editing:** slooper asks before overwriting a save, resetting
  settings or removing a lane that still has clips.
- **Windows and pointer:** floating windows no longer let clicks through, a
  docked window moves only when you release it, `Shift`+wheel pans the mixer,
  piano-roll zoom stays under the pointer, the cursor changes when a modifier
  key does something, and the mixer's scrolling can be
  unlinked from the arranger.

### Removed

- **The mixer strip's mono/poly button.** Every track plays all its lanes
  through its one instrument. Projects saved in poly mode open and play as
  mono.
- **Record groups**, with the top bar's **REC GROUP** button and the track
  menu's **REC group (selection)** and **Leave group**. Select the tracks
  instead and press REC on any of them: every one with a source ticked
  records, and STOP ends them together.

### Fixed

- **Plugins:** they follow the project tempo; VST3 instruments receive pitch
  bend, controllers and program changes; sound made inside a VST3 window is
  heard; saving keeps edits from an open VST3 window; multi-output VST2
  instruments load; removed VST3 plugins free their memory; stop and seek
  release held notes. Opening a project with heavy plugins no longer freezes
  the window.
- **Crashes and dropouts:** fixed crashes with the full Cardinal CLAP and
  when the Linux audio connection restarts. A plugin that stalls no longer
  drops the JACK connection.
- **Recording:** the saved clip matches what you saw while recording, unused
  inputs no longer leave empty clips, slooper's own output is never recorded,
  takes go to the folder you chose, and playback starts and stops with the
  take.
- **Piano roll:** quick clicks are heard, previews use the selected track's
  instrument and the note's own velocity, scrolling no longer changes
  velocities, pitch bends no longer leak into the next note, and dragging a
  curve point between two very close ones no longer crashes.
- **Sampler and drums:** releasing a key stops only that note, and pads on
  the same step play together.
- **Sample editor:** lengthening a sample with **Keep pitch** on gives the
  length you asked for.
- **Saving:** a crash or full disk during a save no longer destroys the
  previous project or settings file, and sample edits survive moved files.
- **Windows:** plugin editors are told the display scale, an error
  thrown inside a plugin no longer closes slooper, and Routing Graph lists your audio and MIDI devices.
- **Interface:** long menus scroll, the wheel acts on the window under the
  pointer, buttons no longer show empty boxes, and dialogs keep shortcuts
  from reaching the project behind them.
- **Small windows** scroll, so their controls stay reachable, and many layout
  and alignment faults are gone.
- **More plugin fixes:** adding or removing plugins quickly no longer leaves
  them stuck or freezes the app, CLAP plugins with extra audio ports or that
  restart themselves keep working, same-named plugins keep their own presets,
  duplicates from linked folders are gone, VST3 plugins open faster, and the
  pointer stays visible over Linux plugin windows.
- **Settings:** one bad value no longer resets the rest, hand-edited files
  keep their volume levels, and a failed save is reported.
- **Editing:** sample fade and stretch handles follow the pointer, quantize
  snaps to the nearest grid line, held preview notes no longer ring on, and
  exports use the project as it was when they started.
- **Speed and stability:** importing large folders no longer freezes the
  window, live MIDI survives a stall, the Granular synth drops fewer grains,
  and a failing MCP tool returns an error instead of closing slooper.
- **Also fixed:** repeating an audition stays audible, recording no longer
  stretches the track row, right-clicking a side mixer volume slider leaves
  the level alone, removing a rack asset mid-drag keeps the right sample in
  hand, and overlapping notes of one pitch are trimmed as you edit.
- **MCP:** plugins can be picked without opening a picker first, up to 128
  tracks can be set, and opening a synth window on a track with no instrument
  is an error.
- **Lighter:** scripts compile faster the first time and importing resampled
  audio uses less memory.

### Known limitations

- **Pitch curves on some hosted instruments.** Plugins receive piano-roll
  pitch curves as MIDI pitch bend. An instrument that uses the pitch wheel
  for something else does not change pitch: Delay Lama changes its vowel.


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
