# Using slooper

A quick tour, then the reference details. Everything lives in one window
(~1080×640, resizable down to 780×480); configuration is saved automatically
when you quit, and your session itself saves into a **project** file (Ctrl+S).

slooper is a small **clip-based DAW**: one global playhead over a
metronome-defined bar grid, up to 128 tracks (16 by default) with additive child lanes, an
asset rack you drag audio from, audio *and* MIDI takes that place themselves
onto the timeline while you play, per-track synths (bundled piano, sampler
scripts, or hosted VSTi) with a piano roll, and effect/plugin chains that
run live and in export.

- [First launch](#first-launch)
- [The window](#the-window)
- [The asset rack](#the-asset-rack)
- [Clips & lanes](#clips--lanes)
- [Clip trimming](#clip-trimming)
- [Recording takes](#recording-takes)
- [MIDI recording (MREC)](#midi-recording-mrec)
- [Instruments & synths](#instruments--synths)
- [Piano roll](#piano-roll)
- [Transport & playhead](#transport--playhead)
- [Metronome & grid](#metronome--grid)
- [Quantize & trim](#quantize--trim)
- [Projects: save & load](#projects-save--load)
- [Master out & loudness](#master-out--loudness)
- [Export](#export)
- [Undo and redo](#undo-and-redo)
- [Keyboard shortcuts](#keyboard-shortcuts)
- [MIDI control](#midi-control)
- [Track effects & plugins](#track-effects--plugins)
- [Latency compensation](#latency-compensation)
- [Troubleshooting](#troubleshooting)

## First launch

1. Start your JACK-compatible audio server (PipeWire with `pipewire-jack`,
   or jack2). slooper never starts one for you.
2. Launch slooper. The top bar shows `slooper @ 48000 Hz` once the
   audio engine is up.
3. Click the **hamburger ☰** (top-left) → the **SETTINGS** window:
   - **INPUTS** — tick the remote output ports you want to record (your mic /
     instrument chain). With several ticked, each device records as its own
     clip (see [Recording takes](#recording-takes)).
   - **OUTPUTS** — for each port tick **L**, **R** or both: `L` plays only
     the left side of the stereo mix, `R` only the right, and both play a
     mono downmix (the default behaviour).
   - **Apply Selection**. Your choice is remembered and re-applied
     automatically on every launch, including when the JACK graph rebuilds.
   - **intro animation** (GUI section) — the loading animation. The first
     launch always plays it in full; after that, click or press a key to skip
     it, or untick this to load on a plain background.
   - **tracks:** also lives here — show 1–128 tracks (default 16); bindings for hidden
     tracks are kept, not dropped.
4. The **asset rack** (left panel) opens on the bundled **TR-808 pack** —
   drag any file onto the grid to hear it. **+ folder** points slooper at
   more samples/backing tracks; the **first folder is the primary folder** —
   everything you record is written there as WAV (in its top sub-folder, or in
   a folder you mark with right-click → **use for recordings**), so one folder
   holds both your starting material and your growing take library.
5. Live input **monitoring** rides every *selected* track's chain: each
   track's gain × volume × effects × pan shape its own copy of the
   pass-through, so you hear exactly what those tracks will do to your
   signal. Ctrl- or Shift-click selects more than one. While a track plays,
   your input and its clips share one pass through its effects. During a
   preview bounce (**p**) the input skips that track's effects, so it never
   ends up in the bounce. Takes always capture the raw,
   unprocessed input. Switch the pass-through off entirely in the settings
   panel (**MONITORING → live input monitoring**, default on) — levels,
   recording and playback keep working.

## The window

| Region | Contents |
| --- | --- |
| **Top bar** | ☰ settings · **PLAY/STOP** (transport) · **LOOP REC** and **COUNT-IN** ([recording](#recording-takes)) · **FOLLOW** · bar.beat position · **METRO** button + bpm + beats/measure · **+ time** ([time sections](#time-sections)) · status messages and diagnostics (they sit to the right of the playhead, so changing text never moves it; hover for the full line) · **Windows** menu · **Load / Save as / Save / Export** — look in **More…** if a top-bar control is missing in a narrow window |
| **Left panel** | the [asset rack](#the-asset-rack) |
| **Grid toolbar** | **loop** toggle + mode dropdown (see [Transport & playhead](#transport--playhead)), auto-quantize checkbox, **quantize** subdivision, **snap** on/off checkbox + subdivision, **Automation** ([automation manager](#automation-and-value-automation)), **MIX** mixer-layout flip ([mixer layouts](#the-mixer-layouts-f9)), **♫ Piano roll** (opens the [note editor](#piano-roll)), zoom slider, then the icon tools (**Split** and **Clip color** to start; right-click the toolbar to show or hide these and the others) |
| **Timeline** | **ruler pinned above the tracks** (bar numbers; click/drag scrubs) + one **seamless block per track** — one tall lane strip per lane, a **high-contrast divider at every child-lane boundary**, hairline separators between tracks (no gaps between lanes), one continuous red playhead line drawn across every track, and the **loop region** tinted between its draggable handles; MIDI clips draw their **notes** right on the grid |
| **Mixer** (right dock) | one strip per track, aligned to the exact pixel its timeline block occupies (shared heights + scroll): **name · REC/STOP · on/mute · MREC · +/− child** header row, then **vol / gain / pan** sliders (−∞…+6 dB / raw MIDI readout / **0** reset button), an **FX** chip + enabled chain-slot buttons, and a **synth picker** + **sliders** — strips scroll in lockstep with the timeline. (The master volume/meters are NOT here — they live in the **master out** window, one place, one set of controls. **F9** flips the mixer window between its strip and column layouts — see [the mixer layouts](#the-mixer-layouts-f9).) |
| **Bottom** | MIDI monitor (every event on `slooper:midi_in`) |

Open **Master out** or **Drum machine** from the top bar's **Windows** menu.
Above its pad grid the drum machine plots a waveform and spectrum of the hits
as they play. They read the preview output before the master bus, so sample
auditions show there too. In the grid, each pad has a row and each step a column.
A hit's bar is as tall as its velocity. Steps are grouped and numbered by beat,
and while the pattern plays an outline marks the current step on every row. In a
narrow window the pad names stay in place while you scroll the steps sideways.
Click a pad's name to pick its sound, set the velocity its new steps start at,
or rename it. The next buttons play the pad, mute it (**m** while muted) and
clear its row (**x**). The play button sounds the pad at its velocity, muted or
not, and stays lit until the sound ends. It adds no step and works with playback
stopped. All of this edits the drum kit of the **track** chosen
above, the same kit that track's instrument window shows. The track dropdown
opens with a search box: type part of a track's name, then click the track.
Click a step to turn it on or off. Drag from an empty step to **paint** every step
you cross, or from a lit one to **erase**; dragging with the right button always
erases. Steps that are already on keep their velocity, and crossing a step twice
changes nothing. The mouse wheel over a step sets its velocity. `Ctrl+Z` takes
back one click, drag, wheel turn or clear at a time.

Press **play** in the drum machine to loop the pattern from its first step
at the project tempo. Paint or erase as it plays: the next time the outline
reaches that step, you hear the edit. **stop** ends the preview. Neither button
moves the project playhead or writes clips. **commit to track** stamps the hits
at the playhead and ends the loop.

If the grid toolbar is too wide, drag its own horizontal scrollbar, just
below the controls and above the ruler. This scrolls the controls, not the
arrangement.

<!-- UI sweep: #480 (v450), #489 (v457), #557 (v512).
     2026-12-22 batch pins: v1233, v1235-v1237, v1242, v1248, v1249, v1252-v1256,
     v1260, v1275, v1277, v1278, v1281, v1283, v1289-v1292, v1294. -->

Each **mixer strip** holds the track's whole control surface: the name row
(click it to select the track — the strip tints), **REC** (turns **STOP**
while rolling), the play gate (**on** ⇄ **mute** — a muted track contributes
nothing while its clips stay put), **MREC** / **M■** ([MIDI
recording](#midi-recording-mrec)), `+` / `−` (add/remove child lanes), an
`Nc/NL` clips·lanes status, the **vol / gain / pan** sliders with editable
dB / −100…+100 text boxes (+ raw MIDI readout), **FX…** opening that track's
[chain](#track-effects--plugins), and the **♪ synth** combo opening the
track's [instrument](#instruments--synths) (**sliders** edits its
parameters). **vol** and **master volume** both run −∞…+6 dB (0 dB = unity
at three-quarters of the slider).

The whole track header is clickable, on a strip and on a mixer column:
click any blank part to select the track, or right-click it for the track
menu. Controls keep their own clicks.

**Track names.** Pick **Rename…** in the track menu, or double-click the name
on a strip. **Enter** or **Apply** confirms, **Esc** cancels, and an empty name
brings back "Track N". Names are saved with the project and Undo reverts a
rename. A renamed track shows its name in the mixer, routing and sidechain
views, window titles and track pickers, menus, dialogs, status messages and
new take names; long names are cut short. Settings keeps the numbers.

**Read-only tracks.** Tick **Read only** in the track menu to turn a track you
use as an effects bus into a picture of its sound: instead of clips, its lanes
show the live waveform of what leaves the track, after its effects, pan and
mute. Clips already on it stay there and still play, but you cannot record on
the track or add, change or remove clips until you untick it. The mixer strip
works as usual. A track's own volume and gain set the level of its own clips;
audio routed in from another track keeps the level it was sent with. The
setting is off on new tracks and is saved with the project, and Undo reverts it.

**solo** (mixer strip or MIX column button; the track-head menu ▸
**Unsolo all** clears every solo) is additive: solo one track or several and the mix plays
their union. Mute still wins over solo, a soloed-away track keeps keying its
sidechain targets, recordings are never filtered, per-track stem exports stay
complete, and a project export renders what you hear. Solos are saved with
the project; bind **track solo** to a knob or switch in the MIDI BINDINGS
window.

Tracks sit flush against each other in the timeline — just a hairline
separator between blocks (drag it to resize that track) and a
high-contrast divider at every child-lane boundary, one unbroken
playhead line, and tall lanes meant for stacking lots of clips.
Resizing a track changes only the **blank space** in its mixer strip —
every control keeps its size and position, top-anchored (the
fixed-interactables law, v327; a theme can opt back into proportional
scaling with `layout.scale_interactables`). A strip too short for all six
rows shows the top ones that fit; with no room for any, click it to select
the track. **Right-click a lane** for its
menu: a clip has the clip commands, and empty space has **Paste here** and
**Track color**. Both have **Select all clips** and **Clear this track's
clips**. To color a track, open **Track color** there or in its mixer
strip's right-click menu, type part of a color's name and click the color.
**Reset** goes back to the built-in colors; `Esc` closes the list and changes
nothing.

### Track heights

**Alt + wheel over the lanes zooms every track's height**, up for taller and
down for shorter. The point under the pointer stays where it is, and nothing
scrolls or zooms in time. Each track stops at 1 px and at 1600 px. Tracks you
never resized get a fixed height this way, as if you had dragged their
separators.

### Scrolling & panning the timeline

The plain wheel over the grid scrolls the tracks up and down (the ruler
stays pinned above them). Moving sideways has three controls — and all
of them drive ONE scroll position, so the bar and the wheel never
disagree about where you are (v340):

- **Shift + wheel** pans left and right — the gesture for a mouse
  without a tilt wheel.
- A **trackpad's sideways swipe** pans the same way (the wheel's
  horizontal axis).
- A **horizontal scrollbar** along the bottom edge of the grid — shown
  only while the project is wider than the window. It stays invisible
  until the pointer is over the grid (then a faint line), and grows to a
  full bar while you hover or drag the bar itself. Dragging pans the
  timeline; the ruler and tracks follow. The grid's bottom edge is a
  drag target even while the bar is invisible.

A project that fits the window shows no bar at all — nothing dead to
grab. **Ctrl/Cmd + wheel** zooms time instead of panning; the full
gesture table is under [Modifier cursors](#modifier-cursors). With
windows overlapping, the wheel acts on the topmost surface under the
pointer — see [the wheel routing rule](#modifier-cursors).

### The mixer layouts (F9)

The mixer **window** has two layouts — the docked **strip** view (one
strip per track, the row described above) and the **column** view (one
tall channel column per track). The **MIX** toggle on the grid toolbar —
or **`F9`** from anywhere — flips the mixer window between them; the
timeline grid is **never** touched (the old full-page takeover is
retired). If the mixer window is closed, `F9` reopens it at its
remembered slot in the flipped layout.

The **dock edge picks the default view**: docked left/right → strips
(the aligned view above); docked top/bottom → columns; floating → the
last view the mixer showed. A manual flip is **remembered per edge
class** (side vs top/bottom), so moving the window back restores what
you last chose there — and the choice survives restarts.

The column view carries the same controls and the same setters as the
dock strips — color chip + select + track menu, REC and mute,
**vertical vol / gain faders** with dB readouts, a pan slider, **solo**,
the **FX** and **♪ synth** chips, and the **Route** and
**SC** popups ([routing](#routing) and [sidechain](#sidechain-sends)).
Columns are a fixed width and every control keeps its size and position
as the window grows (the fixed-interactables law, v327 — a taller
window adds blank below the column). **Shift + wheel** (or the trackpad
sideways) scrolls across columns when they don't all fit — and on a
short window the plain wheel also scrolls column content vertically.
Drag the mixer's bottom or right scrollbar to reach overflowing content.
In column view, the **scroll: linked / scroll: per-strip** button sits
in the window header when docked with enough room, or just below it in
a narrow dock or a floating window. **Linked** is the default (every
column or strip moves together); **per-strip** means only
the column or strip under the cursor moves with the wheel. In per-strip
mode, dragging a column scrollbar or the strip view's horizontal bar
uses the selected track instead. The same mode
applies to horizontal scrolling in strip view. The choice is remembered
across restarts (Settings carries the mirrored checkbox).

<!-- UI sweep: #491 (v455), #525 (v541). -->

The mixer's window header also carries a **link: main GUI / link: own
layout** switch — linked (the default), docked strips mirror the main
GUI's track heights and scroll; own layout gives the mixer uniform
strips and its own scroll — and a thin scrollbar appears on its right
edge when the strips overflow. Linking applies **only to left/right
docks** (with windows overlapping, the wheel still goes to the topmost
surface under the pointer — see [the wheel routing
rule](#modifier-cursors)): docked top/bottom or floating, the mixer runs on its own
layout automatically — the chip shows the effective state and says so
on hover, while your stored choice is **remembered** and re-applies
when you dock to a side. There is deliberately **no master column**:
master volume and meters live only in
[Master out](#master-out--loudness). `F9` itself is a fixed alias; the
same flip is also a rebindable **mixer layout** action (see
[MIDI control](#midi-control)).

### Windows and layouts

Every window — the four panels AND every tool/plugin window (piano roll,
drum machine, master out, chain, synth, FX editor, plugin parameters) — is
either **docked** into a screen edge or a **free-floating** window:

- **Drag a title bar** to carry a window. Near an edge a blue **strip** shows
  where to drop it. Move onto the strip and ONE blue **ghost slot** shows
  exactly where the window will land and how big it will be; release to dock
  (dropping further along an edge re-orders the windows stacked there).
  The window follows only once you drag a few points, so a click or an
  unsteady hold never moves it.
  Released anywhere else, also just beside the strip or outside slooper, it
  does not dock: a free window stays where you dropped it and a docked one
  returns to its slot. (To make a docked window float: its float button, the
  slot menu, or double-click the title.)
- **Escape while dragging** cancels: the window goes back to where you picked
  it up.
- **Dock / float buttons**: every free window's title bar carries a
  **dock** button (re-docks into its last slot); every docked header
  carries a **float** button beside `–`/`x` (pulls it out as a free
  window). Moving within the dock never requires undocking.
- **Double-click a title bar** to toggle docked ⇄ floating.
- **Right-click a window's header bar** — anywhere on it, docked, tabbed or
  floating — for the slot menu: dock to any edge, float out, or close.
  Dragging and double-click work from the same area; header buttons keep
  their own click.
- **Tab groups — two windows, one slot.** While carrying a window, drop
  it ON ANOTHER docked window's HEADER: the ghost shows that window's
  whole slot, and releasing tabs the carried window into it. The shared
  header grows a tab strip — tap a tab to swap which window's body the
  slot shows. Tabs that don't fit scroll sideways. Drag a tab OFF to carry just that window back out (drag a
  non-active tab and it, not the visible one, comes with you); the slot
  menu adds **tab with…** and **detach into own slot**. New windows
  dropping along the same edge re-rank whole groups — members are never
  squeezed apart. Float/reset/dock-all dissolve groups cleanly.
- Resize a docked strip by dragging its inner divider (along the edge) or
  its outer edge (thickness); collapse with `–`, close with `x`.
  A docked **MIDI bindings** window grows to any size you drag it to, even
  with few or no bindings: the empty space below the list is part of the
  window (v342). The size you leave is remembered for that dock spot.
- **Docking never resizes an edge.** A window dropped on an edge that already
  has windows, beside them or as a tab, takes that edge's thickness; what does
  not fit scrolls. Only dragging the edge's divider changes it, for every
  window there.
- **Every spot remembers the size it last had there.** Dock a window on an
  empty edge and it opens at the thickness you last gave it there, even days
  later; a spot you have never used opens at the window's own or default size.
  Its share along the edge comes back the same way, and the blue ghost slot
  shows the size you will get. Floating windows remember their last float rect
  too.
- **In a narrow or short window**, controls may wrap and the body may
  scroll. Windows use the same thin scrollbar as the timeline: it shows only
  when content overflows and widens under the pointer. Synth, sampler, Drum
  Machine and FX chain windows scroll as one body. The MIDI monitor keeps
  **Clear** with its status and lets you scroll the log.
- The top bar's **Windows** menu lists open windows and windows you can
  reopen. It includes open plugin parameter and FX editor windows; a
  closed editor that cannot reopen from the menu is hidden. Scroll if
  the list doesn't fit. The menu also has **dock all windows / float all
  windows / reset window layout** (stock slots, sizes and un-collapsed
  headers). The same three actions are in **Settings ▸ GUI**.
- **Layout templates** (same menu): name a view, **capture** it, and one
  click later the whole arrangement — slots, sizes, tab groups, what was
  floating, what was open — is back. Delete with the little `x`. Good
  for a tracking view vs. a mixing view.
- **Top-bar menu and dock corners.** Right-click anywhere on the top bar for
  **dock corners** and everything in the **Windows** menu (the tempo box
  keeps its own automation menu). Where a side dock strip meets a top or
  bottom strip, one of them runs into the corner: each of the four corners
  (TL, TR, BL, BR) has a button per strip, and the highlighted one wins.
  Side strips win by default. Corners are picked one at a time; a pick that
  would make all four chase each other round (a "pinwheel") is greyed out
  until you change another corner. The choice survives restarts and is part
  of layout templates.
- **Ctrl+K — command palette.** One box for everything the Windows menu
  does plus every settings category: type to filter (`mixer`, `ports`,
  `reset`…), `↑`/`↓` to choose, `Enter` runs, `Esc` closes. Settings
  rows open Settings straight at that category. Scroll the results if they
  don't all fit.
- **Settings** is a window like the others: ☰ opens it over the arranger, and
  you can move it, resize it or dock it to any edge. Click ☰ again to bring it
  to the front. Close it with its `x`, with `Esc` while it floats, or with
  *hide window SETTINGS* in **Ctrl+K**. It reopens where you left it.
  Its search box and category chips filter the list: type (e.g. `theme`) or
  tap a chip; click **all** to clear the filter.
- The **theme** dropdown in the GUI section switches between dark and light. It
  opens with a search box: type part of a name, then click it. While a custom
  theme is active, that theme sets the variant and the dropdown is greyed out.

#### Synth, effect and chain windows

Any number of these can be open at once, for the same track or different ones.
Opening one never closes another. Each stays open until you close it, or until
what it shows is removed or replaced:

| Window | Closes by itself when |
| --- | --- |
| Built-in synth, sampler included | its instrument is removed or swapped for a plugin. Another built-in synth takes over the open window |
| Built-in effect editor | its effect is removed, its script is gone, or a track template replaces the chain |
| A plugin's own window, or its **PARAMETERS** | the plugin is removed or replaced |
| **FX chain** | a project with its own effects is loaded. Removing the last effect leaves it open |

- Adding, moving or muting other effects closes nothing: each window stays with
  its own effect.
- Loading a project replaces the tracks with their instruments and effects, so
  all these windows close. If you untick **Effects setup** when you import it,
  your effects and their windows stay.
- There is no command that removes a single track. Lowering **tracks:** in
  Settings only hides tracks. All their windows close; their instruments and
  effects keep their settings. MASTER's windows stay.
- If the JACK server restarts, instrument plugins load again. Their own windows
  close while they load and then open again. One you had closed stays closed.
- Applying a layout template reopens the synth and chain windows saved in it
  and can close others.
- Asking for a window that is already open brings it to the front. For a
  plugin's own window, the same click closes it.

<!-- Pins: v2500, v2520, v2620, v2630, v2650, v2670, v2700, v2730, v2780, v2820. -->

<!-- UI sweep: #611 (v593), #615 (v594), #724 (v1036), #737 (v1028), #822 (v1083). -->

**Custom themes** sit in the same GUI section: the **ui theme** combo picks
the active theme (a `<id>.theme.jsonc` file in `~/.local/share/slooper/themes`,
Windows `%LOCALAPPDATA%\slooper\themes`; `built-in` is the compiled-in look,
and the bundled `minimal` theme ships with slooper). It opens with a search
box: type part of a name, then click it. **reload** rescans the
folder; a theme that fails validation is rejected with a stated reason and the
built-in look stays active. An agent can trigger the same rescan with the
MCP tool `settings.reload_themes` ([docs/MCP.md](MCP.md)). Writing one:
[docs/THEMING.md](THEMING.md).

**The bundled `analog` theme** — the hardware-console look — sits in the
same **ui theme** combo (and is an MCP `ui_theme` choice,
`src/mcp_settings/mod.rs`): warm charcoal panels, amber accents, patch
cables between the mixer's jack plates, and console skins for the level
controls, switches, lamp and the MASTER OUT analyzer. It is compiled into
the binary (the `BUNDLED` list in `src/theme/mod.rs`, beside `minimal`),
so it is always offered — with no themes folder at all — and survives a
deleted disk copy. Everything it does is PAINT-ONLY: hit-tests, drags,
ranges, hover text and status echoes stay the base control's, and
selecting **built-in** restores the pre-theme look byte-for-byte (pin
`v338_analog_live_restyle`, `src/ui.rs`). The December 2026 overhaul
slices that shipped it:

- **Replacing skins for the console controls** (v398, PR #427): every
  fader (mix page, dock strips, master), the pan control and the REC/STOP
  lamp are fully replaced paints, not covers — a printed scale with a
  unity / centre notch, a knurled cap, lever-style mute / solo switches, a
  REC bezel with lens and armed glow. The old `ticks` overlay is retired.
- **Knob faces on every FX parameter row** (v396, PR #419): stock effect
  editors, hosted PARAMETERS windows and script `tr_slider` rows share one
  knob seam (`fxgui::param_row`, `src/fxgui.rs`) — the knob face replaces
  the slider rail / handle while the value box, label and drag stay; enum
  picker rows keep their old look.
- **MASTER OUT spectrum + meter, console treatment** (v390 tokens,
  PR #403; v397 skins, PR #424): an amber/cream level ramp on the console
  bed through the `data.*` tokens (`themes/theme_schema.jsonc`), walnut
  bezel rings, an LED-ladder mask inside the lit bars and a phosphor
  trace under the LINE curve (`skins.spectrum` / `skins.meter`,
  `src/theme/overlay.rs`). Tones and housing only: bar geometry, the dB /
  frequency mapping and the −12 / −3 dB band edges are the engine's and
  unchanged, and the VU needle no longer covers the dB scale numbers.
- **The skin engine underneath** — skins paint into the host's own layer,
  clipped to it, so nothing bleeds over a neighbouring header and a
  floating window covers them (v388, PR #399); they read the control's
  live state — `$hover` / `$active` / `$kind` / `$unity` / `$rect.*` — so
  rims brighten under the pointer and marks sit at the real unity point
  (v390, PR #404); and `skins.<kind>.paint` (up to 12 primitives,
  `SKIN_PRIM_CAP`) with `"replace": true` suppresses the base rail /
  handle paint entirely (v392, PR #412).

The piece-by-piece table — every skin and its alternate path — and the
patch-cable gestures live in [docs/themes/analog.md](themes/analog.md).

## Modifier cursors

Holding a modifier that changes what the surface under your pointer does
swaps the cursor icon, so the different behavior is visible before you
commit to the gesture. The icon returns the moment you release the
modifier — and never sticks after an alt-tab (losing window focus clears
it). A drag or right-click in progress always keeps the cursor of the
gesture itself, and surfaces with their own cursor vocabulary (the piano
roll's hover cursors, resize bars, track separators) keep those icons even
under modifiers.

| Surface | Modifier | Gesture | Cursor |
|---------|----------|---------|--------|
| Arrangement timeline | Ctrl/Cmd | wheel | time zoom |
| Arrangement timeline | Shift | wheel | horizontal pan |
| Arrangement lanes | Alt | wheel | track height zoom |
| Clip edge | Alt | drag | stretch the clip — column-resize cursor |
| Arrangement lane | Shift | drag | paint copies of the selected asset — pencil cell cursor |
| Arrangement lane | Shift + right button | click or drag | delete clips — delete (not-allowed) cursor |
| Piano roll canvas | Ctrl/Cmd | wheel | time zoom |
| Piano roll canvas | Alt | wheel | row zoom |
| Parametric EQ graph | Ctrl/Cmd | wheel | gain zoom |
| Piano roll canvas | Shift | drag | paint a line of notes — pencil cell cursor |
| Piano roll canvas | Shift + right button | drag | sweep-delete notes — delete (not-allowed) cursor |
| Mixer strip | Shift | wheel | horizontal scroll |
| Mix page | Shift | wheel | horizontal scroll |
| Automation curve canvas | Alt | place a node | snap bypass (fine placement) |

Notes: the piano roll's grid keeps its own cursors even under modifiers
(crosshair = place, hand = move, side-arrows = trim) — except the two Shift
tools above, which take over the whole grid the moment Shift is held (and
keep their cursor through the stroke): the pencil cell means "a press
paints", the not-allowed cursor means "dragging deletes". egui ships no
axis-specific zoom glyph, so time, row and track height zoom share one zoom
cursor. Clip
multi-select (Ctrl/Shift+click) and the routing popups' Shift+click
"turn a run on" carry their affordance in the hover text, not the cursor.
Hosted plugin GUIs (VST3/CLAP editors) are outside this.

**The wheel goes to the window under the cursor.** Where windows overlap,
the wheel gesture acts on the TOPMOST surface at the pointer — never on a
window stacked underneath: with a synth window over the piano roll, the
wheel over the synth acts on the synth and the roll stays put, while the
wheel over the roll's exposed part scrolls the roll. The same rule guards
the main timeline (a floating window covering the pointer blocks its
Ctrl/Shift/Alt+wheel gestures), and raising a window (clicking its title)
hands the wheel over to it on the next frame.

**Ctrl/Cmd + wheel zooms the surface under the pointer.** Over the arrangement
grid or its ruler it zooms the timeline; over the piano roll canvas (floating
or docked) it zooms the roll's time axis. Over any DOCKED window (rack,
bindings, MIDI monitor, mixer, drums, master, automation, effect chain,
synth picker) it does nothing to the timeline behind it. The gesture never
changes the interface size (that is Ctrl/Cmd + plus/minus).

**Shift+wheel pans sideways wherever the surface scrolls sideways.** Over
the arrangement timeline it pans the timeline; over the piano roll canvas
(floating or docked) it pans the roll's time axis; over the mixer it
scrolls the strips; over the drum machine, the parameter / sampler-map
panes and hosted editor frames it scrolls that pane. Docked windows own the
gesture over their own body — it never pans the timeline behind them — and
a Shift+wheel over a drum step no longer changes the step's velocity.

## The asset rack

The arranger toolbar has an optional **Audition asset** button that previews the
selected audio or MIDI asset. Right-click the toolbar to show it.

A fresh install ships a **bundled TR-808 pack** — 24 one-shots sampled
from a real Roland TR-808 (kicks, subs, snares, clap, hats, crash, cymbal
ping, cowbell, congas, maracas, three toms, rimshot, clave; provenance in
`samples/808/CREDITS.md`). It's
seeded into `~/.local/share/slooper/samples/808` on startup and is the
default rack folder until you add your own.

Folders at the top, audio under each. Drag any file row onto any lane to
place it; click a row to **select the asset** — and to **audition it**:
clicking a row plays it at the master output (an entry no longer than the
preview length — Settings → **preview length (s)**, default 5 — plays in
full, a longer one plays its first *n* seconds; clicking the row again
stops). Toggle auditioning off in the settings panel (**ASSET PREVIEW →
enable**). Auditions never feed recording or the export bus. Every row
carries a small badge: amber **AUDIO** or blue **MIDI** (`.mid` files and
recorded piano-roll/MREC takes appear as MIDI assets and render their notes
on the clip). Three buttons then act on the selected asset:

| Button | Effect |
| --- | --- |
| **Quantize** | snaps the asset's content start/end onto the current quantize subdivision grid (see [Quantize & trim](#quantize--trim)) |
| **Trim** | clips silence off the start and end (short edge fades prevent clicks) |
| **Remove** | drops the asset **and every clip that references it**, takes its slots out of every sampler key map and silences the drum pads that play it (the file on disk is untouched) |

- **Merge two assets**: click one asset to select it, then right-click
  another of the SAME kind and pick **merge into "…"**. Audio assets are
  MIXED (both buffers summed — additive, longest wins); MIDI patterns are
  layered (every note and expression event of both keeps its timing, the
  length is the longer pattern's). The result is a brand-new asset written
  into the recordings folder (`merge-a+b`; see [Recording takes](#recording-takes));
  both originals stay exactly
  where they were. Automation assets never merge (their curves bind to one
  control — two sources would fight).

- Four ticks above the rack, **audio**, **MIDI**, **automation** and
  **project**, choose which rows it lists; all are on at startup. Unticking a
  type hides its rows everywhere in the rack, also while searching. **project**
  covers the **project assets** section and the saved projects at the bottom.

- The rack toolbar groups **+ folder**, **collapse all**, **expand all**
  and the grouping toggle. **x** on a folder removes it from the rack
  (files stay on disk); **scan** re-reads it after external changes.
  Scroll the rack when its contents don't fit.
- To send new recordings to a folder or subfolder, right-click it and
  choose **use for recordings**. To go back to the default, right-click
  a top-level folder's title and choose **clear recordings target**.
- Supported formats: WAV, MP3, OGG/OGA, FLAC, M4A, AAC, AIFF/AIF — decoded
  and resampled to the engine rate on first use — plus **SMF format-0
  `.mid`** files; listed alphabetically.
- Below the folders, **project assets** lists audio that belongs to the
  current project: every take, bounce, merge, and piano-roll save the
  project committed (kept until you remove it), plus unsaved edits and files
  whose rack folder was removed. The header shows the count — **project assets (2)** — and reads
  **project assets · empty** with nothing to list, with a "no project assets
  yet" line beneath it; hover the header for what belongs here. Folder scans
  never remove an entry. The toolbar **Remove** drops an asset from the project (its clips go
  with it) and leaves the file on disk; deleting the file is a separate action
  that asks first. To move a file into a library folder, right-click it, open
  **move to**, type part of the folder's name and click the folder; `Esc` closes
  the list and moves nothing. Both lists drag. (`src/assets.rs:50` `Asset.project`, set
  by `mark_project`; filter at `src/ui.rs:34492`; PR #182 (v200) pinned the
  section, PR #337 (v339) made membership a permanent flag.)

<!-- UI sweep: #638 (v980), #734 (v1041), #804 (v1073). -->

## Clips & lanes

- **Place**: drag an asset from the rack; a ghost outline shows the landing
  spot. It snaps to the **snap subdivision** grid (grid toolbar).
- **Move**: drag a placed clip along its lane (same snap); it stays under the
  point you grabbed. Drag it **over the lane lines** to move it to another
  lane; straight up or down keeps its time. Clips on a track in
  different lanes **add together**, and child lanes always stack additively.
  Two audio clips that overlap on the same lane **crossfade** instead: the
  earlier one fades out and the later one fades in over exactly the part they
  share, in playback and in exports. A clip that paste, place or a file drop
  had to move to a child lane because its own was busy crossfades too. The
  curve is **root** (equal power) unless you pick another one in Settings →
  **CROSSFADE**, where **Auto crossfade** turns this off. Right-click the
  track head → **Clip crossfade** to give one track a curve of its own. A fade
  you set by hand stays and plays on top of the automatic one. Lines on the
  clips show both automatic fades; a fade set by hand is a shaded corner. A
  clip that follows the tempo in **Rhythm** can sound past its drawn end: the
  lines show where you hear the crossfade.
- **Paint copies**: right-click the arranger toolbar, enable **Paint** in the
  checklist, select a rack asset and click the brush icon. Press on a lane
  and drag: copies land back to back along that lane, spaced by the asset
  length rounded up to the snap grid (snap off: exactly the asset length). A
  single click places one. Occupied places are skipped, never stacked, and one
  drag is **one undo step**. **Esc** or the icon turns it off.
- **Shift paint**: with a rack asset selected, hold **Shift** and drag along a
  lane to paint the same way without turning Paint on. The cursor turns into a
  pencil cell. Let go of Shift mid-drag to pause; press it again to resume from
  the pointer.
- **Sweep delete**: with Paint on, hold the right button and drag: every clip
  the pointer crosses is removed, on any lane, and the whole drag is **one
  undo step**. The assets stay in the rack, and no asset needs to be selected.
  A right click without a drag still opens the clip menu.
- **Shift delete**: with Paint on or off, hold **Shift** and right-click a clip
  to delete it, or right-drag to delete every clip you cross, as **one undo
  step**. No menu opens and the assets stay in the rack. The cursor shows a
  not-allowed sign. Let go of Shift mid-drag to pause.
- **Quantize clips**: right-click the arranger toolbar and enable **Quantize
  clips**. Its icon moves the start of every selected clip to the nearest
  **snap** grid line; lengths stay the same and it is **one undo step**. It is
  greyed out with nothing selected, with snap off, or during a clip drag.
- **Select**: click a clip; **Ctrl + click** adds or removes clips from the
  selection; **Ctrl + A** selects every clip. A group drags sideways as one unit. **Delete**
  removes all selected placements; the assets stay in the rack.
- **Audition from the playhead**: select one audio clip, put the playhead on
  its sound and click **Play from playhead** in the row above the timeline. You hear
  only that clip, from the playhead to the clip's end, with its trim, stretch,
  gain and fades but without effects. Click **Stop audition** to stop early.
  You can also assign *audition clip from playhead* a key or MIDI button
  under Settings ▸ editing. Playback and recording continue, but you hear
  only the clip until the audition ends.
- **Child lanes**: **+** adds a lane to a track; **−** removes the last one
  (its clips go with it — base lane only ever survives). Recording or
  dropping onto an occupied base lane **opens a child lane
  automatically** instead of touching existing clips.
- **Copy & paste**: select (or Ctrl-select) clips, `Ctrl+C` (or right-click
  → **Copy clip** — with nothing selected it copies the selected rack
  asset), then `Ctrl+V` — the whole group lands on the **nearest track to
  your last click** at the playhead, snapped, trims and relative offsets
  intact, opening child lanes where needed, and the view **scrolls to the
  pasted clips**. `Ctrl+D` does both in one step: it
  puts a copy of the selection at the playhead.
- **Clear**: press `C` on the selected track, or right-click a lane and choose
  **Clear this track's clips**. Your rack assets stay untouched and
  `Ctrl+Z` brings the clips back.

## Clip trimming

Select a clip and its **edges become handles** (the outer ~6 px of each
end):

- **Drag inward** from either end to trim the clip's window on the asset.
- **Drag the head back outward past its start** to **re-expose audio you
  previously cut** — trimming only moves a window, the asset data is never
  destroyed.
- **Drag the tail past the asset's end** for a **silent extension** (render
  padding — drawn as a dark tail with an amber *original* marker where the
  real audio stops). An automation clip gets a
  [longer curve](#automation-and-value-automation) instead.
- Edges snap to the **asset's own boundaries** regardless of the grid-snap
  setting; the minimum span is one snap unit. With the grid-toolbar **snap**
  checkbox off, edges land on any single sample.
- **Hold Alt and drag an edge to stretch** the clip: all of its content plays
  over the new length, and the other edge stays put. Audio keeps its pitch,
  MIDI notes and automation curves play slower or faster. Hold **Alt** before
  you press. Only that clip changes, not its asset or other clips of it. The
  status line shows the new length while you drag, and you hear it once you let
  go. The edge snaps to the grid, and `Ctrl+Z` takes the stretch back.

## Recording takes

Press **REC** on a track (button, `R` on the selected track, or a MIDI
binding), play over the timeline, press **STOP** again — or simply let
it run to the ~60 s take cap, which auto-stops. The take then, on one
step:

1. is written as a WAV into the **recordings folder** — the rack folder you
   marked with right-click → **use for recordings**, else the primary
   folder's top sub-folder (the folder itself when it has none) — named after
   the project and track, and instantly listed in the rack like any other
   asset,
2. is placed as a clip **at the playhead position where recording started**,
   snapped to the snap grid, on the base lane — or into a **new child lane**
   when something already occupies that span,
3. is quantized automatically if **auto-quantize** is ticked.

Recording works with the transport stopped (you set the position by dragging
the playhead first, then punch in), or while the project plays. Pressing REC
starts playback from the playhead, the running take paints live in the
arrangement as a growing red ghost clip, and STOP ends the pass and the
transport together. The
metronome can keep rolling while you record — its click is output-only and
is **never** captured into a take.

**Several devices, several clips.** With more than one input device ticked
in the INPUTS list, each ticked device is captured **separately** and lands
as its own clip on the armed track, named
`project name-input device name-track name` (e.g. `Live set-Motif M2-Track 3`
for an unnamed track).
Recording the same device again appends `-2`, `-3`, …, so no take is ever
overwritten. Nothing ticked, or only one thing ticked, records one clip as
before.

**Several tracks.** With several tracks selected, REC on any of them records
all of them, each from its own ticked sources, and STOP ends them together. A
selected track with no source ticked is skipped and named in the status line.

**Count-in.** Turn on **COUNT-IN** in the top bar and pick 1, 2 or 4 bars.
REC on a stopped transport then plays that many bars of clicks first, even
with METRO off, and the take starts exactly on the downbeat.

### Preview bounce (`p`)

Tick **p** on a strip (beside **a**) and press REC: the take now
captures this track's **playback** — its whole post-effects bus, exactly
what it adds to the mix — instead of the raw input. Start the transport,
let the MIDI play through your synth + FX chain, press **STOP** (or reach
the take cap): the audio lands as a `preview-…` asset plus a clip at the
take position. This is how a MIDI performance becomes a rendered audio
clip without leaving the timeline. A preview take follows the transport
(it captures nothing while stopped) and is mutually exclusive with **a**.

### Loop record

Turn on **LOOP REC** in the top bar and the grid toolbar's **loop** toggle,
then press REC on a track with **a** ticked. Recording survives every wrap:
each pass commits as its own asset + clip stacked on child lanes, so by pass
three you hear pass 1 + pass 2 + your live input. Press STOP (or stop the
transport) to end it; the take cap ends it too. **LOOP REC** covers every
track, and the status line tells you if the loop toggle is off. It captures
the raw input like a normal take. A ~50 ms hand-off gap at each wrap is
normal — it is the asset being written between passes.

## MIDI recording (MREC)

Every strip carries **MREC** next to REC. Arm it (button, bound MIDI
action) and slooper captures every incoming MIDI message on
`slooper:midi_in` **that is not bound to an action** — your controller's
*unused* traffic becomes note data, and bound buttons never leak into the
take. Press again (or stop the transport) and the take is written as a
**`.mid` asset** into the recordings folder and placed as a clip at the
playhead, exactly like an audio take — playable by the track's synth,
editable in the [piano roll](#piano-roll), notes visible on the clip.
With several tracks selected and **mid** ticked on each, one REC press records
the same performance on every one of them.

## Instruments & synths

Each track plays its MIDI clips through its own **synth binding** (the
`♪ …` combo on the strip). A MIDI keyboard plays every **selected** track's
instrument at once (Ctrl- or Shift-click selects more than one), plus any track
armed with **MREC**. A release, sustain pedal or wheel returning to rest follows
its key to the tracks it started on, even if you change the selection first:

- **default (piano)** — a bundled **modelled piano**. It computes the sound of
  struck strings across the full keyboard and uses no recorded samples. Harder
  hits are brighter as well as louder, held notes fade out on their own, and
  the damper and sustain pedal work as on a real piano. **tone** goes from soft
  to bright. Any track without an explicit binding falls back to it.
- **drums** — a bundled analog drum kit driven straight from MIDI keys:
  kick (C1), snare (D1), closed/open hats (F#1/G#1, the open hat chokes on
  note-off), tom, crash, clap, ride, and a pitched tom on any other key.
- **Drum kit editor** — click **+ add pad** next to **stock kit**. Drop
  an audio file from your file manager onto a pad row to assign it, or pick
  one in the pad's sound dropdown: it opens with a search box.
- **pad** — a bundled warm subtractive pad (three detuned partials, slow
  filter + LFO shimmer), plays polyphonically from any chord.
- **sampler** — a bundled script that plays any rack asset pitched around a
  **root note** (the slider shows `C3`-style note names). Choose an asset in
  the **sample** picker or **drag an audio file onto its drop zone** from
  the rack or your file manager: the file is decoded,
  joins the rack, and replaces the live patch immediately, even while the
  track plays and MIDI streams in (no restart, no re-selection).
  Releasing a key now stops **that** key's note — a quick ~0.3 s release
  fade — while every other held note keeps sounding; hammering the same
  key keeps the newest note alive through the older key-ups.
- **sampler key map** — the sampler's window carries an inline **KEY MAP**
  section that spreads **up to 64 rack samples across the keyboard**: each slot gets a root key
  (the draggable block on the mini-keyboard, or the click-a-key editor) and
  every note plays the nearest-rooted sample pitched to fit. Two modes:
  **chromatic** (one sample across the whole range, pitched) or
  **split** (each slot owns the keys up to the next slot's root — a drum
  kit / multisample in minutes). Maps save with the synth setup, and the
  key map itself plays when you preview or draw notes — what you click is
  what you hear.
- **crossfades and loops** — where key zones or velocity layers overlap, the
  map blends them along an **xf curve** (linear, sine, cosine, exp in, exp
  out, or a custom curve you save as a named preset; the picker opens with a
  search box and a live shape preview sits beside it —
  [SAMPLER-XFADE.md](SAMPLER-XFADE.md)). Loop and
  trim controls for one sample live in [Editing samples](#editing-samples).
- **granular** — plays clouds of short grains from one rack sample, chosen or
  dropped like the sampler's. It has no key map: the key you play picks where in
  the sample the grains start. Loading a preset keeps the sample you picked.
  In the waveform, drag the dots to set *start %* (middle), *spray ms* (top) and
  *grain ms* (bottom); the lines and edges beside them work too.
  *scan speed* below 0 moves held notes backwards through the sample. With
  grains over 200 ms or density over 120 Hz, dense clouds are turned down and
  about 512 grains sound at once at most, shared by the notes you hold.
- **Other script synths** — use **Rescan scripts** in **SYNTHS** after
  adding a Rust script to the configured synth folder. They compile on
  first load and share the preset and parameter controls of effect scripts.
- **VSTi / CLAP instruments** — scanned instruments appear in the picker
  and play the track's MIDI clips. To scan for newly installed plugins,
  use **Rescan Plugins** in **MIXER CHAIN**.

In **SYNTHS**, any scan notice appears beside the heading. Scroll down
past the instrument list to reach the folder controls. Native synth, kit,
sampler and drum-machine windows scroll when their controls don't fit,
whether docked or floating.

<!-- UI sweep: #638 (v980), #671 (v1004), #688 (v1008), #731 (v1039), #805 (v1074), #825 (v1086), #846 (v1093). -->

**Bend range (hosted instruments)** — pitch bends from a hardware wheel
and pitch curves drawn in the roll are written in **semitones**, and a
hosted instrument whose pitch wheel changes pitch bends as far as you draw
([some don't](#pitch-curves-on-the-notes)): slooper programs
its MIDI pitch-bend sensitivity (the standard RPN 0 message) to match
and rescales the raw wheel to the same width. The **bend range** row in
the instrument's PARAMETERS window (right-click the strip's **♪ / GUI**
button → **user presets / parameters**) sets it per track: 0–24 st,
default **2 st**; **off** disables bend delivery entirely; bends deeper
than the range clamp. The range is announced on plugin load, on every
change, and just before the first bend on each MIDI channel, and it
saves with the session and project. Script synths need no setting — a
full wheel deflection is always ±12 st there.

The button on a plugin-bound track reads **GUI**: it opens (and toggles)
the plugin's OWN window — every hosted generation, VST2, VST3 and CLAP
alike (requires an X11 display on Linux; XWayland counts). Plugins without
a drawable editor say so in the status line (a CLAP without a GUI opens its
automatic parameter window); script synths keep the **sliders**
window. Any number of these can be open at once
([what closes one](#synth-effect-and-chain-windows)). Each plugin has its own
**PARAMETERS** window, with its own filter, preset name and program list. In
one, the filter, result count and help text share
one row above the parameter list and wrap if needed. On Windows, an embedded plugin editor can
scroll if it is larger than its slot. On Linux, an X11 plugin editor is
its own window, not a scrollable slot. See [PLUGINS.md](PLUGINS.md).

Turn a knob in the plugin window and press `Ctrl+Z` there to undo it.
Undo, redo, copy, cut and paste use your shortcuts from Settings, even in a
plugin text box. They act on the project, not on the plugin's own clipboard
or undo history (see [Undo and redo](#undo-and-redo)). Other keys go to the plugin. Separate dialogs keep their
keys, and a menu that grabs the keyboard can keep them too.

<!-- UI sweep: #690 (v1011), #495 (v456). -->

The preview path is the same: piano-roll and rack auditions of MIDI go
through the *selected track's* synth + chain, so what you audition is what
mixes. With several tracks selected, those previews (and piano keys) play
through all of them. The piano roll's **preview:** list shows what will sound.
A pick made there, including **default (piano)**, holds until you select a
track again; it is saved and used after the next launch until then. The
**♪ synth** button on a row opens the synth picker for that row's track and
leaves the ticks alone. On the **default** row it picks the script synth for
previews that go through no track (the row then reads, say, **default (pad)**);
a plugin instrument or a sampler needs a track, so they are not offered there. A
track with no instrument previews on the default piano. Audio samples and drum pads
still audition straight at the master output.

## Clip merging (`Ctrl+M`)

Select two or more clips of ONE kind (all audio, or all MIDI) and press
`Ctrl+M` (or right-click → **Merge into one asset**): slooper builds a NEW
asset laid out exactly as your selection sits — the span runs from the
earliest clip start to the latest clip end, overlapping content **adds**,
gaps stay **silent**, and the merged clip replaces the selection on the
earliest clip's lane. Audio merges stay audio (samples summed, per-clip
gain and fades baked in); MIDI merges stay MIDI (every note/CC/bend shifted
to its timeline position at the first clip's tempo — still fully editable
in the piano roll). Mixed selections are refused with a status message and
nothing is modified.

## Clip gain, fades & splitting

Click exactly **one clip** and a property row appears under the grid
toolbar: **gain** (dB; scales the clip — audio samples and MIDI note
velocities alike), **fade in** / **fade out**, plus clip length.
**reset** returns the clip to unity gain and no clip fades.
The row appears, changes or goes when you let go of the mouse button, so the
grid stays put while you click or drag in it.

On an audio clip, fade in and fade out are the **sample's** fades: the same
values, with the same curve pickers, as in the sample editor. A change in one
shows at once in the other, and it affects every clip that uses the sample.
`Ctrl+Z` takes back a fade change like any other edit.

A MIDI clip has no sample, so its fades belong to the clip: linear ramps,
applied sample-accurately in playback, bounce and export. Fades that an older
project saved on an audio clip still play the same way, on top of the
sample's fades. A dark triangle in the clip corner shows a clip fade, and
**reset** clears it.

A clip fade is set in percent of the sound in the clip, so 100 % always fades
over all of it. Silence added before or after the sound does not count.
Trimming the clip keeps the fade's duration and changes its percentage.

**Split** (toolbar icon) or **`S`** cuts every selected clip at the
playhead into two halves that keep playing seamlessly (the right half
continues the source at the matching offset). The playhead must be
strictly inside the clip; fades stay with the left half, and the halves
keep the selection so repeated `S` walks a long clip into pieces. This
is the standard way to place a crossfade: overlap two faded clips on
child lanes, or fade the halves around a cut.

## Editing samples

Select one audio clip and press **Edit sample**, right after its name and
length in the row above the timeline (or right-click a sample in the rack) — a
sample-properties window for that asset: **reverse**, **ping-pong**,
**fade in / fade out**, **pitch** and **bend**, and **time stretch**.
The audition button is next to the sample information at the top. In a
short window, scroll the body to reach the loop and save-as controls.

Every number has a slider and a box. Drag the slider for a quick change, or
click the box and type. The skip and cut sliders end at the length of the
sample; their boxes accept up to 60000 ms.

**Fade in** and **fade out** are percentages of the sample as it plays after
pitch and stretch: 0 % is no fade, 100 % fades over all of it, however long it
is. Projects store the length in time, so changing the pitch or stretch later
keeps the fade's duration and changes its percentage.

A fade's **curve** menu has seven presets. For any shape in between, drag the
dot on the curve in the waveform up or down: the curve follows the pointer, you
hear it as drawn, and the menu reads **custom**. Pick a preset to go back to it.
The small picture beside the menu shows the curve, here and in the clip row.

To use a custom curve again, type a name at the bottom of the menu and press
**save curve**. Saved curves are listed under the presets for fade in and fade
out, on every sample and in every project. A name that is already in the menu is
refused, never overwritten. Right-click a saved curve to delete it; samples that
use it keep their shape.

<!-- UI sweep: #602 (v589), train #639 (v596). -->

Sample edits are saved with the project. If two clips use the same asset,
both play the edited audio. Each clip keeps its own gain; changing it
affects only that clip. The original audio file on disk is unchanged.

A **loop** switch makes the sample loop, and the window then carries the
loop controls: **attack skip** and **tail cut** in milliseconds (sampler
voices start at the skip and stop at the cut) and a **seam curve** picker
that chooses how each wrap crossfades — the same shapes as the sampler's
xf curve. Loop and trim settings travel with the project and apply at once.
A rack row whose sample carries a project-side edit wears a violet **edit**
chip.

**Edit from the clip row.** With one clip selected, right-click anywhere on
the row above the timeline to choose its controls; the choice is saved. Hiding
a control never changes its value. The name and **Edit sample** always stay.

- **Clip controls** change only this clip: gain, clip fade in, clip fade out and
  the **reset** button. The clip fades play on top of the sample's own fades.
  They start hidden on audio clips; turn them on to edit fades saved in older
  projects. MIDI clips have no sample, so theirs start visible.
- **Sample tools** change the same settings as the editor window, so every clip
  that uses the sample follows. The two sample fades are on to start with. The
  others are off: reverse, pitch, stretch, envelope, loop, trims, save as new
  asset and more.

### Sampler envelope (declick)

A sample that does not start or end at silence jumps at the edge of every
note — the speaker goes from 0 to the sample's first value in one step and
you hear a click (the same at the end, or at note-off). The **envelope** row
in the sample editor ramps each note in and out to hide that step. It is
**per recording** (each sample keeps its own), applies to **sampler playback
only** (clips on the timeline are unaffected), and is saved with the project.
It is separate from **attack skip**, which moves where the sample starts.

The controls, in the window's *envelope* rows:

- **attack** — ramp up at each note start, in ms.
- **decay** — time from the attack peak down to the sustain level, in ms.
- **sustain** — the level held after the decay, 0 to 1.
- **release** — ramp out on note-off, tail cut and sample end, in ms.
- **curve** picker — the shape of the attack, decay and release ramps
  (linear, sine, cosine, exp in, exp out, log).

**Auto is the default.** A control you have not touched shows `(auto)` and
follows the sample: the attack and release are the shortest ramp that hides
the edge step (at most 5 ms attack, 10 ms release), and a sample that
already starts or ends near silence, or rises sharply through its first
samples like a drum hit, gets none, so its attack is kept. Auto decay is 0,
sustain 1 and the curve linear (no audible decay stage). Moving a control
sets that one value; the **auto** button returns all five to automatic.

**apply to all** copies the five envelope values (including any left on
auto) onto every other recording in the project, overwriting their own
envelope settings; their fades, pitch, loop and trims are untouched. It asks
first — the confirmation names how many recordings it will change and the
values it will copy. One `Ctrl+Z` puts every recording's envelope back. The
button is greyed out when the project has only one recording.

## Piano roll

The ruler above the grid has a **start marker**. Click or drag it, then press
**Preview** or `Space` to play from there.

The grid toolbar's **♫ Piano roll** opens a full-window MIDI note editor.
**With a MIDI clip selected (or a MIDI asset picked in the rack) it opens
THAT for editing** — save overwrites the asset in place and every clip
using it updates. Otherwise it starts a fresh pattern you can save as a
new asset:

- **Draw** notes on the snap grid (click), drag bodies to move, **drag the
  note edges** to resize (arm-on-press, like grid clips), **Ctrl/Cmd**-drag a
  marquee box to select, **Ctrl/Cmd**-click for groups, **Ctrl + A / C / V**,
  Delete removes. Note placement follows the grid-toolbar **snap** setting
  (off = any sample).
- **Note length** — a click places a note as long as the last one you placed,
  with snap on or off, and also after a restart. Drag sideways while drawing,
  or drag a note's edge later, to set a new length. Before you have placed
  anything, a note is one snap step long, or a quarter note with snap off. A
  clicked note stops early where the next note on the same pitch starts.
- **Resize several notes** — select them, then drag the start or end of one.
  Every selected note gets longer or shorter by the same amount. They all stop
  when one of them reaches the shortest length (one snap step) or the start of
  the pattern. Dragging the edge of a note that is not selected changes only
  that note.
- **Paint a line of notes** — hold **Shift** and drag with the left button,
  or click the **Paint notes** pencil on the piano roll's own toolbar, the
  icon row above its controls (right-click that row to show or hide its
  tools). With the pencil active, drag without Shift. Click it again to
  return to normal drawing; hiding it also turns the mode off. In either
  case, the row is
  locked to the one you pressed on, and one note lands on every snap step
  the pointer travels across (each note is one step long, at the
  roll's **vel** setting; with snap off the step is a sixteenth). Steps that
  already hold a same-pitch note are skipped, and dragging back over your own
  stroke adds nothing. Each new note sounds as it lands, and the whole stroke
  is **one undo step**. The cursor turns into a pencil while the tool is on
  (icon or Shift), and `Esc` in the focused roll turns the icon off. This replaces the old Shift-click range select — **Ctrl/Cmd** is the
  only select modifier now.
- **Toolbar modes** — **Paint notes**, **Select**, **Erase** and **Pitch
  curve** at the start of the icon row change what a plain left press on the
  grid does. Only one is on at a time. Click its icon again, press `Esc` or
  hide the icon to return to normal drawing. The pointer shows which mode is
  on, and the Shift, Ctrl and Z gestures work the same in every mode.
  - **Select**: drag a box over empty grid to select the notes it touches,
    with no Ctrl. Click empty grid to clear the selection. Notes still move
    and resize as usual.
  - **Erase**: click a note to delete it, or drag to delete every note you
    cross. Each stroke is one undo step, and the status line counts the
    notes. It is the sweep-delete below on the left button.
  - **Pitch curve**: drag across a note to draw its
    [pitch curve](#pitch-curves-on-the-notes) without holding **Z**. The
    velocity lane keeps its own mode.
- **Sweep-delete** — hold **Shift** and drag with the **right** button: every
  note the pointer crosses is deleted (the stroke is checked along the whole
  path, so a fast flick cannot skip a note), as one undo step; the cursor
  shows a not-allowed sign and the status line counts what went. A plain
  Shift + right-**click** (no drag) still removes just the note under the
  pointer — or just its pitch curve first, if it has one. In the legacy glide
  strip the same sweep deletes glides. A plain right-click still opens the
  note menu, except on a [pitch-curve point](#pitch-curves-on-the-notes).
- **Velocity lane** — along the bottom of the note grid every note is
  mirrored as a bar (height = velocity): drag a bar to set that note's
  velocity; selected notes highlight gold. The bars always map the FULL
  0–127 velocity range onto the lane — resizing is the only velocity-view
  configuration. The lane's height is user geometry: drag the seam at its
  top edge (the resize handle) to give the velocity bars more — or less —
  room; the height persists with your settings.
- **Velocity curve draw** — the piano roll's icon row carries a **Velocity
  curve** toggle (lit = curve mode, unlit = bars; saved with your settings;
  hover says which mode is on). Click it again, hide the icon or press `Esc`
  in the focused roll to return the lane to bars. In **curve**
  mode the pointer carries the icon's bars and curve; drag across the lane to draw ONE freehand curve (a gold polyline while
  you drag); on release every bar under the stroke snaps to it — each bar's
  value is the curve's height at the bar's horizontal **midpoint**
  (start + length/2), interpolated between your drawn samples, rounded and
  kept within 1–127. Bars outside the stroke's horizontal extent are left
  alone; with notes selected, only the selected notes are set, and the
  status line says so ("3 of 7 bar(s) under the stroke set · selected notes
  only — Ctrl+A or deselect for all"). The whole
  stroke is **one undo step** (Ctrl+Z). Hold **Z** while dragging in the lane
  to draw a curve without switching the toggle (the crosshair cursor tells
  you the lane is in curve mode). In **bars** mode the lane works exactly as
  before.
- **Preview** routes through the selected **track** (or the one picked in
  **preview:**) — its synth *and* its
  effects chain — and fires as soon as a new note lands. Hold the note
  (mouse down) for as long as you want: the preview is an independent
  headless voice, it never starts the transport, never feeds the track's
  live synth, and goes silent when you release (or stop the
  playback preview) — no stuck notes, ever. A quick click still sounds for a
  tenth of a second, so it is never too short to hear.
  A note you place, paint, click or drag previews at its own velocity; the
  piano keys at the left of the roll play at 100.
- The icon row has a button for each note command; every one is listed under
  [Piano-roll toolbar](#piano-roll-toolbar). The controls row below it
  carries **preview** (reads **STOP** while auditioning), **clear**, and
  **save**.
  The pattern has no length control — it ends at the last note's tail. The
  status shows `notes · seconds · bpm` — the tempo **is** the metronome's;
  change the bpm up top and the roll follows.
- **Same-pitch notes never overlap** (a `.mid` file cannot hold two
  overlapping notes of one pitch): when a **paste**, a **move/resize** drag, an
  **octave nudge** or the `midi.note.set` MCP tool lands a note on top of
  another note of the same pitch, the note that starts **later wins** and the
  earlier one is **trimmed** to end where it starts (two notes starting on
  the same tick collapse to the newest). The status line says so —
  `trimmed 1 overlapping C3 note` — so what you see and hear is exactly what
  a save + reload gives back.
- **save** on a fresh pattern writes `roll.mid` (unique name) into the
  **primary folder**, adds it as an asset, and places a clip on the
  playhead of the selected track. On an **opened asset** it overwrites that
  asset's file in place — no new asset, no new clip.
- Scrolling: the wheel scrolls the keyboard (up = higher notes). To trim
  velocity, move the pointer onto a note, then wheel up or down. The
  toolbar's **vel** setting is the change per full notch (small wheel or
  touchpad movements add up). A note that scrolls under a still pointer
  does not start a velocity edit. **Ctrl + wheel** zooms time, **Alt + wheel**
  zooms rows — the same as the two **zoom time** / **zoom rows** sliders
  in the roll's toolbar. With the roll stacked under another window, the
  wheel goes to the topmost surface under the pointer — see [the wheel
  routing rule](#modifier-cursors).
- The roll scrolls when its contents don't fit. If toolbar controls run
  off the right edge, drag the horizontal scrollbar to reach them. The
  roll takes keyboard focus when clicked. While it holds focus,
  main-window shortcuts (Space included) don't fire; the title-bar **X**
  closes just the roll.

### Piano-roll toolbar

The icon row at the top of the roll, in order. Hover a button for its key,
or for the reason it is grayed out. The keys work while the roll has focus.
**Right-click the row** to choose which buttons it shows; the choice is saved.

Shown by default:

| Button | Key | What it does |
| --- | --- | --- |
| **Paint notes** | – | mode: drag along a row to paint a line of notes. Same as `Shift`+drag |
| **Select** | – | mode: drag a box over empty grid to select notes. Same as `Ctrl`+drag |
| **Erase** | – | mode: click a note, or drag across several, to delete them. Same as `Shift`+right-drag |
| **Pitch curve** | – | mode: drag across a note to draw its [pitch curve](#pitch-curves-on-the-notes). Same as `Z`+drag |
| **Cut notes** | `Ctrl+X` | move the selected notes to the note clipboard |
| **Copy notes** | `Ctrl+C` | copy the selected notes to the note clipboard |
| **Paste notes** | `Ctrl+V` | paste the note clipboard at the roll's playhead, in any track's roll |
| **Duplicate notes** | `Ctrl+D` | place a copy of the selected notes right after them |
| **Delete notes** | `Delete` | delete the selected notes, or the selected legacy glide. A selected pitch-curve point goes first |
| **Undo** | `Ctrl+Z` | undo the latest change, whichever window it was made in: [what it covers](#undo-and-redo) |
| **Redo** | `Ctrl+Y` | redo the latest undone change |
| **Select all notes** | `Ctrl+A` | select every note |
| **Deselect notes** | `Esc` | clear the selection. The button leaves an active mode on; `Esc` turns the mode off first |
| **Quantize notes** | – | snap every note's start to the nearest line of the grid toolbar's **quantize** setting (ties round up), and its length to the nearest step, never below one |
| **Velocity curve** | – | switch the velocity lane between bars and drawing one curve across many notes |

Hidden by default:

| Button | Key | What it does |
| --- | --- | --- |
| **Invert selection** | – | swap selected and unselected notes. With none selected, it selects them all |
| **Nudge notes earlier** | `ArrowLeft` | move the selected notes one snap step earlier (one tick with snap off) |
| **Nudge notes later** | `ArrowRight` | move the selected notes one snap step later (one tick with snap off) |
| **Transpose down** | `ArrowDown` | move the selected notes one semitone down |
| **Transpose up** | `ArrowUp` | move the selected notes one semitone up |
| **Octave down** | `PageDown` | move the selected notes an octave down |
| **Octave up** | `PageUp` | move the selected notes an octave up |
| **Split notes** | – | cut the selected notes at the roll's playhead, or every note it crosses when none is selected. Each half keeps its part of the pitch curve |
| **Join notes** | – | make one note out of the selected notes of each pitch, from the first start to the last end, with the first note's velocity and pitch curve. A pitch stays as it is when an unselected note of that pitch lies between them |
| **Legato** | – | make each selected note, or every note when none is selected, end where the next one starts, or at an unselected note of the same pitch if that comes first. The last notes keep their length |
| **Zoom to fit** | – | zoom and scroll to the selected notes, or to all of them. Changes no notes |

Note edits can be undone after you close the roll, as long as you saved them:
undo then changes the saved pattern. Closing the roll without saving discards
the edits made since the last save, along with their undo steps.

The roll's playhead is the start marker while stopped, and the moving bar
during a preview. The keys in both tables are defaults you can change in
Settings, except `Esc`, `PageUp` and `PageDown`.

### Pitch curves on the notes

Every note can carry its own **pitch curve** — a glide drawn right ON
the note body, no separate lane to discover:

- **Draw**: hold **Z** and drag across the note, or turn on **Pitch curve**
  on the roll's toolbar and drag without the key. The stroke becomes the
  curve — along the note's length in time, cents off the note's row in
  height. It starts where you press and ends where you release, in either
  direction. Release the stroke over **another note** and the slide lands
  exactly on that note's pitch: an 808-style note-to-note slide in one
  gesture.
- **Redraw a part**: zoom in and draw over the part you want to change.
  Only the curve between press and release changes; the rest keeps its
  shape. Press within 4 pixels of the curve to start exactly on it. Moving
  back takes the end of the stroke off again.
- **Draw mode** (the roll's top config row): **continuous** (the default)
  commits the stroke as a *smart fit* — the fewest points that stay within
  4 cents of what you drew, each with its own curvature; **simple** commits
  exactly ONE segment carrying the best-fit curvature. The choice is
  remembered, and a note with a curve draws its bar bent along it.
- **Edit**: select the note and its **control points** appear as dots
  (±2 octaves of deflection) — drag a dot; **Shift**
  snaps its time to the grid, **Ctrl** snaps its pitch to 100-cent
  steps. **Alt + Z** + drag warps the whole curve's magnitude at once.
- **Add a point**: **double-click** the note. The point lands on the curve
  at that time, ready to drag; a note without a curve gets a flat one.
- **Remove a point**: **right-click** its dot, or click the dot and press
  **Delete** (or Backspace). The note stays. The first and last points
  can't be removed; clear the curve instead. `Ctrl + Z` undoes
  either change.
- **Shape a segment**: grab a dot and a **curve type** selector (straight /
  settle / rush) pops up in the roll's toolbar row. The
  **wheel over the dot** — hovering it or HOLDING it — changes the
  **curvature amount** of the segment that arrives there, ±0.1 per notch
  from **−2** to **+2**. At +2 the pitch jumps almost instantly at the
  start of the segment, at −2 almost instantly at its end. Up to ±1 the
  shapes match the automation manager's nodes, which stop there.
- **Clear**: **Shift + right-click** clears just the curve and keeps
  the note (the note's right-click menu offers the same).
- **You hear what you drew**: every commit bakes the curve and
  re-auditions the note once through the track's synth + chain. The
  curve travels with the note on move / clone / resize, and feeds
  playback, the roll preview, MIDI export, and every instrument kind —
  scripted synths, VSTi and CLAP alike. A two-point curve is exactly
  the old straight glide, to the bit.
- **Known limitation**: in playback and previews, hosted plugins receive a
  curve as MIDI pitch bend. An instrument that uses the pitch wheel for
  something else does not change pitch. Delay Lama, for example, changes its
  vowel. An **export** bends each note's sound instead, so it follows the curve
  on these instruments too and can sound different from playback. If slooper
  cannot open a second copy of the plugin for that, the note is exported
  without its bend. <!-- Pins: v2380_*. -->
- **Legacy glide strip**: glides drawn in the old separate lane
  migrate onto their notes automatically on load. The strip itself
  only appears for a recorded pitch wheel (below) and for projects that
  still hold glides drawn in *gaps* (no owning note) or in chains — those
  keep baking and playing exactly as before, never silently rewritten.
  Select a legacy glide to see its numeric
  controls in the toolbar. Press **Delete** with the glide selected and
  no notes selected, or **Shift + right-click** the glide to remove it.
- **Recorded pitch wheel**: a wheel ride from a MIDI take or an imported
  file shows in the same strip, labelled *recorded pitch wheel*. It plays and
  saves exactly as recorded, separate from the curves on the notes. Inside a
  note that has its own curve, the curve plays instead. Drag a dot to turn the
  whole ride into glides you can edit. **Shift + right-click** the line to
  delete it. A ride on several MIDI channels (MPE) plays but is not shown.

<!-- UI sweep: #481 (v447), #486 (v452), #496 (v463), #508 (v505). -->

Design record and engine details: [SAMPLER-PITCH.md](SAMPLER-PITCH.md).

### Microtonal tuning

**Settings ▸ Tuning** sets the **octave divisions (EDO)** — 1 to 128 equal
steps per octave, 12 being the standard keyboard — and the **root note** the
ladder starts on. Piano-roll rows, the sampler's key map, status lines and
the MIDI monitor then read in that tuning: rows that coincide with 12-EDO
keep their note names, the others show the nearest note plus the cents
(`C4+50c`), dimmed. Script synths, the drum kit, the sampler and hosted
plugins retune to match. Chords are in tune on hosted plugins too, unless a
plugin plays different sounds on different MIDI channels
([details](PLUGINS.md#non-12-edo-on-hosted-plugins-v401)).
**A4 reference** sets the pitch of A4, 440 Hz by default; every note retunes
as you change it. A **notation font pack** — a font plus an optional
`pack.toml` under `edo-fonts/<name>/` in the data folder — can be bound per
EDO to draw its own glyphs on the key labels.

**The bundled 24-EDO pack.** Slooper ships a notation pack for 24-EDO:
`24edo-standard`, a subset of the Bravura SMuFL font (SIL OFL 1.1) carrying
the two standardized quarter-tone accidentals — a **half-sharp** (slashed
sharp) for the step 50 cents above an anchor and a **half-flat** (reversed
flat) for the step 50 cents below one. At 24-EDO the pack is bound by
default: intermediate rows paint the glyph next to the anchor name (`C4` +
half-sharp), anchors keep their names, and every other EDO is untouched.
Settings ▸ Tuning lists it with a **(bundled)** marker; picking
**(default)** unbinds it — that choice is explicit and sticks (the default
only fills an EDO you have never chosen). The pack is re-seeded into the
data folder at boot when missing, but a pack you placed there yourself
under the same name is never touched; to customize, copy the folder to a
new name and edit the copy. Bring your own pack the same way: a folder
with a `.ttf`/`.otf`/`.ttc` font and an optional `pack.toml` (`edo = N`,
then `glyph = <cents> <chars>` lines keyed by the residual cents the label
builder reports — see the bundled pack's manifest for a working example).
The font's OFL license text ships inside the pack folder and beside the
notices in every release artifact.

## Automation and value automation

**✎ Automation** on the grid toolbar opens the automation manager — a
curve editor driving any automatable control (track volume, pan, sends,
plugin/effect parameters, grid tempo, …). Pick what it drives in the
**target** dropdown: it opens with a search box, so type part of the name and
click the match; `Esc` closes it and changes nothing. **Select value…** and
**draw mode** are in the row above it. If the window is too short,
scroll the body to reach the controls below the curve. Use the title-bar
**X** to close the window. When choosing a track's volume as the target,
click its volume fader in the picker.

<!-- UI sweep: #554 (v583), #562 (v584), #582 (v587). -->

- With a red **automation clip** selected (or an AUTO asset picked in the
  rack) it opens THAT curve; otherwise it starts a fresh one, and **save**
  creates a new asset + clip. The status line names the raw target id on
  every edit, so you always know what a curve drives.
- **Right-click any automatable control** (sliders, knobs, the grid tempo
  box) to record movement into a curve or create one from scratch; the
  manager's node canvas lets you add/move/delete points, snap, and shape
  curvature — every gesture echoes with the target named.
- **Edited curves belong to the project.** Editing a curve from a library
  folder, in the manager or in the grid, turns it into this project's own
  asset: it is listed under **project assets**, its clips stay linked, and the
  library file is not changed. Save the project to keep the edit.
- **Make a curve longer**: drag the right edge of its clip past the end and let
  go. The curve keeps its points and holds its last value; click the new part to
  add more. Take the edge above or below the last point, since a drag on the
  point moves the point. `Ctrl+Z` takes the clip and the curve back together.
  Other clips of the same curve keep their length. If one of them repeats the
  curve, the dragged clip gets its own copy; a clip that already repeats its
  curve goes on repeating.
- **Draw a curve**: hold **Z** and drag across the canvas. **draw mode**
  decides what the stroke becomes: *simple* is one curve point, *continuous*
  is a multi-point curve that follows it. `Ctrl+Z` undoes the stroke.
- **Undo** works on curves as on everything else: `Ctrl+Z` takes back the latest
  change, wherever the pointer is. Saved curve edits can still be undone after
  you close the window. Closing without saving discards the edits.
- **Curve type & amount per node**: select a node (node 2 or later) and
  a **curve type** strip pops up at the bottom of the window —
  **straight / settle / rush** presets for the segment arriving at that
  node. Fine-tune the AMOUNT by scrolling the **wheel over the node** —
  or **holding the node and scrolling** — in **±0.1** steps across
  **−1…+1** (±1 are the classic slow/fast cubic curves); double-clicking
  a node cycles the same three types. (This is the v264 companion to
  the continuous curvature: the named types ARE documented curvature
  values — straight `0`, settle `+0.75`, rush `−0.75`.)
- **MIDI-to-value bindings** map a controller knob or button onto a
  project value (e.g. a hardware fader → track volume, a pad → mute).
  Open the dockable **MIDI bindings** window (Windows menu or Settings →
  GUI). The **bind to** dropdown and the **bind knob…** or **bind switch**
  button are above the bound controls. The dropdown opens with a search box:
  type part of a target's name and click the match; `Esc` closes it and
  changes nothing. Knobs read the raw 0–127;
  switches toggle. Scroll to reach bound controls that don't fit in the
  window. Each bound row carries **relearn** and an **✕** to unbind. These
  bindings save with the project, separately from global action bindings.

<!-- UI sweep: #615 (v594), #737 (v1028). -->

## Transport & playhead

- **PLAY/STOP** (top bar, or `Space`, or bound MIDI) runs **everything**
  from wherever the playhead is, and stopping **holds the position** —
  start and stop at any point of the project, like a DAW.
- **The playhead is not capped.** It can be placed anywhere on the
  timeline, including past the last clip or the project end (the grid
  keeps extending as it moves). Only a very large sanity bound limits
  position.
- **Drag the playhead**: click or drag anywhere on the **ruler** (always
  pinned above the tracks) or on any lane's empty grid to scrub — the
  movement area spans every track's grid in aligned columns; the whole view
  follows. The red line + position readout
  (`bar.beat`, following the project's time sections) always show where you
  are, running or not.
- **Back to the start:** drag along the ruler past its left edge. The
  playhead stops at that edge, which is the start of the project unless the
  timeline is scrolled. With **snap** on, less than a 32nd note from the start
  (at the tempo there) also counts as the start. Anywhere else the playhead
  stays exactly where you drop it. `Home` also jumps to the start when no clip
  is selected and looping is off.
- **FOLLOW** (top bar) scrolls the timeline to keep the playhead in view
  during playback. Turn it off to pan freely.
- **Looping** (grid toolbar): the **loop** toggle plus a mode dropdown,
  greyed while looping is off. The dropdown opens with a search box: type part
  of a mode's name, then click the match.

  | Mode | Behaviour |
  | --- | --- |
  | **current longest** (default) | wraps at the end of the longest playing clip — the classic looper feel |
  | **whole song** | wraps at the project end |
  | **area** | wraps between a **start and end handle** shown on the ruler as **bright yellow bars** (default bar 1 → bar 2) — grab either one anywhere on the ruler, snap subdivision respected; **Reset** snaps them back |

  With looping off the transport does **not** stop at the end of the
  project: it rolls on past the last clip (silence, with the grid still
  extending) until you press STOP. Loop modes wrap the playhead back to the
  start of the loop region when it reaches the region end.
- **Zoom & scroll**: **Ctrl + mouse wheel** zooms the timeline (~12 % per
  notch, same state as the grid-toolbar zoom slider), **Shift + mouse
  wheel** pans horizontally, plain wheel scrolls the track stack
  vertically (over the mixer in either layout, **Shift + wheel**
  belongs to the mixer's own scroller instead).
  (These gestures are intercepted at the top of the frame — egui's own
  Ctrl+wheel interface zoom is pinned back to the GUI-scale setting every
  frame.) The zoom slider is **logarithmic**: at the far-left floor
  (3 px/s) a maximised window shows ~100 measures, the default sits near
  the slider centre, and the right end edits at the sample level.
- **Resize a track**: drag the **separation bar** under it. Until you do, a
  track is just tall enough for its mixer controls to sit at their normal
  spacing, or taller if it has three or more lanes. Only that track
  changes; its lanes (parent + children) always share the height equally, and
  adding or removing a lane does not change a height you set. A track can go
  down to 1 pixel; the bar under it stays, so drag it down to get the track
  back. On short tracks, text and controls that no longer fit are left
  out. Heights are saved with the project.
- **Play all / Stop all** are also separate MIDI/keyboard actions
  (`MidiAction::PlayAll` / `StopAll`) — `Space` toggles, `StopAll` always
  parks. Per-track **play gates** (on/mute) and per-track
  record/clear bindings keep working the same while the global transport
  runs.
- A bare **metronome** (METRO clicked on, transport stopped) ticks on its
  own free-running grid **without moving the playhead or sounding any
  clips** — a click track to play along to. Only the transport advances the
  playhead; transport stopped freezes it, metro running or not. Starting
  the transport while the metro runs simply aligns both clocks.

## Metronome & grid

The metronome **defines the project grid**: **bpm** (20–300, default 120),
**beats/measure** (1–16), and **subdivision** all come from the transport
bar (both numbers are editable text boxes — type and press Enter; `Ctrl+Z`
takes the edit back), and the
ruler/bar numbers/quantize/snap grids all derive from them. Click **METRO**
to start the click (the button lights up while running; click again to
stop).

- Three tones: high = downbeat (beat 1), mid = quarter notes, low = chosen
  subdivision.
- Activation always starts the click on the current grid line; subdivision
  changes are picked up at the next quarter note.
- The click goes to your **outputs only** — never recorded.

### Time sections

A project can change tempo and time signature at any bar:

1. Put the playhead where the change should start and click **+ time** in the
   top bar. The section starts at the nearest bar and begins as a copy of the
   one it splits.
2. Click its marker on the ruler to set the tempo, the beats per bar and the
   beat value (1/2, 1/4, 1/8 or 1/16), or to remove it. The bpm and beat
   boxes in the top bar edit the section the playhead is in.

Bar 1 always has a marker, which sets the project's starting tempo. The grid,
snap, metronome, position readout and hosted plugins follow the sections, and
`Ctrl+Z` undoes a change.

**Clips across a tempo change.** Right-click a clip and click **Follow
tempo** to switch it between two modes:

- **Time** (the default) — the clip keeps its place and plays at its own
  speed.
- **Rhythm** — the clip keeps its beat position and length, and stretches to
  stay on the grid.

## Quantize & trim

Quantization is always metronome-based — no time-signature maths, no mode
checkbox. On the grid toolbar:

- **quantize** dropdown — the subdivision the *content* snaps to (quarter,
  eighth, triplet, sixteenth, triplet-eighths, thirty-second), plus any
  **custom fractions** you have saved (see below). It opens with a search box:
  type part of a name, such as `trip` or `1/7`, then click a match. Choosing one
  moves nothing by itself.
- **snap** checkbox + dropdown — the grid *clip placement*, drags, and
  piano-roll note editing follow. Untick the checkbox and snapping turns off
  completely: everything lands on **any single sample** (the dropdown
  greys out, with an *off: 1 sample* hint). The timeline also draws the
  snap grid: at sub-beat settings a third, clearly **dimmer** hairline tier
  marks every snap step (ruler and lanes) — line brightness runs
  **measure → beat → subdivision**; the tier vanishes when snap is the
  plain quarter note (the beat line already is the grid), when snap is off,
  or when zoomed out so far the steps would crowd. The dropdown opens with a
  search box: type part of a name, such as `trip` or `1/7`, then click a match.
- **Custom fractions** — below the list, both the **quantize** and the
  **snap** dropdowns carry an entry row: a fixed **1**, a **/**, a small
  text field and **save**. Type the denominator N (a whole number, 1 to
  1024) and press **Enter** or click **save** to add `1/N` of a whole note
  (`7` = a seventh of a whole note) and select it. Anything else — empty,
  `0`, letters, a sign, a decimal point, more than 1024, or a step shorter
  than one sample — is refused with a status message and nothing changes.
  Typing a value a built-in already is (e.g. `16`) just selects that row.
  Saved fractions are listed (smallest N first, up to 32) in EVERY snap and
  quantize dropdown — the grid header's, the **piano roll's** snap dropdown
  and the **automation manager's** snap dropdown all carry the same list and
  the same entry row, so a fraction saved in one shows in the others the
  next time you open them, and survives restarts. The roll's snap dropdown
  is the header's snap (one setting): the roll's note steps, paint and
  arrow-key nudges all use the selected fraction; the automation manager
  keeps its own pick and nudges/snaps its nodes by it. Picking a built-in
  row switches back to it. While a custom snap is on, the timeline draws its
  grid lines like any other snap step. (The metronome click subdivision keeps
  the six built-in rows.)
  To remove a saved fraction, click the small **×** beside it in either
  dropdown: it disappears from every selector and from your settings, and any
  selector that had it picked falls back to its built-in row (with a status
  message). The six built-in rows have no × and cannot be deleted.
- **auto-quantize** — every fresh recording is quantized on the way into
  the rack.

On the selected asset in the rack, **Quantize** trims/extends the take to
the surrounding grid: the cut snaps to the nearest subdivision multiple,
refined to the nearest zero crossing (±5 ms) with a short seam crossfade so
it stays click-free. **Trim** finds the first/last sample above a small
threshold and cuts the silence off both ends (with tiny fades). Both edit
the asset in place, so every clip referencing it follows, and `Ctrl+Z` takes
either one back. The settings already heard in the result (reverse, pitch,
stretch, fades) go back to their defaults; loop, trims and envelope stay. (Per-*placement*
windowing lives on the clip — see [Clip trimming](#clip-trimming).)

## Projects: save & load

- **Ctrl+S** saves. The first save of a session opens a **name prompt**;
  after that the same key saves straight into
  `<projects folder>/<name>.slooper`. **Ctrl+Shift+S** always re-asks
  (save-as). The **Save** button mirrors the key; **Save as** opens the
  prompt. Use the **X** in the **Save Project** title bar to close it
  without writing a file.
- **Load** lists every project in the projects folder, newest first.
  Scroll the list when it doesn't fit. Clicking a project asks first
  (**Load project?**): *Load* proceeds, *Cancel* (or `Esc`) keeps your
  current session untouched, and when your session
  already has a name a one-step **Save current & load** saves it before
  loading. Saving a session under a name that is already a DIFFERENT
  project file asks before overwriting (with a remembered *Never warn
  again*); saving over your own loaded project never asks. Then it asks
  **what to import** (v42): the arrangement (tracks,
  clips, assets) always travels, and checkboxes pick the setup slices —
  **main instruments**, **synth setup** (patches + slider values), **MIDI
  bindings**, **mixer levels**, **effects setup** (chains), **drum
  machine**, and **tempo/meter/grid**. Unticked slices keep whatever the
  session has. MIDI bindings only import when they actually land: an FX
  parameter binding needs that chain slot present (import the effects
  first, or the binding is skipped and the status line says how many), a
  synth-parameter binding needs an instrument on that track. Unsaved
  changes are lost, so save first.
- The **projects folder** is a setting (☰ settings → Projects): default
  `~/slooper-projects` (Windows: `%USERPROFILE%\slooper-projects`),
  changeable/browsable.
- A `.slooper` file is a small versioned JSON document: grid settings,
  quantize/snap, per-track mixer + **chain** + **synth binding**, clip
  trims, the whole track/lane/clip arrangement, and the asset table.
  **Audio is never embedded** — assets reference WAV/MIDI files. At save
  time, derived/edited assets are written into
  `<projects folder>/<name> audio/`, and a moved or renamed file is
  re-found by file name inside the project's audio folder or the rack
  folders when loading.
- If a file is **missing or cannot be read**, its clips stay in place but are
  silent, and the status line names it on load and on save. The project still
  saves and remembers the file: put it back and load the project again to hear
  it.

<!-- UI sweep: #647 (v988), #730 (v1038). -->

## Master out & loudness

The **MASTER OUT** window (top bar ▸ Windows ▸ *Master out*, or `Ctrl+K`
→ "master") is the one place for the session's master section — the mixer
dock deliberately carries no master controls of its own:

- **FX · N — the master chain**: opens the MASTER channel's chain
  window. Every track routed to MASTER contributes its post-fader
  output, and that sum passes through these effects *before* the master
  fader — a master EQ for cutting a universal noise floor or tuning the
  mix for a room. Script effects only; an empty chain passes the mix
  through untouched (bit-identical to releases without it);
- **master volume** (−∞…+6 dB);
- **peak L / R** meters in dBFS with sample-peak hold and a red clip LED
  that lights on any full-scale sample;
- **BS.1770-4 loudness** readouts — momentary, short-term, integrated
  **LUFS** plus **LRA** — the same measurement basis as dedicated loudness
  meters, so you can check a mix against a streaming target before export.
  The **reset I** button below these readouts restarts the integrated
  loudness and LRA measurements and clears the clip LED;
- a **real-time spectrum viewer** (log-frequency, equal-width bars,
  post-master-gain) for spotting build-up and holey EQ at a glance; a
  **points / line** switch above it (also in Settings) draws bars or one
  smooth line;
- **spectrum inspect tools** — hold **left click** anywhere on the
  spectrum to read the **frequency** at the cursor and the **current
  level** (dBFS) at that reading, with the **dominant frequency** of the
  current frame in the panel corner; the **keep peaks** checkbox on the
  row above the spectrum (next to the points / line switch) arms
  **peak hold** — an amber trace that permanently keeps the loudest
  reading at every frequency (no decay; bar caps in points mode, one
  curve in line mode) until you untick it, and the **clear** button
  beside it wipes the held readings **without** turning the mode off;

The window docks (right edge by default), floats, and tabs like every
other window, and it folds its meter column gracefully when shrunk.

## Export

**Export** (top bar, `E`): render **one track** (its clips mixed, then
vol × gain × chain × pan), **every track** (one file per track — pick a
destination *folder*; each track with clips becomes `track-<N>` at the
full project length, empty tracks skipped), the **whole project** (every
track summed through its chain, then through the master channel's chain —
the exact signal the speakers get; per-track and selection exports skip
that chain), or the **current selection** — just the
selected clips, bounced **time-aligned** with the first clip at sample 0
— as:

Rendering follows the live signal path exactly: a track's clips sum
(post-trim), its effect chain runs **once across the whole exported span**
— delay/reverb tails ring through gaps and past the last clip, sidechain
sends duck like in the preview — and the result is panned into the mix. A
selection export cuts at the selection edges.

Automation clips for track volume, gain, pan and mute, for the master volume,
and for instrument and effect parameters play in every export as they do in playback: from the clip's start,
repeating inside a longer clip, and holding the last value after it. Before the
first clip of a control, the value you set by hand applies. A selection export
uses only the automation clips you selected. The master fader itself is in the
file only when an automation clip drives it.

A tempo curve also plays in exports as it does in playback: synced effects and
plugins follow its tempo. Clips and notes stay where they are on the timeline,
so the file is as long as without the curve.

| Format | Notes |
| --- | --- |
| WAV | 16-bit PCM, built in |
| FLAC | built in |
| MP3 / OGG | requires `ffmpeg` |

The **Export** dialog groups the destination field and browse button
on one row. The destination dialog suggests the project name; changing
the format changes the file extension at save automatically. The **Format**
dropdown opens with a search box: type part of a name, then click the format.
`Esc` closes the list and changes nothing. Scroll the
Export window if its controls don't fit. To leave without rendering,
click the title-bar **X**.

<!-- UI sweep (file dialogs): #647 (v988), #721 (v1031), #730 (v1038). -->

## Undo and redo

`Ctrl+Z` takes back the latest change, whichever window it was made in.
`Ctrl+Y` or `Ctrl+Shift+Z` brings it back. There is one history for the whole
project, and it works from the main window, the piano roll and a plugin's own
window. A drag, a typed value or a preset load is one step. slooper keeps the
last 100 steps.

**Undo covers:**

- **Clips and tracks**: every clip edit, child lanes, clearing a track, track
  names and colors.
- **Notes and curves**: piano-roll notes and automation curves. Closing either
  editor without saving discards its unsaved edits and their steps.
- **Mixer**: volume, gain, pan, mute, solo, sidechain, routing and master volume.
- **Effects and instruments**: adding, removing, moving or muting an effect,
  turning a whole chain on or off, choosing or removing an instrument, and
  loading a track template. A plugin that comes back has its settings, but its
  window stays closed.
- **Knobs and presets**: those of built-in effects and instruments, and of VST2,
  VST3 and CLAP plugins, also when you turn them in the plugin's own window.
- **Samples**: every sample-editor setting, sample reset, **apply to all**, and
  **Trim** and **Quantize** on a rack asset.
- **Tempo and time signature**, in every time section.
- **Drum machine steps** and their velocities, **x** and **clear all** included.
- **Shortcuts and MIDI bindings**, including **Reset to Defaults**, and adding or
  removing a script action.

**Undo does not cover:**

- Controls moved by a MIDI controller or by automation.
- The sample a sampler or granular track plays, the sampler key map, the drum
  kit, the drum machine's track and subdivision, a track's clip crossfade curve
  and its pitch-bend range.
- Loop, snap, the metronome, the number of tracks, window layout and other
  settings.
- Renaming, moving or deleting files in the asset rack.
- A change inside a plugin that the plugin does not report to slooper.

Loading a project or removing an asset from it clears the history. The history
is not saved with the project.

### Edit keys

Each of these has a row in Settings → **MIDI + KEYBOARD BINDINGS**, under
*editing*. Click its key cell and press the new key; the old one then stops
working. Undo, redo, copy, cut and paste use the same keys in plugin windows.

| Settings row | Default |
| --- | --- |
| undo | `Ctrl+Z` |
| redo | `Ctrl+Y` |
| copy selection | `Ctrl+C` |
| cut selection | `Ctrl+X` |
| paste at playhead | `Ctrl+V` |
| duplicate selection | `Ctrl+D` |
| merge selection | `Ctrl+M` |
| select all clips | `Ctrl+A` |
| delete selected clips | `Delete` |
| split clips at playhead | `S` |

`Shift` with the undo key also redoes, unless you gave that combination to
another row. `Backspace` always deletes. While you type in a text box, these
keys go to the text. An open dialog blocks them, except that undo and redo still
work in the track template window.

## Keyboard shortcuts

These are the defaults. You can change them in Settings → **MIDI + KEYBOARD
BINDINGS**, except `Backspace`, `Esc`, `F9`, `PageUp` / `PageDown` and the
`Ctrl+Shift+Z` redo. Most keys are ignored while you type in a text box; save,
save as, the command palette and the rack search still work there. Holding undo,
redo, a zoom key or an arrow key repeats it; plain keys such as `Space` act once.

| Key | Action |
| --- | --- |
| `Space` | play / stop all (transport toggle, holds position) |
| `R` | record toggle on the selected track |
| `C` | clear the selected track's clips |
| `E` | export prompt |
| `M` | metronome on / off |
| `1`–`4` | select track 1–4 (5–16 via the action list) |
| `Home` | playhead to the start of the selection (loop / project start when nothing is selected) |
| `End` | playhead to the end of the selection (loop / project end when nothing is selected) |
| `Ctrl+S` | save project (name prompt on first save). Save, save as, the rack search and the three zoom keys are rebindable rows under Settings ▸ global |
| `Ctrl+Shift+S` | save under a new name |
| `Delete` or `Backspace` | remove all selected clips. With no clip selection, it acts on what the pointer rests on: a bound-control row (unbinds it), an automation node (removes it; the last node stays), or a drum step (turns it off). In the piano roll with no notes selected, it removes the selected glide. With the pointer on the asset rack and an asset selected it removes that asset from the project (same confirmation as the rack's *Remove* button when clips use it; the file on disk is never touched); on a sampler-map window it drops the selected lane; on an FX-chain row it removes that row. Neither key acts while a text field has focus. *Delete* is a rebindable row under Settings ▸ editing; Backspace always deletes |
| `Ctrl+Z` | undo the latest change, whichever window it was made in — clip edits, piano-roll notes, automation curves, clear-track, lane add/remove, binding clears, mixer changes (volume, gain, pan, mute, solo, color, sidechain, routing, master volume; not moves from a MIDI controller), the tempo and time signature (not moves from a MIDI controller or a tempo curve), choosing, swapping or removing a track's instrument, loading a track template, drum machine steps, sample-editor settings (fades, pitch, stretch, loop, trims, envelope, sample reset), settings of built-in effects and instruments, knobs of VST2/VST3/CLAP plugins turned in slooper's parameter window or in the plugin's own window (a drag is one step; last 100 steps; cleared by project load / asset removal) |
| `Ctrl+Y` (or `Ctrl+Shift+Z`) | redo (both rebindable rows under Settings ▸ editing: *undo* / *redo*) |
| `Ctrl+A` | select all clips — with the pointer on the mixer, select every track instead (the focused piano roll selects its notes) |
| `Esc` | let go of the selection under the pointer: the mixer's extra tracks, the rack's selected asset, the sampler map's selected lane, else the grid's clips (a turned-on tool goes first; the focused piano roll turns off its toolbar mode, then Velocity curve, then clears its notes). With nothing to let go of, it closes the floating **SETTINGS** window. An open menu, dialog, palette or text field takes the `Esc` first |
| `Ctrl+C` | copy the selection (or the selected rack asset). Copy, cut and paste are rebindable rows under Settings ▸ editing; a text field always keeps the system's own copy and paste keys |
| `Ctrl+X` | cut the selected clips |
| `Ctrl+V` | paste at the playhead, on the track nearest your last click |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` with the pointer on the **automation curve canvas** | copy / cut / paste the selected **node** (paste lands at the pointer; the last node never leaves via cut). They never touch the grid clips behind the window |
| `Ctrl+D` | duplicate the selection at the playhead (piano roll: the selected notes, placed right after the selection; automation canvas: the selected node, one snap unit later) |
| `Ctrl+M` | merge the selected clips (one kind) into one new asset |
| `Ctrl+K` | command palette — one box for every window, layout, settings category and command |
| `Ctrl+F` | search the asset rack (also the rack's magnifier button): shows the rack and filters its rows by name or sub-folder as you type, opening collapsed groups that match. `Esc` clears and closes |
| `Ctrl+F` in the **synth picker** | search its list instead: type part of a name, or a type such as `vst3`. It applies while the picker is the window you opened or clicked last, docked or floating. `Esc` clears and closes. This is the rack search's key, so it changes with that row |
| `Ctrl+F` in an **FX chain** window | find an effect to add: type part of a name, or a type such as `vst3`, and click a result to add it to this chain. Lists effect scripts and, on tracks, plugins. The chain below is not filtered. Same key and rules as in the synth picker |
| `Ctrl+=` / `Ctrl+-` | make the whole interface 10 % larger / smaller, from 70 % to 160 % (`Ctrl++` also zooms in). Same value as the scale slider in Settings ▸ GUI |
| `Ctrl+0` | interface back to 100 % |
| `S` | split the selected clip(s) at the playhead (a rebindable slot row now — this is its default) |
| `F9` | flip the mixer window between its strip and column layouts ([mixer layouts](#the-mixer-layouts-f9)) — the grid is never touched (fixed alias; the flip also has a rebindable binding row) |
| `ArrowLeft` / `ArrowRight` | nudge the selection one snap unit earlier / later — selected grid clips (snap off = one sample), the focused piano roll's notes, or the automation curve's selected node while the pointer is over the canvas; **Shift** = one bar (a beat in the roll). Holding the key repeats; the group clamps together at the start (rebindable: *nudge …* rows under editing) |
| `ArrowUp` / `ArrowDown` | piano roll: selected notes one semitone up / down (**Shift** = an octave; `PageUp`/`PageDown` still jump an octave); automation: the selected node's value 1 % of the range (**Shift** = 10 %); inert on the grid |

While the **piano roll has focus**, `Ctrl + A/C/X/V` and `Delete` edit notes
instead (with a pitch-curve point selected, `Delete` removes that point) —
`Ctrl+X` cuts the selected notes (copy, then delete; an empty selection
answers in the status line). `Ctrl+Z` / `Ctrl+Shift+Z` are the same undo and redo
as everywhere else. `Space` stays
the roll's own preview play/stop until focus leaves the roll; `Home` / `End` still
move the playhead. The [piano-roll toolbar](#piano-roll-toolbar) lists each
button with its key.

**Confirm dialogs block the keyboard.** While a "are you sure?" dialog is open
(for example *Remove child track?* or *Delete asset?*), Space, Delete, Backspace
and the clipboard keys do nothing to the window behind it. `Escape` answers No, and
the dialog's own buttons still work. The same holds for the Save, Load, Load-options,
Track templates, Export, Rename, New folder and Set value boxes and the drum "commit"
notice: Space, Home and End don't reach the transport until you close them. A button
you reached with Tab uses `Space` / `Enter` for itself and does not also start playback.

**Escape dismisses one menu or dialog at a time.** With a dropdown or menu open
it closes only that: the selection, the windows and the learn mode behind it stay.
It closes a right-click value or window menu before dismissing the dialog
underneath. It also closes
Save, Load, Load-options, Export, Track templates, the drum-commit notice and
the automation target picker. Key learn and the command palette keep their
own Escape behavior. The reserved `F9` shortcut and a separate mixer-layout
binding work while the piano roll has focus, except when another widget or
learn mode owns the key.

To discard unsubmitted input in **Rename asset**, **New sub-folder** or
**Set value**, press `Esc` or click the title-bar **X**.

<!-- UI sweep: #660 (v602). -->

## MIDI control

slooper exposes a JACK MIDI input port, **`slooper:midi_in`**. Every
incoming event is parsed and shown in the bottom monitor panel (and on
stdout), so you can verify a controller before binding anything.

**Narrow monitor**: the panel stays readable at any width. Each row keeps
its timestamp and event name; the description is cut with `…` to the space
left, and when a row is too narrow for its timestamp and name on one line,
the row wraps to two (timestamp + name, then the description). The raw hex
bytes are dropped first, and the source list hides below the wide width
(PR #339). The status line tells you which state you are in: *no MIDI source
linked* (nothing is being received), *waiting — N source(s) linked, no
message yet*, or *live — N message(s) logged from M source(s)*.

**Binding**: Settings → **MIDI + KEYBOARD BINDINGS** (search `bindings`) →
click an action's cell (it turns blue, *listening…*) → send a
**Note On/Off, CC, or Program Change**. The
first message of the matching kind becomes the binding. Every app-global
action is a trigger, so velocity / CC value is ignored — continuous
values (track volume / gain / pan) bind in the per-project **MIDI
bindings** window below, where the **three-step axis calibration** wizard
lives (lock min, lock max; backwards travel is inverted automatically).

**All bindable actions**: per-track **record**, **MIDI record (MREC)**,
**clear**, **play gate** (×16 each), track select 1–16 (the per-track actions cover the first 16 tracks), select
next/prev (clamped), **play all**, **stop all**, **save**, **save as**, **export**,
**metronome**, **go to start**, **go to end** (the skip buttons' keys), **rack
search**, **interface zoom** in / out / 100 %, and the editing family —
**split**, **duplicate**, **merge**, **select all**, **delete**, **copy**,
**cut**, **paste**, **command palette**, **mixer layout**, **loop**, **snap**,
**audition clip from playhead** and **run script file** (no default key).
Each runs only from the key in its row, and one key serves clips, piano-roll
notes and automation nodes. Two fixed keys stay as well: `Backspace` always
deletes and `F9` always flips the mixer layout. The keys of the command palette,
save, save as and the rack search also work while you type, unless text fields
use that key themselves, such as a plain letter. The per-track volume / gain / pan KNOBS bind
in the **MIDI bindings** window (below) — those bindings travel with the
project; master volume is the one standard knob that binds HERE, in the
app-global group. Overdub, per-track import and dependent-mode
actions are gone with the DAW model — old positional bindings are migrated
forward automatically (removed slots dropped).

Messages that are **not bound to anything** are the ones
[MREC](#midi-recording-mrec) records.

- Click the cell again or press `Esc` to cancel; `Del` while a cell listens
  clears that binding. No cell can learn `Del`, so once the *delete* row is
  changed, only **Reset to Defaults** gives it `Del` back.
- The key column takes a key alone or with **Ctrl** (Cmd on a Mac) and/or
  **Shift**: `J`, `Ctrl+J` and `Ctrl+Shift+J` can each run a different action.
  A combo that is already bound is refused, and so is `F9`. *Undo* and *redo* always include `Ctrl`.
- **Reset to Defaults** (asks first) restores every shortcut AND clears the
  app-global MIDI bindings and knob calibrations — per-project bindings in
  the MIDI bindings window are untouched.
- Bindings persist across sessions.
- **Per-project value bindings** live in a separate, dockable **MIDI
  bindings** window (tick it in the Windows menu or Settings → GUI): map
  controller knobs and buttons onto project values. See
  [Automation](#automation-and-value-automation).

### MPE (polyphonic expression)

Settings → **MPE support** toggles MIDI Polyphonic Expression. With it on,
**pitch bend** and **per-note aftertouch** from `slooper:midi_in` reach the
track instruments on their own MIDI channel/voice — what MPE controllers
(LinnStrument, SEABOARD, KeyStep 37 in MPE mode, …) send per note group.
MIDI takes record both lanes (14-bit bends, per-note pressure), pattern
playback replays them, and every **hosted plugin** reacts per channel.
Built-in scripted synths respond to **pitch bend** since v100 (a full
deflection is ±12 semitones; held notes shift while the line plays) and
to **per-note pressure** since v106 (script ABI v3 `poly_at(ch, note,
val)`; the bundled synths lift the pressured voice up to +3.5 dB, and a
resting note sounds exactly as before). Recorded
bends are also centered on stop/seek (panic clears all 16 channels). Off
by default — classic single-channel setups are byte-for-byte unchanged.

## Track effects & plugins

Each track has **one ordered mixer chain** — runtime-compiled Rust effect
scripts and binary VST2/VST3 plugins interleaved in the same list (top of
the list = first in the signal path). Open it with the strip's **FX** chip.
You can keep the chain windows of any number of tracks and MASTER open at
once ([what closes one](#synth-effect-and-chain-windows)). In each window:

- **Chain (top = first)** — one row per slot: **↑ / ↓** reorder, **×**
  remove. A slot whose file vanished or failed to load stays visible as
  *× not loaded* until the next rescan. Clicking a loaded slot opens its
  editor.
- **+ effect** adds a scripted effect and **+ VST plugin** a scanned binary
  plugin. Each dropdown opens with a search box: type part of the name, then
  click the effect. `Ctrl+F` searches both lists at once. **Effects folder** / **Rescan effects** manage script
  location (default: `share/slooper/effects` next to the installed program,
  else `~/.local/share/slooper/effects` — Windows
  `%LOCALAPPDATA%\slooper\effects` — when that can't be created; seeded with
  `template.rs`, the ABI contract, and the **23 bundled studio effects**
  (EQ, compressor, limiter, multiband dynamics, transient designer, delay,
  echo+reverb, convolution reverb, chorus, flanger, phaser, auto pan, gater,
  overdrive, wave shaper, crusher, filter, enhancer, pitch shifter,
  frequency shifter, stereo spread, vocoder, and the deprecated sidechain
  compressor — kept loadable for old projects, hidden from this picker; use
  the Compressor's **ext sc** + **duck** instead — the
  roster of all 23 with their key parameters is
  [EFFECT-SUITE.md](EFFECT-SUITE.md))
  on first run; stock files are updated/added automatically on app updates
  (with a `.bak` of the overwritten stock copy), user files are never
  touched); **Plugin folders**
  (Add / ×) + **Rescan Plugins** manage VST scanning (`~/.vst`, `~/.vst3`,
  system dirs, plus your own).
- **Editors**: effect scripts show their **scripted custom GUI** or
  automatic parameter sliders (with the shared user-preset strip saving
  `{effect}-{name}.json` under `<effects folder>/user presets/`); plugins
  show automatic parameter sliders, kept live in both directions.
  Track-bound VST2 instruments can additionally open their **native editor
  window** from the [synth window](#instruments--synths)
  ([details](PLUGINS.md)).
- Instances are **per-track** (the same plugin/effect on two tracks = two
  independent instances).

In **MIXER CHAIN**, look for the effects and plugin folder captions beside
their controls. Scroll the window to reach any controls outside the view.
Native effect editors also scroll when their preset controls, sliders or
custom interface don't fit.

<!-- UI sweep: #720 (v1027), #802 (v1071), #781 (v1046). -->

The mixer's **fx** button switches a track's whole chain off and on without
losing any settings.

Signal order per track: `clip × volume × gain → chain in order →
pan → output buses`. The same chain runs during export renders.

### Routing

Every channel's **Route** popup (mixer strip or MIX-page column) picks where
its output goes: MASTER, any other track, several at once, or nothing. Click
toggles an entry, Shift+click turns a run on, and a destination that would
close a loop is greyed with the reason. The badge beside **Route** lists
output destinations (e.g. **Master, T2**); master-only stays blank and **None**
means nowhere. If the badge ends in **…**, hover it or **Route** for the full
list. A routed edge carries the sender's post-fader signal into the
destination's effect chain, so effects can be chained across tracks.
**None** feeds neither master nor any bus — silent everywhere, exports
included. It's a routing choice, not a mute, so sidechain keys keep working.
Routes are saved with the project
(old projects load routed to master).

**Plugin notes** heads the same popup on tracks whose VST3 instrument
generates notes (a sequencer such as Stochas, or an arpeggiator). Pick the
track whose instrument should play them, typing part of its name to shorten
the list. The entry stays visible while a choice is set, so you can turn it
**Off** after removing the plugin.

- Notes and their velocities are sent, not pitch bend or controllers.
- Nothing is sent while the source track is muted.
- A choice that would feed notes back to their source is greyed.
- Held notes are released when you stop, seek, mute the source or change
  the choice.
- The choice is saved with the project, and exports include the notes.

The MASTER OUT **FX · N** chain processes the sum of everything routed to
MASTER (see [Master out](#master-out--loudness)). Full law:
[MIXER-ROUTING.md](MIXER-ROUTING.md). The **Routing Graph** button in
Settings → **AUDIO PORTS** opens the **Instance routing** window: your audio
devices and any other running slooper, with the connections between them on
Linux/JACK (Windows does not report connections). If the window
is too small to show its contents, scroll the body.

<!-- UI sweep: #724 (v1036). -->

**Patch cables (analog theme).** With a theme that draws jack plates (the
bundled **analog** theme), every track shows an OUT and an IN jack. Routes
and sidechains are drawn as cables between tracks, each with a small label
naming its kind and 1-based endpoints (`T2 -> T4`, `SC T3 -> T5`); cables
stay visible while a Route or SC popup is open (only a cable touching the
open popup steps aside), and grow with track height (PR #395). To patch by
hand, press a jack (OUT or IN), drag to another track — its jack, strip or
column body — and release: a chooser opens at the drop point with
**Route (audio)**, **Sidechain** (whole track) and one
row per effect with its sidechain on in the receiving track. Type to show only
the matching choices. The OUT side is always the sender, whichever way you
drag; `Esc`, dropping on the same track or on empty space changes nothing. The
chooser uses the same rows and
status line as the Route and SC popups. The normal track-to-master route
has no cable — use the Route popup (PR #397;
`src/ui/cable_drag.rs`). Not available with the built-in look. Cable and
theme details: [themes/analog.md](themes/analog.md).

### Sidechain sends

Any track's effect chain can be **keyed by any other track**, from the
mixer: every mixer strip and MIX-page column carries an **`SC`** popup
beside `Route` — click to toggle a keying track, Shift+click turns a run
on, `none` clears them all (a track never keys itself). Each routed
source row carries its own **receive level** so several keys mix into
one detector — e.g. 50 % kick + 100 % bass. Individual effects can
override the track's list: the **SC** popup's per-effect scope — or the
drag-to-patch cable chooser — sets what THAT effect listens to alone.
An effect gets a scope while its sidechain is on (the toggle in its
editor; the Vocoder always has one, hosted plugins need a side-chain
input). Turning it off hides the scope and keeps the picks.
The scope's `track row` button (or toggling the picks off) hands it
back to the track's list. The key is tapped **after** the sender's gain
and
pan but **before** — and fully independent of — its volume fader, its
mutes and solo: muting or fading a sender silences its audio and never
its duck. Keys reach scripted effects and hosted plugins that expose a
side-chain input (VST3/CLAP). The stock Compressor, Limiter, Multiband,
Filter and Delay follow the key behind their **ext sc** slider (0 = ignore
it). Routing and levels persist with the
project, and live and export duck identically. Full tap semantics and
the script ABI: [SIDECHAIN.md](SIDECHAIN.md).

**Writing effects**: one standalone Rust file dropped into the effects
folder — copy `template.rs` (also in [`../effects/`](../effects)), rename,
edit. It `include!`s the ABI contract (`effect_api.rs`, written into the
folder for you) and implements `create` / `process` / `destroy` plus a
description block (name required; up to **32 parameters**; optional custom
GUI entry point). Scripts compile with
`rustc --edition 2021 --crate-type cdylib` — so **rustc must be installed**
to use any script effect or synth, the bundled ones included (without it
they are all rejected with `rustc not found`). Keep `process()` allocation-free and non-blocking —
it runs in the realtime audio path. Script **synths** follow the same
pattern (`synths/synth_api.rs`); the bundled `piano.rs` and `sampler.rs`
are the reference implementations.

### Visualizers and the sidechain row

Click a loaded effect in the chain to open its editor. The plot sits above
the controls, or inside the editor's own custom layout. Timed histories start
fresh when you reopen.

Any number of effect editors can be open
([what closes one](#synth-effect-and-chain-windows)). Each stays with its effect
while you change the chain; its plot starts fresh then too.

| Effect | What it shows |
| --- | --- |
| Parametric EQ | response curve with draggable bands, over **pre EQ** and **post EQ** spectra. **-** / **+** under the band name, or `Ctrl`/`Cmd` + wheel over the graph, zoom the gain axis from ±6 dB to +30..−120 dB (opens zoomed all the way out) |
| Compressor | input, output and gain reduction over 3 s with the threshold; a transfer curve with a dot at the detector level (with an external key the dot is not the output level) |
| Limiter | input, output and gain reduction over 3 s with the detector (threshold) and soft-knee lines |
| Multiband | input level and gain reduction for the low, mid and high bands |
| Transient | input and output level over 3 s |
| Delay | left and right echo timing and decay from the settings; wet level and ducking over 3 s |
| Echo + Reverb | input level trace and an animated echo and tail pattern drawn from the knobs |
| Convolver | the impulse response you pick in the **impulse** dropdown; wet level over 3 s |
| Chorus | each voice's left and right delay time over 3 s |
| Flanger | left and right comb response as it sweeps |
| Phaser | left and right notch response as it sweeps |
| Auto Pan | pan position over 3 s and left/right output peaks |
| Gater | left and right gate shape for one cycle with a playhead; output peaks over 3 s |
| Overdrive | nominal input-to-output curve with input and output peak markers (tone and presence are not included) |
| Wave Shaper | your draggable curve, marked with the input peak and the output measured at it |
| Crusher | input and output waveforms, last 80 ms |
| Filter | response curve and cutoff; 3 s of the envelope follower, labelled input, SC key or SC blend |
| Enhancer | input and output spectra |
| Pitch Shifter | tuner needle with note name and cents |
| Shifter (frequency) | input and output spectra |
| Stereo Spread | a vectorscope of the output (mid against side) |
| Vocoder | the key's envelope in each band |

The Compressor and Limiter also draw the **SC key** level while **ext sc** is
above zero.

**Sidechain row** (at the top of a script effect's editor on a track; the
master chain has none):

- **Sidechain on / off** and **Amount** (0–100 %). Off keeps your source
  picks; on brings back the last amount (100 % the first time).
- The label beside them shows what keys this effect: **own picks**, the
  **track row**, or **no source, pick in mixer SC**. Sources are chosen only
  in the mixer (see [Sidechain sends](#sidechain-sends)).
- On Compressor, Limiter, Multiband, Filter and Delay, **Amount** is the
  **ext sc** slider. On the Vocoder it is the level of the key feeding the
  modulator. On effects with no key input of their own it is how far the key
  pushes the effect toward dry.
- The deprecated Sidechain Compressor, and other scripts that handle a key
  themselves, show the source only. Hosted plugin windows have no row.

**Instruments.** A script instrument's window shows its mono output before
the mixer: the latest 30 ms as a waveform, and a spectrum. The drum machine
window has [its own pair](#the-window).

<!-- Pins: v1212, v1215, v1218–v1232, v1234, v1239, v1240, v1243, v1245–v1247, v1279. -->

### Presets

Choose a preset in the native effect editor's picker to apply it. Pick it
again to restore its saved settings after an edit. The shared preset
format is a flat JSON file in
`<effects folder>/user presets/` named `{plugin stem}-{preset name}.json`
(the stem prefix is the ownership marker — each plugin lists only its own
files, so one folder serves them all).

<!-- UI sweep: #661 (v997). -->

Example:

    {"plugin": "parametric_eq", "name": "Podcast voice",
     "params": {"mix": 1.0, "B1 freq": 90.0, ...}}

Labels are the exact `EffectParamV1` labels from the script's `info()`, and
values are the parameter's **native units** — the same numbers the plugin's
own sliders show and `set_param()` takes (Hz for a freq, dB for a gain,
0..=1 wherever the script declares that range). On load, values are clamped
to each parameter's declared range, entries whose label the plugin doesn't
know are skipped, and parameters the file omits keep their current values —
so a preset never bricks a plugin that later gains or renames parameters.
(Files written by the strip are ordered in parameter order, so even a
hand-edit that shuffles labels still lands sensibly: label matches always
beat the positional pass.)

**The built-in presets are ordinary files in that folder.** On first launch
slooper seeds its factory presets (Radio filter, Cathedral, …) there once;
after that they are *yours* — edit one and overwrite it, delete one for
good, add your own beside it. Nothing is ever rewritten or resurrected. The
one-time seed is tracked by a `.factory-seeded` marker file in that folder:
delete the marker (or the whole folder) and restart to bring back factory
presets you deleted — your own files and edits are still never touched. So
to build a preset by hand (or from a script/agent): copy any `.json` in
that folder, adjust labels/values, give it a fresh `{stem}-…` name — it
appears in that plugin's list immediately, no restart needed. The factory
sources with their per-band reasoning live in `src/fx.rs`
(`builtin_presets()`).

## Latency compensation

Settings → **MONITORING** → **latency (ms)**: each fresh take discards its first N ms of
input, cutting out the silence gap between pressing REC and the sound
reaching the mic — set it to your system's capture latency and your
button-press click lands exactly on the clip start. Monitoring and the
output mix are never delayed, so nothing drifts. The measured end-to-end
figures are in [LATENCY.md](LATENCY.md).

**Plugins that report latency** (look-ahead limiters, linear-phase EQs) are
handled for you: their tracks read clips early, so playback and exports line
up with the other tracks. Live input can't be read ahead, and tracks that
feed another track or key a sidechain keep their old timing in playback. The
total shows in the chain window's header, for example `lat 100 smp (2.1 ms)`.

## Driving slooper from an agent (MCP)

Settings → **AUTOMATION** (filter `mcp`): tick **MCP server** and a built-in
[MCP](https://modelcontextprotocol.io) server starts on `127.0.0.1` only —
Claude Desktop, Cline or any coding agent can then drive this running
instance live: settings, windows, mixer, chains, the rack, plugin params,
sampler/drum maps, MIDI patterns, clips, tempo, automation, transport,
projects and export. Off by default; the switch applies immediately, no
restart. For repeatable jobs without an agent, `slooper --run-script` runs
automation files: [SCRIPTING.md](SCRIPTING.md).

To run such a file on the open project without MCP, choose **run script file…**
in the command palette, or give it a key under Settings. slooper checks the
file and asks before it runs anything. The question lists every call the script
plans: its line, whether it reads, writes or can delete, and its values. Point at
a row that is cut short to see all of it; a very long call ends in “…”.
**Cancel** changes nothing, so this is also how to look at a script without
running it. Use the same action again to stop a running script.

The top bar says when the script has finished. If it cannot run, or stops early,
a notice names the line and the reason until you click **OK** or press `Esc`.

To keep a script as an action of its own, click **Add Script…** in Settings →
**MIDI + KEYBOARD BINDINGS**, or choose **add script…** in the command palette,
and pick the file. The command palette then lists
it as *run script “name”*, with the name from the script's first line, or the
file name if it has none. Its row at the end of the Settings list takes a key.
Scripts have no MIDI cell. slooper remembers where the file is, not what it
says, so each run reads the file again, checks it and asks. If the file is gone,
a message says so and nothing runs. **Remove**, or *remove script “name”* in the
command palette, takes the script off the list and
leaves the file on disk; undo brings it back. A plain key such as `J` does not run a
script while a piano roll has focus; a Ctrl combination or an F key does.

The port and a bearer token are written to **`mcp-endpoint.json`** in the
data folder (`~/.local/share/slooper/` on Linux,
`%LOCALAPPDATA%\slooper\` on Windows). For stdio clients, point them at the
built-in bridge — no token ever goes into the client config:

```json
{ "mcpServers": { "slooper": { "command": "slooper", "args": ["--mcp-bridge"] } } }
```

**read-only** is a hard latch: every write tool is refused while it's
ticked, reads keep working, and the agent's connection survives the flip.
Full enable flow, direct-HTTP details, guard rails and the complete tool
reference: **[docs/MCP.md](MCP.md)**.

## Troubleshooting

| Symptom | Fix |
| --- | --- |
| "no JACK server" / connection error on launch | Start PipeWire or `jackd` first — slooper never starts a server itself (`NO_START` by design). |
| Audio stops after a PipeWire/JACK restart (USB-DAC unplug, profile switch) | The status line says "JACK server lost — reconnecting…": slooper notices the dead server and reconnects by itself, re-wiring your ports when the server is back (usually a couple of seconds). If it stops trying ("reconnect attempts stopped"), re-pick the ports in Settings → AUDIO (or restart slooper) to force a fresh attempt. |
| Audio drops out and the status line says "Audio thread blocked" | A plugin call has held the audio thread for more than two seconds (seen with bridged plugins right after loading). slooper keeps its JACK connection and audio resumes when the call returns. If it never returns, remove that plugin after restarting slooper. |
| No sound although the engine shows ready | ☰ settings → tick output (and input) ports → **Apply Selection**. Selections persist, but if your hardware changed, re-apply. |
| INPUTS/OUTPUTS list only a dummy device | Your sound cards are switched off at the OS level (profile `off`) — slooper hides them by design. Settings → AUDIO PORTS now says **"N disabled devices hidden"**: expand it and press **Enable** (runs `pactl set-card-profile <card> <profile>`), or from a terminal: `pactl list cards` → pick your card's `Name:` → `pactl set-card-profile <name> "HiFi (Line, Mic1)"` (or `pro-audio`). If it keeps coming back off, delete the stale lines in `~/.local/state/wireplumber/default-profile` (entries naming profiles the card no longer offers) and `systemctl --user restart wireplumber`. |
| Record button does nothing | Takes write into the **primary (first) rack folder** before they can become clips — the bundled 808 pack covers you by default, but if you removed every folder, press **+ folder**; the status line names the reason. |
| Recorded clip starts early/late | Settings → latency (ms); and check **auto-quantize**/**snap** for grid drift you can *hear*. |
| Clips skip at the loop wrap | Lengths that don't divide the bar grid: select the asset → **Quantize**, or enable **auto-quantize**. |
| MIDI not seen | Check the bottom MIDI monitor panel; make sure a source is connected to `slooper:midi_in`. |
| MIDI clip plays nothing | Check the track's **♪ synth** combo (default piano plays anything), and whether the bound script or plugin loaded. The status line reports synth load errors. Use **Rescan scripts** in **SYNTHS**, or **Rescan Plugins** in **MIXER CHAIN**. |
| Effect scripts "compile failed" | Fix the script (error text is in the chain window) → **Rescan**. Missing rustc entirely → every script effect and synth (bundled ones included) is rejected with `rustc not found — install Rust (rustup) …`: install the Rust toolchain; clips, recording, export and hosted plugins keep working. |
| MP3/OGG export does nothing | Install `ffmpeg`. |
| Where do my files live? | Config: `$XDG_CONFIG_HOME/slooper/config.json` · projects: `~/slooper-projects/` (a setting; Windows `%USERPROFILE%\slooper-projects`) · takes: the **recordings folder** (marked with *use for recordings*, else the primary folder's top sub-folder) · effects: `share/slooper/effects/` next to the installed program, else `~/.local/share/slooper/effects/` · synth scripts: `~/.local/share/slooper/synths/`. |

---
Next: [INSTALL.md](INSTALL.md) to build/install, [PLUGINS.md](PLUGINS.md)
for synth scripts & VST hosting, or [AGENT-GUIDE.md](AGENT-GUIDE.md) if
you're automating against this repo.
