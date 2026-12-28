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

## fan455_piano_synthesis — the bundled piano's string model

`slooper/synths/piano.rs` adapts the modal string model of:

> **fan455_piano_synthesis** — piano sound synthesis using physical
> modelling.
> https://github.com/fan455/fan455_piano_synthesis (arXiv:2409.03481)

It keeps that project's sum of decaying partials, damping that grows with
the mode number, roughly 1/n amplitudes and alternating initial phases. The
velocity response, string stretch, register decay times, damper, pedal,
bend, pressure and tuning are slooper's own. No recorded samples are
included.

fan455_piano_synthesis is licensed under the MIT License:

    MIT License

    Copyright (c) 2024 fan455

    Permission is hereby granted, free of charge, to any person obtaining a copy
    of this software and associated documentation files (the "Software"), to deal
    in the Software without restriction, including without limitation the rights
    to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
    copies of the Software, and to permit persons to whom the Software is
    furnished to do so, subject to the following conditions:

    The above copyright notice and this permission notice shall be included in all
    copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
    IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
    FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
    AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
    LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
    OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
    SOFTWARE.

## TimGM6mb soundfont — piano samples of earlier releases (0.8 to 0.25)

Releases 0.8 to 0.25 embedded grand-piano samples derived from
**TimGM6mb.sf2** by Tim Brechbill (Debian package timgm6mb-soundfont 1.3),
licensed under the GNU GPL version 2; `LICENSE-GPL-2.0.txt` is that license.
The current piano contains none of that sample data.
