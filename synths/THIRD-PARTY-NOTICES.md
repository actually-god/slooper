# Third-party notices

## Bravura (subset) — the bundled 24-EDO notation pack

`slooper/assets/edo-fonts/24edo-standard/` embeds `edo-accidentals.otf`, a
two-glyph subset of:

> **Bravura 1.482** — the SMuFL reference music font.
> Copyright (c) 2026 Steinberg Media Technologies GmbH
> (http://www.steinberg.net/), with Reserved Font Name "Bravura".
> https://github.com/steinbergmedia/bravura/releases/tag/bravura-1.482
> Licensed under the SIL Open Font License, Version 1.1.

The subset carries exactly the Stein quarter-tone accidentals U+E280
("reversed flat", quarter-tone flat) and U+E282 ("half sharp",
quarter-tone sharp), and is renamed **"Slooper Edo Accidentals"** per OFL
section 3 (a Modified Version may not use the Reserved Font Name); the
copyright and license records ride verbatim in the font's name table.
Reproducible subset (fontTools 4.69.1):

    pyftsubset Bravura.otf --unicodes="U+E280,U+E282" \
      --output-file=edo-accidentals.otf --layout-features= --glyph-names

plus the name-table rewrite. The full OFL-1.1 text ships as `OFL.txt`
beside the font (seeded into `<data-dir>/edo-fonts/24edo-standard/` with
the pack) and as `LICENSE-OFL-EdoAccidentals.txt` in every release
artifact (tarball, .deb, .rpm, win64 zip, NSIS installer); the AUR package
builds from this repo, which carries the font + license under `assets/`.

## TimGM6mb soundfont — the recorded piano samples

`slooper/synths/piano.rs` embeds a PCM multisample blob (built by
`tools/build_piano.py`) derived from:

> **TimGM6mb.sf2** — a compact General-MIDI soundfont by Tim Brechbill,
> taken from Debian upstream:
> http://deb.debian.org/debian/pool/main/t/timgm6mb-soundfont/
> (timgm6mb-soundfont 1.3, `TimGM6mb.sf2`)

The blob contains resampled grand-piano zones (pitch-verified per key)
from that soundfont; the zone selection, loop points and player code are
slooper's own. The soundfont is licensed under the GNU GPL version 2 (see
the `debian/copyright` file of the upstream source package for the
authoritative notice); the sample data shipped inside `piano.rs` is
therefore covered by GPL-2 as well. The full GPL-2 text ships in this
repo as `LICENSE-GPL-2.0.txt`
(https://www.gnu.org/licenses/old-licenses/gpl-2.0.txt) — every release
artifact (tarball, .deb, .rpm, win64 zip, NSIS installer) carries this
notice plus that text on-media.

## fan455_piano_synthesis — model of earlier releases (≤ 0.7)

Versions up to 0.7 bundled a modal-synthesis piano translated from the
open-source project:

> **fan455_piano_synthesis** — piano sound synthesis using physical
> modelling. Copyright (c) 2024 fan455
> https://github.com/fan455/fan455_piano_synthesis (arXiv:2409.03481)

That model (MIT-licensed) is no longer shipped; the notice remains for
historical accuracy of those releases.
