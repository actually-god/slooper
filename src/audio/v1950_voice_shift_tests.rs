// v1950 (card t_492f8f04): the shifter that keeps formants, and the choice
// between it and tape.

use super::bent_note::Shifter;

/// Level at `hz` of a voice with two formants, fixed in Hz.
fn v1950_vowel(hz: f64) -> f64 {
    let peak = |at: f64, width: f64| 1.0 / (1.0 + ((hz - at) / width).powi(2)).sqrt();
    0.1 * (peak(700.0, 130.0) + 0.5 * peak(1800.0, 200.0))
}

/// Cycles of a note at `hz` after `t` seconds, with 20 cents of vibrato.
fn v1950_cycles(hz: f64, t: f64) -> f64 {
    let rate = std::f64::consts::TAU * 5.0;
    hz * (t + 0.0116 * (1.0 - (rate * t).cos()) / rate)
}

fn v1950_tone(hz: f64, t: f64, level: impl Fn(f64) -> f64) -> f64 {
    let turn = std::f64::consts::TAU * v1950_cycles(hz, t);
    (1..=(9000.0 / hz) as usize).map(|k| level(k as f64) * (turn * k as f64).cos()).sum()
}

/// Sings: formants stay where they are on every key.
fn v1950_voice(hz: f64, t: f64) -> f64 {
    v1950_tone(hz, t, |k| v1950_vowel(k * hz))
}

/// The same waveform on every key, like most synths. Low keys have a thousand
/// harmonics and tests repeat the same samples, so each is only summed once.
fn v1950_wave(hz: f64, t: f64) -> f64 {
    thread_local!(static SEEN: std::cell::RefCell<std::collections::HashMap<[u64; 2], f64>> = Default::default());
    let sum = || v1950_tone(hz, t, |k| 0.2 / k);
    SEEN.with_borrow_mut(|s| *s.entry([hz, t].map(f64::to_bits)).or_insert_with(sum))
}

/// No pitch at all, but the same noise every time.
fn v1950_noise(hz: f64, t: f64) -> f64 {
    let mut x = ((t * 48_000.0).round() as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ hz.to_bits();
    x = (x ^ (x >> 31)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    ((x ^ (x >> 29)) & 0xFFFF) as f64 / 65_536.0 - 0.5
}

fn v1950_synth(tone: fn(f64, f64) -> f64, lat: usize, release: usize) -> V1930Synth {
    V1930Synth { tone, ..V1930Synth::new(lat, release) }
}

fn v1950_render(p: &Pattern, copy: &V1930Synth, shifter: Shifter) -> Vec<f32> {
    v1930_note(p).render(copy, &crate::vsthost::HostTransport::idle(), shifter).expect("alive")
}

fn v1950_hz(key: u8) -> f64 {
    440.0 * ((key as f64 - 69.0) / 12.0).exp2()
}

/// Amplitude and phase (in turns) of partial `k` around sample `at`, following
/// `cycles`, the pitch the note should have. A wrong pitch reads as silence.
fn v1950_partial(y: &[f32], cycles: &[f64], at: usize, half: usize, k: f64) -> (f64, f64) {
    let (mut re, mut im) = (0.0, 0.0);
    for i in 0..2 * half {
        let w = 0.5 - 0.5 * (std::f64::consts::PI * i as f64 / half as f64).cos();
        let n = at - half + i;
        let (sin, cos) = (std::f64::consts::TAU * k * cycles[n]).sin_cos();
        re += y[n] as f64 * w * cos;
        im -= y[n] as f64 * w * sin;
    }
    (re.hypot(im) * 2.0 / half as f64, im.atan2(re) / std::f64::consts::TAU)
}

/// The whole job at once: over holds, glides and jumps across +/-24 st every
/// harmonic is where the curve puts it, as loud as the vowel makes it there,
/// and nothing lies between the harmonics.
#[test]
fn v1950_voiced_follows_the_curve_and_keeps_the_vowel() {
    let curve = [
        (0.0, 0.0), (0.1, 0.0), (0.2, 1200.0), (0.3, 1200.0), (0.4, 0.0), (0.45, 0.0), (0.4501, -1200.0),
        (0.55, -1200.0), (0.65, -2400.0), (0.8, -2400.0), (0.8001, 2400.0), (0.9, 2400.0), (1.0, 0.0),
    ];
    for key in [48, 60, 72] {
        let p = v1930_pattern(key, 480 * 8, &curve);
        let len = 192_000;
        let y = v1950_render(&p, &v1950_synth(v1950_voice, 300, 0), Shifter::Voiced);
        assert!((y.len() as i64 - len as i64).abs() < 8, "{key}: ends with the note, at {}", y.len());
        let hz = v1950_hz(key);
        let ratio = |i: usize| (p.note_bends[0].cents_at(i as f32 / len as f32) as f64 / 1200.0).exp2();
        let mut cycles = vec![0.0];
        for i in 0..len {
            let own = v1950_cycles(hz, (i + 1) as f64 / 48_000.0) - v1950_cycles(hz, i as f64 / 48_000.0);
            cycles.push(cycles[i] + own * ratio(i));
        }
        let (mut cents, mut colour, mut rough) = (0.0f64, 0.0f64, f64::MIN);
        for at in (12_000..len - 12_000).step_by(3_000) {
            // Four periods each side; not across a jump.
            let f = hz * ratio(at);
            let half = (4.0 * 48_000.0 / f) as usize;
            if [0.45, 0.8].iter().any(|j| ((j * len as f64) as usize).abs_diff(at) < half + 2_000) {
                continue;
            }
            let (mut off, mut count, mut on, mut between) = (0.0, 0.0, 0.0, 0.0);
            let top = v1950_vowel(700.0);
            for k in 1..=(4000.0 / f) as usize {
                let want = v1950_vowel(k as f64 * f);
                let got = v1950_partial(&y, &cycles, at, half, k as f64).0 / ratio(at).sqrt();
                on += got * got;
                between += (v1950_partial(&y, &cycles, at, half, k as f64 + 0.5).0 / ratio(at).sqrt()).powi(2);
                if want > 0.03 * top {
                    off += (20.0 * (got / want).log10()).powi(2);
                    count += 1.0;
                }
            }
            let (a, b) = (at - half / 2, at + half / 2);
            let turn = v1950_partial(&y, &cycles, b, half, 1.0).1 - v1950_partial(&y, &cycles, a, half, 1.0).1;
            let drift = (turn - turn.round()) / (cycles[b] - cycles[a]);
            cents = cents.max((1200.0 * (1.0 + drift).log2()).abs());
            colour = colour.max((off / count).sqrt());
            rough = rough.max(10.0 * (between / on).log10());
        }
        eprintln!("v1950 key {key}: {cents:.2} cents, vowel {colour:.2} dB, between harmonics {rough:.1} dB");
        assert!(cents < 5.0, "{key}: {cents:.2} cents off");
        assert!(colour < 3.0, "{key}: the vowel is {colour:.2} dB off");
        assert!(rough < -25.0, "{key}: {rough:.1} dB between the harmonics");
        // A jump clicks no more than the voice itself does.
        let step = |r: std::ops::Range<usize>| r.map(|i| (y[i] - y[i - 1]).abs()).fold(0.0, f32::max);
        for j in [0.45, 0.8].map(|j| (j * len as f64) as usize) {
            let usual = step(j - 6_000..j - 500).max(step(j + 500..j + 6_000));
            let jump = step(j - 200..j + 200);
            assert!(jump < 1.5 * usual, "{key}: a click at {j}, {jump} against {usual}");
        }
    }
}

/// Two ways to sound bad at the right pitch and level. The limits lie between
/// what was measured with and without the code that prevents each one.
#[test]
fn v1950_voiced_is_smooth() {
    let render = |tone, key, curve: &[(f32, f32)]| {
        v1950_render(&v1930_pattern(key, 480 * 4, curve), &v1950_synth(tone, 0, 0), Shifter::Voiced)
    };
    let low = [(0.0, -2400.0), (1.0, -2400.0)];

    // Harmonics that all start together make one spike per period, which clips.
    // 0.85 of it with resonant phases, 0.98 without.
    let f = v1950_hz(60) / 4.0;
    let spike: f64 = (1..(9000.0 / f) as usize).map(|k| v1950_vowel(k as f64 * f) / 2.0).sum();
    let peak = v1890_peak(&render(v1950_voice, 60, &low)[20_000..70_000]) as f64 / spike;
    eprintln!("v1950 peak {peak:.2} of a spike");
    assert!(peak < 0.92, "{peak:.2}");

    // A jump from a dull low note to a bright high one.
    let y = render(v1950_wave, 48, &[(0.0, -2400.0), (0.5, -2400.0), (0.5001, 2400.0), (1.0, 2400.0)]);
    let step = |r: std::ops::Range<usize>| r.map(|i| (y[i] - y[i - 1]).abs()).fold(0.0, f32::max);
    let click = step(47_800..48_400) / step(40_000..47_500).max(step(48_700..56_000));
    eprintln!("v1950 jump {click:.2} times the usual step");
    assert!(click < 1.5, "{click:.2}");
}

/// The fast level changes of an echo must not sound like a second pitch.
#[test]
fn v2051_deep_bend_keeps_adjacent_periods_even() {
    // Two octaves down, a period is longer than a quick change in level: it
    // must not make neighbouring periods unequal. -27.6 dB; -12.7 when levels are
    // averaged over one period only, -7.1 without averaging.
    let p = v1930_pattern(48, 480 * 4, &[(0.0, -2400.0), (1.0, -2400.0)]);
    let tremolo = |hz, t| v1950_voice(hz, t) * (1.0 + 0.8 * (std::f64::consts::TAU * 17.0 * t).sin());
    let y = v1950_render(&p, &v1950_synth(tremolo, 0, 0), Shifter::Voiced);
    let cycles: Vec<f64> = (0..=y.len()).map(|i| v1950_cycles(v1950_hz(48), i as f64 / 48_000.0) / 4.0).collect();
    let (mut on, mut between) = (0.0, 0.0);
    for at in (20_000..76_000).step_by(1_500) {
        for k in 1..100 {
            on += v1950_partial(&y, &cycles, at, 11_744, k as f64).0.powi(2);
            between += v1950_partial(&y, &cycles, at, 11_744, k as f64 + 0.5).0.powi(2);
        }
    }
    let rough = 10.0 * (between / on).log10();
    eprintln!("v2051 between the harmonics {rough:.1} dB");
    assert!(rough < -20.0, "{rough:.1} dB");
}

/// Unlike tape: the release keeps its length and expression comes unmoved.
#[test]
fn v1950_voiced_keeps_the_timing() {
    let mut p = v1930_pattern(60, 960, &[(0.0, 1200.0), (1.0, 1200.0)]);
    p.ccs = vec![Cc { ch: 0, num: 7, val: 127, at: 300 }, Cc { ch: 0, num: 7, val: 32, at: 960 }];
    let copy = v1950_synth(v1950_voice, 700, 9_600);
    let y = v1950_render(&p, &copy, Shifter::Voiced);
    let heard = copy.heard();
    let during: Vec<_> = heard.iter().filter(|m| m.0 >= 0).collect();
    assert_eq!(during, [&(0, [0x90, 60, 100]), &(24_000, [0xB0, 7, 32]), &(48_000, [0x80, 60, 0])]);
    let peak = |r: std::ops::Range<usize>| v1890_peak(&y[r]);
    assert!((0.15..0.45).contains(&(peak(26_000..30_000) / peak(18_000..22_000))), "quieter from tick 960");
    assert!((57_000..=57_600).contains(&y.len()), "note plus release: {}", y.len());
}

/// Without a clear pitch there is nothing to resynthesize: tape bends it.
#[test]
fn v1950_a_note_without_pitch_is_bent_like_tape() {
    let p = v1930_pattern(60, 480, &[(0.0, 700.0), (1.0, -700.0)]);
    // Noise, and noise with a pitch for less than half of its length.
    for tone in [v1950_noise, |hz, t| if t < 0.15 { v1950_voice(hz, t) } else { v1950_noise(hz, t) }] {
        let [voiced, tape] = [Shifter::Voiced, Shifter::Tape].map(|s| v1950_render(&p, &v1950_synth(tone, 0, 0), s));
        assert!(v1890_peak(&tape) > 0.1);
        assert_eq!(voiced, tape);
    }
    // And a sound with a clear pitch is not.
    let [voiced, tape] = [Shifter::Voiced, Shifter::Tape].map(|s| v1950_render(&p, &v1950_synth(v1950_voice, 0, 0), s));
    assert_ne!(voiced, tape);
}

/// Two octaves above this key is past what 48 kHz can hold: silence.
#[test]
fn v1950_voiced_does_not_alias() {
    let p = v1930_pattern(120, 480, &[(0.0, 0.0), (0.4, 0.0), (0.6, 2400.0)]);
    let y = v1950_render(&p, &V1930Synth::new(0, 0), Shifter::Voiced);
    assert!(v1890_peak(&y[2_000..9_000]) > 0.9);
    let top = v1890_peak(&y[15_000..23_900]);
    assert!(top < 0.001, "{top}");
}

/// Every key, short notes and silence: no panic, and no more sound than went in.
#[test]
fn v1950_voiced_survives_any_note() {
    for key in [0, 21, 60, 108, 127] {
        for ticks in [1, 5, 60] {
            for st in [-24.0, 24.0] {
                let p = v1930_pattern(key, ticks, &[(0.0, st * 100.0), (1.0, st * 100.0)]);
                for release in [0, 50, 5_000] {
                    let y = v1950_render(&p, &v1950_synth(v1950_wave, 0, release), Shifter::Voiced);
                    assert!(y.iter().all(|v| v.is_finite() && v.abs() < 4.0), "key {key}, {ticks} ticks, {st} st");
                }
            }
        }
    }
    let p = v1930_pattern(60, 480, &[(0.0, 700.0), (1.0, 700.0)]);
    assert_eq!(v1890_peak(&v1950_render(&p, &v1950_synth(|_, _| 0.0, 0, 0), Shifter::Voiced)), 0.0);
}

/// The instrument's own octaves decide, as in the table of the design.
#[test]
fn v1950_the_choice_fits_the_instrument() {
    let pick = |tone, lat| {
        Shifter::pick(&v1950_synth(tone, lat, 4_800), 48_000, &crate::vsthost::HostTransport::idle())
    };
    assert_eq!(pick(v1950_voice, 0), Some(Shifter::Voiced), "a voice keeps its vowel");
    assert_eq!(pick(v1950_voice, 9_000), Some(Shifter::Voiced), "with latency too");
    assert_eq!(pick(v1950_wave, 0), Some(Shifter::Tape), "one waveform on every key");
    assert_eq!(pick(v1950_noise, 0), Some(Shifter::Tape), "no pitch");
    assert_eq!(pick(|_, _| 0.0, 0), Some(Shifter::Tape), "silence");
    // Patches that sound two octaves away from their key.
    assert_eq!(pick(|hz, t| v1950_wave(hz / 4.0, t), 0), Some(Shifter::Tape), "a sub bass");
    assert_eq!(pick(|hz, t| v1950_wave(hz * 4.0, t), 0), Some(Shifter::Tape), "a whistle");
}

/// Nearly a tie, as on Nekobi: levels a fifth of the way from a waveform to a
/// voice.
/// Tape is a little closer, but it would also change the note's timing.
#[test]
fn v1950_a_near_tie_keeps_the_timing() {
    let between = |hz: f64, t: f64| v1950_tone(hz, t, |k| v1950_vowel(k * hz).powf(0.18) * (0.2 / k).powf(0.82));
    let tp = crate::vsthost::HostTransport::idle();
    let far = Shifter::distances(&v1950_synth(between, 0, 4_800), 48_000, &tp).expect("alive");
    eprintln!("v1950 near tie {far:.1?}");
    assert!(far.iter().flatten().all(|(voice, tape)| *voice > 1.05 * tape), "tape is closer: {far:?}");
    assert_eq!(Shifter::pick(&v1950_synth(between, 0, 4_800), 48_000, &tp), Some(Shifter::Voiced));
}

/// The rule on the distances measured with the real plugins, which CI does not
/// have: the eight of the design's table, and Odin2 as the closest one to turn.
#[test]
fn v1950_the_rule_matches_the_table() {
    let cases = [
        ("Delay Lama", [(3.5, 27.1), (2.4, 26.1), (3.4, 26.1)], Shifter::Voiced),
        ("Nekobi", [(6.5, 6.4), (7.8, 6.4), (11.3, 8.5)], Shifter::Voiced),
        ("Dexed", [(28.7, 6.3), (31.8, 6.2), (33.2, 6.2)], Shifter::Tape),
        ("OB-Xf", [(2.7, 0.8), (3.0, 1.0), (3.6, 0.6)], Shifter::Tape),
        ("Surge XT", [(3.0, 0.1), (3.0, 0.0), (3.0, 0.0)], Shifter::Tape),
        ("ADLplug", [(17.6, 5.8), (15.8, 2.8), (8.5, 3.7)], Shifter::Tape),
        ("Vitalium", [(3.0, 0.0), (3.0, 0.0), (3.1, 0.0)], Shifter::Tape),
        ("YANES", [(11.5, 0.2), (11.4, 0.2), (5.6, 0.2)], Shifter::Tape),
        ("Odin2", [(2.9, 1.5), (2.7, 1.4), (2.4, 1.4)], Shifter::Tape),
    ];
    for (name, far, want) in cases {
        assert_eq!(Shifter::choose(&far.map(Some)), want, "{name}");
    }
    assert_eq!(Shifter::choose(&[Some((1.0, 9.0)), None, None]), Shifter::Tape, "one clear key is not most");
    let (sings, synth) = (Some((1.0, 9.0)), Some((9.0, 1.0)));
    assert_eq!(Shifter::choose(&[sings, synth, sings]), Shifter::Voiced, "two keys of three are most");
}
