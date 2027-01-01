// v3080 (card t_f16476a4): a stretched audio clip keeps its pitch and its other
// edge, and playback and export are the same samples.

const V3080_SR: usize = 48_000;
/// Where the 440 Hz part of the source ends and the 880 Hz part begins.
const V3080_TURN: usize = 36_000;

/// One second: 440 Hz, then 880 Hz for the last quarter.
fn v3080_source() -> Arc<[f32]> {
    (0..V3080_SR)
        .map(|i| {
            let hz = if i < V3080_TURN { 440.0 } else { 880.0 };
            0.5 * (std::f64::consts::TAU * hz * i as f64 / V3080_SR as f64).sin() as f32
        })
        .collect()
}

fn v3080_engine(clips: &[Clip], assets: Vec<Arc<[f32]>>) -> Arc<Engine> {
    let e = Engine::new();
    e.set_sample_rate(V3080_SR as u32);
    let mut arr = Arrangement::new();
    for c in clips {
        arr.insert(0, 0, *c);
    }
    e.set_project(Arc::new(assets), Arc::new(arr), 160_000);
    e
}

/// The pitch of `x`, from its rising zero crossings.
fn v3080_hz(x: &[f32]) -> f64 {
    let up: Vec<usize> = (1..x.len()).filter(|&i| x[i - 1] <= 0.0 && x[i] > 0.0).collect();
    (up.len() - 1) as f64 * V3080_SR as f64 / (up[up.len() - 1] - up[0]) as f64
}

fn v3080_diff(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

#[test]
fn v3080_half_and_double_keep_pitch_and_the_other_edge() {
    let alen = V3080_SR as u64;
    let plain = Clip::new(0, 50_000);
    for (clip, from, to) in [
        (plain.stretch_right_to(50_000 + alen / 2, alen), 50_000, 74_000),
        (plain.stretch_right_to(50_000 + alen * 2, alen), 50_000, 146_000),
        (plain.stretch_left_to(98_000 - alen / 2, alen), 74_000, 98_000),
        (plain.stretch_left_to(98_000 - alen * 2, alen), 2_000, 98_000),
    ] {
        let e = v3080_engine(&[clip], vec![v3080_source()]);
        let out = e.render_project().expect("project renders");
        // It fills exactly the requested span.
        assert!(out[..from].iter().chain(&out[to..]).all(|x| *x == 0.0), "{from}..{to}: silent outside");
        for edge in [from..from + 120, to - 120..to] {
            assert!(out[edge.clone()].iter().any(|x| x.abs() > 0.3), "{from}..{to}: sound at {edge:?}");
        }
        // Both pitches are kept, and the change sits at three quarters.
        let turn = from + (to - from) * 3 / 4;
        let (low, high) = (v3080_hz(&out[from..turn - 1_500]), v3080_hz(&out[turn + 1_500..to]));
        assert!((low - 440.0).abs() < 2.0 && (high - 880.0).abs() < 4.0, "{from}..{to}: {low} Hz, {high} Hz");
        // No clicks: no step steeper than the source has.
        let steep = |x: &[f32]| x.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(steep(&out[from..to]) < 1.5 * steep(&v3080_source()), "{from}..{to}: {}", steep(&out[from..to]));
    }
}

#[test]
fn v3080_playback_is_the_export_and_allocates_nothing() {
    let alen = V3080_SR as u64;
    let trimmed = Clip { cut: 7_001, play_len: Some(20_000), fade_in: 900, fade_out: 2_000, gain: 0.7, ..Clip::new(0, 4_000) };
    let clips = [trimmed.stretch_right_to(44_000, alen), Clip::new(0, 60_000).stretch_right_to(84_000, alen)];
    let e = v3080_engine(&clips, vec![v3080_source()]);
    // An export starts from the arrangement as edited, not from what plays.
    let (assets, arr, len) = e.src_proj.lock().unwrap().clone().unwrap();
    assert!(!arr.tracks[0].lanes[0].clips[0].stretch.is_identity());
    let project = OfflineProject { assets, arr, len, ..e.published_offline_project() };
    let export = e.offline_render(project).prepare().render_project().expect("export renders");

    let mut p = v117_proc(&e);
    e.set_transport(true);
    let n = 512;
    let io = V117Io { out: vec![0.0; n] };
    let mut midi = Vec::new();
    // The first clip a new callback plays, stretched or not, sizes its buffers.
    e.seek_to(5_000);
    p.process_block(n, &mut midi, &io);
    p.process_block(n, &mut midi, &io);
    e.seek_to(0);
    let mut live = Vec::new();
    for b in 0..90_000 / n {
        let allocs = crate::testing_alloc::allocs_during(|| p.process_block(n, &mut midi, &io));
        assert_eq!(allocs, 0, "block {b}");
        live.extend_from_slice(&io.out);
    }
    assert!(live[43_000] != 0.0 || live[43_001] != 0.0, "the stretched half plays");
    let worst = v3080_diff(&live, &export[..live.len()]);
    assert!(worst < 1e-6, "playback and export differ by {worst}");
}

/// Splitting a stretched clip changes nothing you hear.
#[test]
fn v3080_split_pieces_play_as_one() {
    let alen = V3080_SR as u64;
    for play_len in [None, Some(40_003)] {
        for want in [17_001, 31_003, 99_991] {
            let whole = Clip { cut: 11, play_len, ..Clip::new(0, 1_000) }.stretch_right_to(1_000 + want, alen);
            let (l, r) = whole.split_at(1_000 + want / 3, alen).unwrap();
            let (m, r) = r.split_at(1_000 + want / 2, alen).unwrap();
            let one = v3080_engine(&[whole], vec![v3080_source()]).render_project().unwrap();
            let three = v3080_engine(&[r, l, m], vec![v3080_source()]).render_project().unwrap();
            let worst = v3080_diff(&one, &three);
            assert!(worst < 1e-6, "{play_len:?} to {want}: {worst}");
        }
    }
}

/// Whatever the trims, pads and splits: every clip keeps its place on the
/// timeline and only reads inside its buffer.
#[test]
fn v3080_bake_moves_no_clip() {
    let mut seed = 3u64;
    let mut rnd = move |n: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % n
    };
    let cache = std::sync::Mutex::new(Vec::new());
    for i in 0..400 {
        let most = [90, 3_000, 3_000][rnd(3) as usize];
        let alen = 1 + rnd(most);
        let assets: Arc<AssetTable> = Arc::new(vec![(0..alen).map(|i| (i as f32 * 0.1).sin()).collect()]);
        let mut arr = Arrangement::new();
        for _ in 0..3 {
            let c = Clip {
                cut: rnd(alen + 1),
                pre_pad: rnd(2) * rnd(500),
                play_len: (rnd(2) == 0).then(|| 1 + rnd(alen * 2)),
                ..Clip::new(0, rnd(5_000))
            };
            let c = c.stretch_right_to(c.pos + 1 + rnd(6_000), alen);
            match c.split_at(c.pos + 1 + rnd(3_000), alen) {
                Some((l, r)) => [r, l].into_iter().for_each(|c| arr.insert(0, 0, c)),
                None => arr.insert(0, 0, c),
            }
        }
        let arr = Arc::new(arr);
        let (table, out) = derive_stretch(&cache, assets.clone(), arr.clone());
        for (was, now) in arr.tracks[0].lanes[0].clips.iter().zip(&out.tracks[0].lanes[0].clips) {
            let len = table[now.asset as usize].len() as u64;
            assert_eq!((was.pos, was.end(alen)), (now.pos, now.end(len)), "{i}: {was:?} became {now:?}");
            let heard = |c: &Clip, len| c.data_end(len).min(c.end(len)).max(c.data_start());
            let (a, b) = (heard(was, alen), heard(now, len));
            // A split can round a source sample away from its right half.
            let slack = if was.stretch.is_identity() { 0 } else { 1 + was.stretch.to_timeline(1) };
            assert!(a.abs_diff(b) <= slack, "{i}: sounds to {a}, now {b}: {was:?} became {now:?}");
            assert!(now.cut + (now.read_end(len).max(now.data_start()) - now.data_start()) <= len.max(now.cut), "{i}");
            assert!(now.stretch.is_identity() || was.data_len(alen) == 0 || was.play_len == Some(0), "{i}: still stretched {now:?}");
        }
        cache.lock().unwrap().clear();
    }
    // Nothing stretched: the project goes through untouched.
    let (assets, mut arr) = (Arc::new(vec![v3080_source()]), Arrangement::new());
    arr.insert(0, 0, Clip::new(0, 5));
    let arr = Arc::new(arr);
    let (a, r) = derive_stretch(&cache, assets.clone(), arr.clone());
    assert!(Arc::ptr_eq(&a, &assets) && Arc::ptr_eq(&r, &arr));
}

/// Moving a clip must not stretch anything again, in large projects either.
#[test]
fn v3080_stretches_are_rendered_once() {
    let alen = V3080_SR as u64;
    let clips: Vec<Clip> = (0..40).map(|i| Clip::new(0, i * 3_000).stretch_right_to(i * 3_000 + 2_000 + i, alen)).collect();
    let e = v3080_engine(&clips, vec![v3080_source()]);
    let before = e.assets();
    assert_eq!(before.len(), 41, "the source and one buffer per clip");
    let (assets, arr, len) = e.src_proj.lock().unwrap().clone().unwrap();
    let mut moved = (*arr).clone();
    moved.tracks[0].lanes[0].clips[7].pos += 90_000;
    e.set_project(assets.clone(), Arc::new(moved), len);
    let after = e.assets();
    assert_eq!(after.len(), 41);
    assert!(after.iter().all(|a| before.iter().any(|b| Arc::ptr_eq(a, b))), "a stretch was rendered again");
    // Clips that are gone do not pile up.
    e.set_project(assets, Arc::new(Arrangement::new()), len);
    assert_eq!(e.bake_cache.lock().unwrap().len(), 16);
}

/// A stretched clip that also follows the tempo gets both.
#[test]
fn v3080_stretch_then_tempo() {
    let mut map = crate::tempo::TempoMap::single(120, 4, 1);
    let second = map.insert(1).unwrap(); // from 96 000 on, half the tempo
    map.set(second, 60, 4, 4, 1).unwrap();
    let clip = Clip { follow: crate::tempo::Follow::Rhythm, ..Clip::new(0, 48_000) };
    let e = v3080_engine(&[clip.stretch_right_to(48_000 + 72_000, V3080_SR as u64)], vec![v3080_source()]);
    e.set_tempo_map(Some(Arc::new(map.compile(V3080_SR as u32))));
    let out = e.render_project().expect("project renders");
    // 48 000 of its 72 000 samples play before the change, the rest twice as long.
    let end = out.iter().rposition(|x| x.abs() > 1e-4).unwrap() + 1;
    assert!(end.abs_diff(144_000) < 60, "sounds to {end}");
    let low = v3080_hz(&out[50_000..94_000]);
    assert!((low - 440.0).abs() < 2.0, "{low} Hz");
}
