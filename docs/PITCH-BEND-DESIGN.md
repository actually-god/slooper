# Pitch curves that work on every instrument: design

Status: steps 1 to 5 are built. Exports use the renderer. Playback and preview
still send curves as pitch bend. Card t_12d994b1, 2026-12-28.
Probe: `examples/bent_note_probe.rs`.

User report: *"The piano roll pitch bends don't work properly for some
instruments (for example, Singing Monk is receiving a modification MIDI send
when a pitch bend is happening, causing it to change vowel instead of pitch,
suddenly resetting on the next note). Piano roll pitch bends should be
independent of the functionality of each individual synth."*

## 1. The design in short

A note with a pitch curve is no longer played by the track's live plugin.

1. A **private copy** of the plugin plays that one note, alone and unbent, on a
   worker thread. This runs far faster than real time.
2. slooper bends the resulting audio along the curve.
3. The finished audio plays at the note's position, into the same place as the
   live plugin's output: before the track's effects, volume and pan.

The plugin never receives a pitch-bend or RPN0 message for a drawn curve, so it
does not matter what it uses the wheel for. Hardware wheels and recorded wheel
lanes stay raw MIDI and still reach the live plugin.

## 2. What was measured

The probe draws one 8-second curve with holds, glides and near-instant jumps
between -24 and +24 st, and reads the sounded pitch at nine points in each of
nine places (81 readings). Two readers that share no code measure each point: one
finds the repeating period, the other fits a harmonic series to the spectrum. It
compares three ways to play the curve:

- **wheel**: what slooper does today.
- **grain**: cut the audio into two-period pieces at the old pitch and lay them
  down at the new one (pitch-synchronous overlap-add). Keeps formants (the vowel)
  and the note's timing. Needs a sound with one clear pitch.
- **tape**: read a longer render at a varying speed, as a sampler does. Works on
  any sound. Moves formants, and speeds up envelopes and vibrato with the pitch.

### Delay Lama

Readings within 50 cents of the drawn curve, period reader / spectrum reader, of
81:

| Key | wheel | grain | tape |
|---|---|---|---|
| 48 | 10 / 9 | 81 / 81 | 80 / 81 |
| 60 | 9 / 9 | 76 / 80 | 81 / 81 |
| 72 | 9 / 9 | 77 / 75 | 81 / 52 |
| missed by **both** readers, all keys | 215 of 243 | **0 of 243** | **0 of 243** |

The wheel's hits are almost all from the unbent hold: its pitch does not move.

The single-reader misses are reading errors, not wrong pitch:

- The period reader misses 9 grain points: seven an octave low, two 65 and 97
  cents sharp. The spectrum reader puts all nine within 15 cents of the curve.
- The spectrum reader misses 7 other grain points, and 29 tape points at key 72.
  The period reader puts those on the curve. On the grain points the spectrum
  reader is off by about 1,900 cents, a third harmonic taken for the note or the
  reverse.

**Grain does have a real flaw at -24 st.** Neighbouring periods come out unequal,
which should sound rough (nobody has listened yet): at key 60 the level halfway
between harmonics rises from about -25 dB to as much as -2 dB. In a run with the plugin's
echo turned off (its `Delay` parameter at 0; the probe has no switch for this), neither reader finds the drawn pitch at two points there (5.95
and 5.98 s), and they disagree about what is there instead (170 and 1,063 cents
off), so the audio is irregular at those points. Step 4 has to fix this.

Vowel change, as dB between the bent note's harmonics and the unbent note's
spectral envelope (lower = same vowel). The same render is the reference, so an
unchanged note reads 0:

| | dB |
|---|---|
| grain, whole curve | 0.4 to 5.9 |
| baseline: the same unbent note played again | 3.0 to 8.4 |
| for scale: the plugin's own notes an octave apart (one left out, its pitch was misread) | 4.0 to 7.9 |
| for scale: moving its Vowel knob from 0.50 to 0.40 | 6.8 to 9.1 |
| wheel, where the curve is not 0 | 11.2 to 21.6 |
| tape, where the curve is not 0 | 15.0 to 29.6 |

So with grain the pitch follows the curve, and every vowel figure is below the
smallest one from a 0.10 turn of the Vowel knob. Key for key it can be a little
above the plugin's own repeats (5.9 against 4.2 at key 60).

### Follow-up: fix the two pitch misses with echo off

The probe's `PROBE_HARMONIC=1` renders a third option for voiced sounds:
measure the source's harmonic envelope in Hz, read it at the target harmonic
frequencies, and drive all the harmonics from one phase accumulator at the
bent fundamental. Unlike the grain renderer, this never leaves gaps between
synthesis periods at large downward shifts. It is an offline reference, not
an RT implementation.

At **key 60, echo off (`PROBE_ECHO_OFF=1`)**, both readers independently hit
**81/81** points within the stated **50-cent tolerance**. Median / worst
absolute pitch error: **0.6 / 7.0 cents** (period), **2.0 / 17.0 cents**
(spectrum). The specific -24 st failures were rechecked:

| Time | Grain (period / spectrum) | Harmonic (period / spectrum) |
|---|---|---|
| 5.952 s | 170 / 1,063 cents off | +7.0 / +14.0 cents |
| 5.984 s | 175 / 1,063 cents off | +4.4 / +14.0 cents |

With echo off at key 72 both readers also hit 81/81 (max 5.1 / 26.0 cents).
At key 48 the readers still disagree on some windows, including the spectrum
reader locking one third harmonic away at -24 st while the period reader
is within 27 cents there. At all three keys each of the 243 points was within
tolerance by at least one reader. Only keys 60 and 72 are a two-reader pass;
the table above is not a claim that all very low notes are solved. The two
readers agree at the audited failures on key 60. Their disagreement on grain
there is not evidence of a different exact pitch: the spectrum shows strong
between-harmonic energy from the irregular grains. Harmonic resynthesis can
also change timbre without changing the Vowel knob, especially on low or
strongly modulated sounds.

**Pitch-aware vowel control.** Straighten the curve within each analysis
window, measure harmonic levels, then map the harmonics back to their actual
frequencies in Hz. Compare the amplitude-normalized envelope to the *same*
unbent take at the same time, not to harmonics with the same ordinal number.
Use five independent playback captures of the same key at the same Vowel
setting to measure repeat variation; capture the same key with Vowel reduced
by 0.10 for the deliberate change. The 81 sampled times per capture give
these median / 95th percentile distances in dB with echo off:

| Key | Harmonic shift | Same-key repeat | Vowel -0.10 |
|---|---|---|---|
| 48 | 1.6 / 6.6 | 1.5 / 3.4 | 6.6 / 7.5 |
| 60 | 1.4 / 5.7 | 1.5 / 2.7 | 6.2 / 6.7 |
| 72 | 1.3 / 5.7 | 1.7 / 3.1 | 5.3 / 6.2 |

At key 60 the median is inside repeat variation and well separated from the
Vowel-knob control. There are audible-timbre risks this metric does not rule
out: the shift's upper tail is above normal repeats (max 8.7 dB vs 3.7 dB),
and the biggest jump's largest sample step was 1.91x its surroundings.
With default echo, at key 60 the medians were 2.6 / 4.2 / 7.6 dB in the same
order. The design must retain the vowel; it need not retain the Vowel control's
wheel side effect. These are spectral comparisons, not human listening scores.

Measured harmonic cost with echo off: 95–647 ms per second of note over keys
48–72 (213 ms at 60), compared with 35–47 ms/s for tape and 45–170 ms/s for
the original grains. That's another reason to precompute, and to keep tape for
sounds it matches. For the voiced branch, the harmonic probe is the reference
for validating an optimized implementation, not a demand to run the probe's
analysis loop in the product. At the jump the target pitch is immediate in
phase; the measured arrival was 0–18 ms and the sample step 0.24–2.85x nearby
steps in the echo-off runs. Set a discontinuity budget in the implementation,
using a short amplitude crossfade if needed without changing the pitch clock.

### The built shifter (v1950)

`src/audio/voice_shift.rs` replaces both prototypes. Like `harmonic` it reads the
note's harmonic levels as a curve over Hz and samples that at the new pitch. New:
the harmonics get the phases of a resonant filter (all in phase they made one
spike per period, up to full scale at -24 st), levels are averaged over one
period of a low note, and a jump crossfades from the old pitch to the new.

**The readers above are unreliable at key 48.** At -24 st they need up to a quarter of
a second, and Delay Lama's vibrato is faster than that. As a check the probe
builds `truth`: a synthetic voice at exactly the right pitch, with Delay Lama's
own levels and vibrato. Those readers miss points of it as well. So the probe now also
prints `steady` figures, with the instrument's vibrato straightened as well as
the curve. These find `truth` right within 0.3 cents, and still object to a voice
60 cents sharp (81 of 81 points), an octave low (79) or with uneven periods (69).

Delay Lama, points of 81 missed by both readers, echo on / off:

| Key | voiced | `truth` | voiced, steady | `truth`, steady |
|---|---|---|---|---|
| 48 | **3 / 3** | 2 / 4 | 0 / 0 | 0 / 0 |
| 60 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| 72 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |

Moving the 81 points by up to 25 ms at key 48 (seven runs each) gives, echo on /
off, 3 to 6 / 2 to 4 misses for voiced and 2 to 3 / 2 to 5 for `truth`. None of
the 14 `truth` runs has zero. In the steady figures both have none. The worst
steady pitch error at any key is 12 cents.

**That does not prove zero is out of reach.** The first version of `truth` had the
same pitch and vibrato but three textbook formants instead of Delay Lama's levels
(a different vowel, 11 to 13 dB away). It has zero misses in all 14 runs. So
whether these readers miss points depends on the harmonic levels, not only on the
vibrato. No version of the shifter that kept the vibrato has reached zero in both
echo settings.

**The prototypes pass that check at key 48 with echo on because they lose the
vibrato.** Pitch movement kept from the unbent take, on the holds at 0 and +12 st
(1 = all of it): echo on, voiced 0.96 and 0.95, `harmonic` 0.05 and 0.02, `grain`
0.02 and -0.02. With echo off all three keep 0.87 or more; there `harmonic` misses
0 to 3 points over the seven runs and `grain` 0 to 2. Why `grain` does better than
`truth` there is not known. Do not tune the shifter to that check: with echo on, a
flattened voice scores best on it.

Level halfway between harmonics at -24 st, median in dB, echo on / off (lower =
smoother):

| Key | grain | voiced | grain, steady | voiced, steady |
|---|---|---|---|---|
| 48 | -5.5 / -8.4 | -2.1 / 0.2 | -5.5 / 3.3 | -25.1 / -28.1 |
| 60 | -1.7 / 0.0 | -4.7 / -1.6 | -14.6 / -22.6 | -24.0 / -38.3 |
| 72 | -26.2 / -23.4 | -25.0 / -28.4 | -32.2 / -40.5 | -34.3 / -43.7 |

Without straightening, vibrato fills the gaps between harmonics and hides the
difference: `truth` itself reads 0.3 / 1.0 dB at key 48, higher than `grain`.

Colour: 5.9 dB or less in every place of the curve, measured as in the first
vowel table. Single points read up to 10.3 dB, and `truth` up to 9.6. With the 81
points moved (4 or 7 sets per setup) single points reach 12.3 dB, `truth` 11.3
and the plugin's own repeats of the same note 13.6, so a limit of 6 dB can only
apply to the places. With vibrato straightened no point is above 2.7 dB.

Cost: 31 to 187 ms per second of note. The largest sample step at a jump is 1.0x its surroundings (2.9x in the
`harmonic` prototype). Nobody has listened to it yet.

### Step 4 follow-up: the replacement check (v2051)

**Ruling, 2026-12-29** (pipeline decision on card t_492f8f04): step 4 is judged by
the replacement check below on its six required setups. The limits stay the same
and the vibrato test is separate. The original readings are still reported, and
they still fail. Key 63 is a known limitation. Nobody has listened to the result.

Result on the built shifter, same day: 81 points per set, seven sets per setup.
Every set passes in all six setups.

| Key | Echo | Joint misses | Worst colour (dB) | Smoother than grain at -24 st by at least (dB) | Vibrato slope at 0 / +12 / -12 st |
|---|---|---:|---:|---:|---|
| 48 | on  | 0 | 4.19 | 17.8 | 0.96 / 0.95 / 1.20 |
| 48 | off | 0 | 1.50 | 29.5 | 0.96 / 1.00 / 1.70 |
| 60 | on  | 0 | 4.13 | 20.0 | 0.99 / 1.08 / 0.93 |
| 60 | off | 0 | 0.66 | 16.3 | 0.98 / 1.01 / 0.98 |
| 72 | on  | 0 | 2.63 | 6.5 | 0.96 / 1.03 / 0.97 |
| 72 | off | 0 | 0.22 | 3.1 | 0.99 / 1.00 / 0.97 |

The exact voice passes every set and the five deliberate defects fail in every
setup. **Keep the vibrato test:** at keys 60 and 72 with echo on, it is the only
part that catches the flattened voice. At key 48 and -12 st the slope is only a
rough figure: the exact voice reads 1.29 / 1.70 there instead of 1.

### Why the original readings disagree

The follow-up changes only the time over which harmonic **levels** are averaged.
At -24 st the radius grows from three to eight source periods, but the extra
smoothing stops at a 46 ms radius. The original radius still applies where it
is already longer. The pitch clock, patch choice and probe are unchanged.

We saved the first unbent 48 kHz WAV from the probe per key and echo setting,
then ran both shifters and the probe calculations on that same input. We counted
repeated identical captures once. Below, misses and halfway levels are for the
original 81 points. Colour is the worst individual window over seven offsets
(`PROBE_NUDGE` = 0 through 1200 samples in steps of 200). The offsets overlap;
they test sensitivity to timing, not independent takes.

| Key | Echo | Joint misses | Colour (dB) | Halfway at -24 st (dB), grain / follow-up |
|---|---|---:|---:|---:|
| 48 | on  | 3 | 11.93 | -5.65 / -2.14 |
| 48 | off | 3 | 12.25 | -8.40 / +0.18 |
| 60 | on  | 0 | 11.05 | -1.71 / -5.71 |
| 60 | off | 0 | 11.73 | +0.03 / -1.58 |
| 72 | on  | 0 | 9.93 | -26.02 / -28.84 |
| 72 | off | 0 | 9.28 | -23.37 / -28.50 |

This fixes the roughness regression at key 72 with echo on at all seven offsets.
**It does not pass the original gate.** Colour fails by place in the curve too, not
only in single windows: over the seven offsets the worst place reaches 7.4 dB at
key 48 (exact voice 6.9), and stays below 5.8 at keys 60 and 72. The 5.9 dB given
above holds for the original points only. Three controls help explain the failures:

- **Clock.** Grain uses the period at a pitch mark until the next grain. At
  key 48 its clock follows little of the vibrato on the downward glide and
  -24 st hold, even with echo off (regression slopes 0.32 and 0.23). Giving
  that clock to an otherwise exact synthetic voice reduced joint glide misses
  from 2/3 to 0/0 (echo on/off, real dry take as reference). Giving grain the
  continuous clock raised them from 0/0 to 5/4. The original halfway reading
  also favours the less faithful clock. The unmodified replay reproduced
  grain sample for sample.
- **Levels and phases.** The textbook vowel still passes the key-48 glide
  when given Delay Lama's weak harmonics below 400 Hz. Boosting those in
  Delay Lama alone does not fix the glide. For a synthetic dry/bent pair
  with the same vibrato and Hz envelope, try levels from 1, 3 and 5.92 s,
  with aligned phases, quadratic phases and ten pseudorandom phase sets.
  At the original points, 3/36 pairs with echo on and 0/36 off have no joint
  misses. All 72 exceed 6 dB in some window. One phase set tried in the
  shifter gives zero misses both ways, but fails both just 200 samples later.
  This is sensitivity to the waveform, not proof that zero is impossible.
- **Window length.** At key 48, echo off, sample 289968, the original colour
  check uses 8192 samples on each side of the comparison *after* unbending.
  At a constant -24 st this covers 683 ms of output versus 171 ms of input;
  here it also reaches the jump. Matching just the durations took the previous
  shifter's 12.25 dB to 0.96. A synthetic pair with one pitch law and envelope,
  neither signal passed through the shifter, went from 12.23 to 1.07. Even
  extending the low hold instead of jumping gave 9.28 before matching.

**The replacement check.** Keep both original
readings in the report. For each of the six setups and each offset, require all
81 readings, no joint misses at 50 cents, every colour window below 6 dB and
median halfway level on the -24 st hold below grain on the same take. Use the
probe's `steady` readings: remove the dry take's vibrato as well as the curve
*in analysis only*, and match elapsed time for colour. Independently require
vibrato in the actual output: slope at least 0.8 on **each** of the 0, +12 and
-12 st holds. Measure cents by normalized autocorrelation every 10 ms around
the sounded pitch, remove the constant transposition and regress against the
same dry take. This slope is not reliable at -24 st, even for a known clock.

We fixed these limits before recording keys 51, 57 and 66. All six required
setups and five of six additional setups passed. The exception was 6.76 dB
at key 51 with echo, sample 111392. The dry period estimate momentarily dropped
from 621 to 497 samples; independent correlation found about 618 dry and 309
bent (+12 st). Taking the median of three successive 5 ms dry period estimates
before interpolation gave 617 and 1.14 dB at that point on unchanged audio.

With that **post-hoc** reference correction, all 12 setups had zero joint misses,
maximum colour 4.19 dB, at least 3.08 dB less halfway energy than grain and
minimum slope 0.93. The exact synthetic pairs passed too (worst colour 4.62 dB).
All five deliberate defects failed on every setup: a different vowel (at least
10.78 dB worst colour), flattened vibrato (zero slope), alternating periods 4%
shorter, 60 cents sharp or an octave low (at least 47, 81 and 74 joint misses
respectively per set). The six required setups pass without the
correction. Nothing here connects the renderer to the app.

**Second holdout (2026-12-29).** Keys 54, 63 and 69, echo on and off, recorded
after the shifter, limits and correction were fixed. Five of six setups pass,
with or without the median correction. Key 63 with echo off fails on roughness
at all seven offsets: -32.5 to -34.4 dB against grain's -34.5 to -36.2, so up to
2.1 dB rougher. An exact voice reads -36.2 to -38.0 there. Elsewhere there are no
joint misses, colour is at most 4.0 dB and vibrato slope at least 0.94. The
exact voice passes all six setups. The five defects fail all six, but at key 69
with echo on the flattened voice is caught only by the vibrato limit.

Reading the period every 5 ms instead of 11 brings key 63 level with grain (0.1
dB better at worst). That was tried after seeing the failure, changes nothing in
the original readings, and is not in the branch.

**Two changed clocks in the shifter itself**, same takes, seven offsets. *Held*
keeps the period from the start of each output cycle, as grain does. *Even*
keeps every cycle's start and end on the continuous clock and only makes the
speed within the cycle constant.

| Key 48 | Joint misses, echo on | echo off | Halfway at -24 st, original points | Vibrato slope at -12 st |
|---|---|---|---|---|
| continuous (built) | 3 to 6 | 2 to 4 | -2.1 / +0.2 | 1.20 / 1.70 |
| held | 1 to 2 | 1 to 3 | -2.6 / -3.0 | 0.52 / 1.32 |
| even | 3 to 5 | 2 to 4 | -2.1 / +0.8 | 1.18 / 1.63 |
| grain | 0 | 0 | -5.7 / -8.4 | 0.24 / 2.06 |

Held misses fewer points but not none, loses half the vibrato at -12 st with echo
on, and at key 48 also fails the proposed readings. Even keeps the vibrato and
gains nothing. So neither is used. At keys 60 and 72 neither misses a point. In
all six setups both still have single colour windows above 6 dB.

### Other instruments, default patches, key 60 (Nekobi: 48)

"Distance" is how far each shifter's octave up and down is from the plugin's own
octaves, in dB; the shifter with the smaller one is used.

| Instrument | Does the wheel follow the curve today? | grain | tape | Use |
|---|---|---|---|---|
| Delay Lama (VST2) | no, changes the vowel | 5.4 | 31.0 | grain |
| Nekobi (VST3) | no | 5.5 | 8.5 | grain |
| Dexed (VST3) | no, about a quarter of the depth | 67.5 | 21.0 | tape |
| OB-Xf (VST3) | no, stops at about 2 st | 3.3 | 0.2 | tape |
| Surge XT (VST3) | up yes, down stops at about 2 st | 3.2 | 0.1 | tape |
| ADLplug (VST2) | yes | 20.1 | 9.9 | tape |
| Vitalium (VST3) | yes | 3.1 | 0.2 | tape |
| YANES (CLAP) | yes | 19.6 | 0.2 | tape |

Five of these eight instruments get drawn curves wrong today, not only Delay
Lama. On the seven others tape's median error was under 1 cent wherever a pitch
could be read. The choice was the same at keys 48, 60 and 72, except for Nekobi,
which picks tape at 72.

**What v1950 picks** (`Shifter::pick`, D2: compared a quarter second into the
note, majority of three keys): the same as the table for all eight. Tape has to
be 1.4 times closer to win, not just closer, because it also changes the note's
timing, which these distances do not show.

That factor was set knowing the table, to settle Nekobi, where neither shifter is
close (6 to 11 dB) and voiced / tape is 1.0, 1.2 and 1.3 at keys 48, 60 and 72.
So Nekobi's match is a fit, not a test of the rule. A plain waveform two octaves
below its key has 1.5 and has to stay tape; 1.5 was tried first and turned it.
Delay Lama has 0.2 or less, the other six 2.2 or more on every key.

Nine instruments outside the table, three runs each: Odin2 (1.7 to 2.1), Virtual
FM-1, js80p, CardinalSynth and OPNplug pick tape. JC303 (1.1 to 1.3) and KR-106
(1.0 to 1.5) pick voiced; with "just closer" both picked tape. In both, neither
shifter is close (4 to 13 dB). Geonkick picks voiced either way. OneTrick CHONK
picks voiced although neither fits it (15 to 51 dB). KR-106 varies from note to
note, so the choice has to be made once per patch and kept.

## 3. Decisions

| # | Decision |
|---|---|
| D1 | **Every** hosted instrument uses this path, including those whose wheel works. One law, no per-plugin list. |
| D2 | The shifter is chosen per instrument patch, not per note, so a melody keeps one character. The copy plays keys 48, 60 and 72 and their octaves, voiced and tape are compared with those octaves, tape wins a key when it is 1.4 times closer, and the majority wins. No clear pitch means tape. |
| D3 | A note's **effective curve** = its drawn curve, or else the legacy glide in force while it sounds (a glide's last value holds until the next glide, as today), plus its tuning offset (section 7). After note-off the last value holds through the release. |
| D4 | The copy also replays the pattern's CC, pressure, per-note aftertouch and recorded wheel messages, so the bent note gets the same expression. |
| D5 | If the audio is not ready, or a copy cannot be opened, the note plays **unbent** on the live plugin and the status line says so. It never falls back to the wheel and is never silent. |
| D6 | Script synths keep their exact `bend()` call. They move to private copies in step 9, only to stop one bent note from bending the others. |

## 4. Chords and overlaps

- Each bent note is rendered alone, so any number of overlapping notes can each
  follow their own curve. Unbent notes keep playing on the live plugin, unbent.
- **Limit: 32 bent notes sounding at once per track.** Further ones play unbent
  (D5). The audio thread needs a fixed-size voice list.
- **Limit: one-voice synths.** On a mono synth such as Delay Lama a new note
  normally cuts off the last one. A bent note is not cut off, and does not cut
  off others, so overlapping notes sound together.
- **Limit: portamento.** A bent note does not slide in from the note before it.
- **Limit: a patch that plays several pitches from one key** bends as a whole.
- **Limit: the plugin's own echo** is bent together with the note.

## 5. Latency, quality and CPU

**Latency: none added.** The audio exists before the playhead arrives. Two
offsets must match, or a bent note drifts against its neighbours:

- Export already removes a plugin's reported latency
  (`render_midi_vst_aligned`), so the bent audio starts exactly on the note.
- Live, the plugin sounds late by its reported latency, plus a delay when the
  audio driver's block is not a multiple of the 512 samples slooper feeds plugins
  (read from the code, not measured). The bent audio must start late by the same
  amount.

**CPU.** The audio thread only adds finished samples. On the worker, per second
of note (probe code, not optimised; averages over the whole -24 to +24 st test
curve):

| Work | Measured |
|---|---|
| Plugin render | 145x to 2,230x real time |
| Tape | 35 to 47 ms |
| Voiced (v1950) | 31 to 187 ms, worst on low notes |
| Choosing the shifter | 0.2 to 0.6 s, once per patch |
| Opening a private copy | 1 to 200 ms, once per instrument |

Tape at +24 st needs up to four times as much plugin audio.

**Quality at +/-24 st.** Grain kept Delay Lama's vowel within 4.9 dB there. Tape
keeps the pitch exact, but the sound's own motion runs four times faster at
+24 st and four times slower at -24 st, so a plucked note bent far up dies away
sooner. The sampler behaves the same way.

**Near-instant jumps.** Wherever the note was still sounding, a tape reading that
starts right at the jump already has the new pitch. Grain did the same, except on
ADLplug's jump from -24 to +24 st, where no pitch could be read; D2 picks tape
there. No jump left a click: the largest sample step was 1.12x the largest
one around it.

**Memory.** 192 KB per second of bent note at 48 kHz. Release tails stop at
silence or after 10 s. At 512 MB the least recently used notes are dropped and
rendered again when needed.

## 6. Playback, preview and export

- **One cache for all three.** Delay Lama does not repeat itself exactly: two
  renders of one note differ. Export therefore reuses the audio you heard.
- **Two layers.** The unbent render is kept apart from the bent result, so
  dragging a curve point only repeats the shift (tape renders again when it needs
  more audio).
- **When it renders:** on project load, and after any change to the note, curve,
  tempo, tuning, sample rate or instrument, once the change has settled.
- **Playback** uses the new audio from the next time the note starts.
- **Roll preview** waits for the notes it is about to play. If they are not ready
  in 500 ms it starts anyway (D5).
- **Stop, seek and mute** fade bent voices out over 5 ms. Starting in the middle
  of a note works as for ordinary notes: playback skips it, the roll preview
  plays the rest of it.
- **Limit:** a bent note does not follow a plugin knob or hardware controller
  moved while it sounds. It catches up on the next start. Automation of a plugin
  parameter is replayed into the copy for playback; export ignores automation
  today and that stays so.
- Threads: one worker per project. Only that worker calls `process` on a copy.
  Copies open through the existing plugin-thread path and are reused between
  notes. Finished buffers are freed off the audio thread.

## 7. Tuning (EDO and A4 reference)

`stage_edo` sends these offsets on the wheel for plugins without per-note tuning.
On Delay Lama that changes the vowel of every note, the same fault as the curves.

- **Bent notes:** the offset is added to the curve (D3). No wheel message.
- **Unbent pattern notes** on those plugins: treated as a bent note with a flat
  curve (step 8). In a retuned project this renders every distinct note, which is
  slower to prepare.
- **Live keys** cannot be rendered ahead, so they keep the wheel. This limit
  stays, and must be in the user docs.
- Plugins with per-note tuning (CLAP, VST3) keep it for unbent notes.
- **Recorded wheel lanes and the hardware wheel** stay raw MIDI. For pattern
  notes slooper adds no tuning offset to them once step 8 is in; live keys keep
  today's sum of wheel and offset.

## 8. Two faults found on the way

Both must be fixed first, because this design depends on them.

1. **Recorded wheel rides are lost.** A pattern with a recorded wheel lane rising
   to 5.13 st was saved and loaded twice. The first load turned the lane into
   glide segments. The second turned those into one drawn curve that stops at
   0.73 st; the rest was gone. The same mix-up works the other way: a saved curve
   is also written as wheel messages, and the one at the note's end survives
   loading and reaches the plugin.
2. **Private copies lose state.** `spawn_entry_private` copies parameter values,
   and saved state only for VST3. A VST2 program or state chunk and CLAP state
   are left out. Such a patch also exported with the wrong sound (reproduced on
   fixtures). **Fixed in v1890**: `StageEntry::live_patch`.

## 9. Rejected

- **Shift live, on helper copies of the plugin.** Works for chords only with one
  running copy per overlapping note, all on the audio thread. The shifter must
  also wait for two periods of sound, about 30 ms on a low note. Drawn curves are
  known ahead, so nothing is gained.
- **Shift the track's whole instrument output.** Cheapest, but one bent note
  bends every note sounding with it.
- **Give each bent note its own MIDI channel (MPE).** Still the wheel, so it still
  depends on the synth.
- **CLAP and VST3 per-note tuning for curves.** A plugin can advertise it without
  obeying it, and VST2 has none. Possible later as a saving, if checked by
  measuring.
- **Drive the plugin's own pitch or portamento controls.** Different in every
  plugin, and Delay Lama has no pitch control.
- **Only one shifter.** Grain is 3 to 19 dB further from the real octaves on
  synths where tape is nearly exact; tape destroys Delay Lama's vowel.
- **A list of plugins with a broken wheel.** Five of eight failed, and the list
  would never be complete.

## 10. Steps

In order. Each is one card.

1. **Keep recorded wheel lanes apart from curves in saved patterns.** Mark
   recorded and imported lanes in the file. A baked curve is never read back as a
   wheel lane, and a wheel lane never becomes a curve until the user edits it.
   *Check: the round trip in section 8 keeps every message; a saved curve loads
   with no wheel messages.*
2. **Give private plugin copies the full patch:** VST2 chunk and program, CLAP
   state. *Check: a copy sounds like the live plugin after a preset change.*
3. **Add the bent-note renderer with tape:** effective curve, single-note render,
   varying-speed read. Offline function, not connected yet. *Check: within 5
   cents on the fixture synth at holds and glides across +/-24 st.*
   **Built in v1930**: `src/audio/bent_note.rs`, worst error 0.8 cents. The
   caller opens the copy and makes the choice of shifter.
4. **Add the formant-preserving shifter selection.** Use harmonic resynthesis as the reference for a voiced instrument; keep the existing tape baseline. *Check: on Delay Lama
   at keys 48, 60 and 72, echo on and off, no point is missed by both readers and
   colour stays under 6 dB; roughness at -24 st is lower than in section 2; the
   choices match section 2.
   Compare early in the note: at 1 s Dexed's patch has faded and the figures are
   poor.*
   **Built in v1950**: `src/audio/voice_shift.rs`, `Shifter::pick`. Not met as
   written: at key 48 the old readers miss 3 points, and in 2 of 6 setups (3
   before v2051) the old roughness reading is higher than for `grain`, and single colour windows reach
   12.3 dB. Accepted on 2026-12-29 by the replacement check in section 2 (v2051),
   which all six setups pass. A voice at
   exactly the right pitch with Delay Lama's levels fails both too, but one with
   other levels passes the first, see "The built shifter" in section 2. The caller
   has to keep the choice per patch.
5. **Export bent notes through the renderer.** *Check: no wheel or RPN0 message
   from a curve in an export; a bent note over a held note leaves the held note's
   pitch alone.*
   **Built in v2380**: `src/audio/bent_track.rs` splits a track into what the
   plugin plays and the bent notes; `OfflineRender::render_instrument` adds the
   two together. For step 6:
   - Controllers and glides carry over from earlier clips. A recorded wheel
     message ends a glide's hold.
   - A copy is only used again for a note that starts after the last message it
     has heard, so no controller value from later in the song leaks into a note.
   - Drawing or playing a curve still raises the live track's bend range to the
     curve's depth, and the range from before is not kept. An export then takes
     the range its recorded wheel needs (at least the default), so the wheel moves
     the pitch as far as without the curve. **Left for step 7:** stop raising it.
     Until then a plugin that ignores RPN 0 can bend a recorded wheel too far or
     too little there, a wheel recorded deeper than the picked range is no longer
     cut off at it, and a range raised by a curve that was later made shallower
     or deleted looks picked.
   - If a copy cannot be opened, the notes play unbent and only the log says so.
     The status line (D5) is not wired up for exports.
   - The limit of 32 voices (section 4) does not apply to exports.
6. **Play bent notes live:** cache, worker, voice list, D5. *Check: same as step
   5 in playback; the audio thread allocates nothing; the bent note lines up with
   an unbent one at 256, 512 and 1024 frames.*
7. **Preview bent notes in the roll.** Then delete the curve-to-wheel code
   (`KIND_CURVE` for hosted plugins, `curve_wire`), and update USAGE.md and the
   changelog's known limitation. *Check: dragging a point on Delay Lama is heard
   as pitch.*
8. **Tune unbent pattern notes without the wheel** (section 7). *Check: Delay
   Lama in 24-EDO keeps its vowel.*
9. **Play bent script-synth notes on their own copies.** *Check: in a two-note
   chord with one curve, only that note bends.*

After step 7 the user's report is fixed in playback, preview and export. Steps 8
and 9 close the remaining gaps.

## 11. Run the probe

```sh
export WINELOADER=$HOME/Tools/winege/bin/wine64   # Delay Lama only, see host-notes.md
cargo run --profile citest --example bent_note_probe -- \
  "$HOME/.vst/yabridge/Delay Lama.so" V2 60 /path/to/an/existing/folder
```

The last argument is optional and saves `unbent`, `wheel`, `voiced` and `tape` as
WAV files. `PROBE_ECHO_OFF=1` turns Delay Lama's echo off. `PROBE_SHIFTER` puts
something else in the place of `voiced`: the prototypes `grain` and `harmonic`,
or the reader checks `truth`, `off60`, `octave` and `rough`. `PROBE_NUDGE` moves
the points by that many samples.
