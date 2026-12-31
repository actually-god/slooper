<!-- BEGIN AGENT-LOCKED HUMAN HEADER (maintainer-written text — see END marker) -->
<!-- AGENTS: Do NOT edit, reword, reformat, reorder, move, or delete anything -->
<!-- between the BEGIN and END markers. This block is the maintainer's own     -->
<!-- voice, hand-written. If some change elsewhere appears to require touching  -->
<!-- it, leave it untouched and open an issue instead.                          -->
<!-- ======================================================================== -->

## Start Here:

Hey all, this header is just about the only manually written portion of this
entire project. This open-source DAW is primarily built for live MIDI/audio
mixing and performance, while having full capabilities you'd expect out of any
flagship DAW. I do not plan on monetizing any part of nor addons for this
project at any point in the future (it will always remain MIT licensed); I 
simply moved to linux (Arch btw) and wanted a DAW that I actually enjoyed using. 
That said, I highly recommend forking this project to further suit your own workflow needs. 
I've tried to ensure documentation exists everywhere both in code and for the program at large. 
If you have ideas you think would be good to implement on the wider
application, either make a PR or an issue in Github.

**Statement on AI:** I firmly believe that AI should not be used to create art or music; why should we want this amazing tool to replace the thing we like doing most, instead of freeing up time from menial tasks so we can do that thing more? That said, it's a fantastic tool for assisting and performing menial or repetitive tasks.

With this in mind, this project contains no art or samples created by AI (icon was built in Manim). While it contains an MCP, I only ever built and tested it as a menial assistant (like assigning samples into the sampler, organizing assets, etc.). This project was almost exclusively coded by Qwen 3.8 Flash Next (and a bit 27B), with support from Claude and GPT models.

Anyways, hope everyone enjoys!

- actually-god

<!-- END AGENT-LOCKED HUMAN HEADER -->

# slooper

[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

A clip-based audio DAW written in Rust, for **Linux** (JACK / PipeWire-JACK)
and **Windows** (fully native: WASAPI audio, VST hosting, scripted plugins —
no Wine, no bridge). Both platforms run the same features from the same code
path, tested in CI on both.

**Download:** [the releases page](https://github.com/actually-god/slooper/releases) —
every release ships a Windows `.exe` installer and `.zip`, a `.deb`, a `.rpm`,
and a Linux tarball.

## Features

- **Up to 128 tracks** (16 by default) — one global transport and one
  draggable playhead over a bar/beat grid whose tempo and time signature can
  change mid-song; name, color and solo any number of tracks.
- **Clips, not buffers** — drag audio from the asset rack onto any lane;
  clips on different lanes add together, overlaps on one lane crossfade.
  Trim, fade, per-clip gain, split at the playhead, colors — all
  non-destructive.
- **Record audio and MIDI** — each ticked input device records as its own
  clip; takes are written as WAV / `.mid` assets into your recordings folder
  and placed at the playhead, with a live ghost while you play and an
  optional count-in.
- **Instruments** — bundled modelled piano, sampler (piano-style key map with
  velocity layers, for drums and multisampling), drums kit, pad, and
  fm / additive / pluck / tri-osc / granular script synths,
  or any hosted VSTi/CLAP instrument — native plugin editor windows
  included. The sampler loops, trims and crossfades its samples, and any
  EDO (microtonal) tuning retunes every instrument.
- **Piano roll** — draw and edit notes on the snap grid, one-click quantize,
  Shift+drag to paint a row of notes, a velocity lane you can draw a curve
  across, and per-note pitch curves drawn right on the note body (`Z`+drag);
  previews through the selected track's synth + FX chain.
- **Custom snap fractions** — snap and quantize to your own grid division:
  the grid header, the piano roll and the automation manager all carry a
  `1 / [N]` entry row (N up to 1024); saved fractions appear in every snap
  and quantize dropdown, survive restarts, and delete with × —
  [docs/USAGE.md](docs/USAGE.md).
- **23 bundled effects** — EQ, dynamics, delay/reverb, modulation,
  distortion, pitch and spectral tools, most with a live display. All are
  runtime-compiled, hot-reloadable Rust scripts; write your own with the same
  ABI.
- **One chain per track** — scripted effects and binary VST2 / VST3 / CLAP
  plugins interleaved in a single ordered list, live and in export; any
  slot can be bypassed without removing it, and clips stay in time through
  plugins that report latency.
- **Presets everywhere** — one preset bar across script synths, drum
  kits, sampler key maps and track templates; hosted plugins load their
  factory programs (VST2/VST3) or preset files (CLAP), and the choice
  persists with the project.
- **Mixer & routing** — per-track vol/gain/pan/solo, a **Route** popup that
  sends a track to MASTER, other tracks, several at once or nowhere, and a
  listen-only **SC** popup that keys effects and hosted plugins from other
  tracks — for the whole chain, or scoped to one effect. The master
  channel has its own effect chain, peak/RMS/LUFS meters
  and an inspectable spectrum (hold-click readout, peak hold); the mixer
  window flips between strip and column layouts on `F9`.
- **Dock everything** — panels dock to any edge, float, or tab-group, with any
  number of synth, effect and plugin windows open at once; named layout
  templates and a `Ctrl+K` command palette.
- **Projects** — the whole session (tracks, clips, FX chains, synths,
  bindings) saves to a single `.slooper` JSON file; audio is never embedded.
- **Undo / redo** — one history for the whole project: clips, notes, automation
  curves, mixer, tempo, sample edits, effect chains, instruments and plugin
  knobs, even those turned in a plugin's own window. `Ctrl+Z` undoes, `Ctrl+Y` or
  `Ctrl+Shift+Z` redoes, up to 100 steps —
  [what it covers](docs/USAGE.md#undo-and-redo).
- **MIDI binding & shortcuts** — every action binds to a live-captured MIDI
  note/CC/PC or a key, alone or with Ctrl and Shift; saved with your settings.
- **Agent control over MCP (optional)** — a built-in, loopback-only MCP
  server lets Claude Desktop or a coding agent drive the running instance;
  off by default, with a read-only latch — [docs/MCP.md](docs/MCP.md).
  `slooper --run-script` runs repeatable automation files —
  [docs/SCRIPTING.md](docs/SCRIPTING.md).
- **Export** — a single track, every track as its own file, the whole
  project, or just the current selection, automation included, as WAV/FLAC
  (built in) or MP3/OGG (via ffmpeg).
- **Custom themes** — the built-in UI stays compiled in; a one-file
  `<id>.theme.jsonc` in your themes folder restyles it (colors, spacing,
  rounding, text scale) and folds secondary chrome away — flat buttons, one
  accent, quieter hairlines. Pick one in Settings ▸ GUI ▸ ui theme (bundled
  `minimal` and `analog` themes ship with it; `analog` is a warm
  hardware-console restyle — printed-scale faders, pan and mute/solo skins
  with unity notches, knob faces on every effect parameter row, skinned
  meters and spectrum, a VU needle and patch cables over the real mixer
  routing); invalid files are rejected with a stated reason and the built-in
  look stays — [docs/THEMING.md](docs/THEMING.md).
- **Bundled TR-808 pack** — 24 one-shots plus an 808-Kit preset, so a drum
  track makes sound on first launch.

## Install

**Prebuilt (recommended)** — grab the matching asset from
[the latest release](https://github.com/actually-god/slooper/releases/latest):
`.exe` installer or `.zip` (Windows 10/11), `.deb` (Debian/Ubuntu), `.rpm`
(Fedora/openSUSE), or a `tar.zst` that installs on any x86_64 Linux.
Each package carries the binary, desktop entry, icon and bundled samples.

**Arch Linux** — slooper is not on the AUR yet: AUR new-account registration
is currently closed, and the maintainer plans to upload the package once it
reopens. Until then, install the `tar.zst` above, or build a package from the
in-repo [PKGBUILD](packaging/aur/PKGBUILD) (needs `git` and `base-devel`).
It downloads the v0.25.0 source.

```sh
git clone https://github.com/actually-god/slooper
cd slooper/packaging/aur
makepkg -si
```

PKGBUILD notes and runtime packages: [docs/INSTALL.md](docs/INSTALL.md).

**Build from source** (needs stable Rust, `pkgconf`, and JACK dev headers —
`jack2` on Arch, or your distro's libjack dev package; Rust is also needed
at runtime to compile the bundled effects):

```sh
git clone https://github.com/actually-god/slooper
cd slooper
cargo build --release
./target/release/slooper
```

On Linux, slooper needs a running JACK-compatible server (PipeWire with
`pipewire-jack`, or jack2) — it never starts one for you. On Windows it
needs nothing extra. Full per-distro notes, Windows setup, and
troubleshooting: **[docs/INSTALL.md](docs/INSTALL.md)**.

## Documentation

| Doc | Contents |
| --- | --- |
| [docs/INSTALL.md](docs/INSTALL.md) | install & audio-server setup, Linux + Windows |
| [docs/USAGE.md](docs/USAGE.md) | walkthrough + reference: recording, piano roll, quantize, shortcuts, MIDI control, effect presets |
| [docs/MCP.md](docs/MCP.md) | driving slooper from an AI agent over MCP — enable flow, token, bridge, tool reference |
| [docs/SCRIPTING.md](docs/SCRIPTING.md) | deterministic `.slscript` automation files run with `slooper --run-script` — format, exit codes, recipes |
| [docs/PLUGINS.md](docs/PLUGINS.md) | binary plugin hosting (VST2/VST3/CLAP): scan folders, editors, plugin patches; scripted-synth authoring |
| [docs/EFFECT-SUITE.md](docs/EFFECT-SUITE.md) | the 23 bundled effects, and writing your own |
| [docs/THEMING.md](docs/THEMING.md) | custom themes: writing a `<id>.theme.jsonc`, the token/surface reference, the bundled `minimal` theme |
| [docs/MIXER-ROUTING.md](docs/MIXER-ROUTING.md) | per-track routing, the master channel |
| [docs/SIDECHAIN.md](docs/SIDECHAIN.md) | sidechain routing |
| [docs/SAMPLER-XFADE.md](docs/SAMPLER-XFADE.md) | sampler and clip crossfade curves, loop seams |
| [docs/LATENCY.md](docs/LATENCY.md) | measured latency budget |
| [docs/SAMPLER-PITCH.md](docs/SAMPLER-PITCH.md) | per-note pitch curves — the drawn-on-note interaction and engine design |
| [docs/AGENT-GUIDE.md](docs/AGENT-GUIDE.md) | architecture map for automation / AI agents |
| [Wiki](https://github.com/actually-god/slooper/wiki) | step-by-step tutorials |

Release history: [CHANGELOG.md](CHANGELOG.md).
Contributor/testing/packaging details: [docs/AGENT-GUIDE.md](docs/AGENT-GUIDE.md).

## License

slooper is MIT-licensed ([LICENSE](LICENSE)) — free to use, modify, and
redistribute, commercial use included.

## Roadmap

macOS audio backend.
