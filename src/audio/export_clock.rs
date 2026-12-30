//! v2550: the tempo and beat position an export hands to synced effects and hosted
//! plugins. Playback works them out once per audio block (`Proc::sync_for`,
//! `Proc::host_tp_for`); an export asks here, by timeline position, with the same
//! rules. A tempo curve moves no clip and no note, in playback or in an export.
use super::export_curves::Curve;
use crate::fx::SyncInfoV1;
use crate::tempo::CompiledMap;
use crate::vsthost::HostTransport;

pub(super) struct Clock<'a> {
    /// Only a map made for this sample rate.
    map: Option<std::sync::Arc<CompiledMap>>,
    sr: u32,
    /// The tempo set by hand: it applies before the first tempo clip.
    bpm: u32,
    beats: u32,
    curve: Curve<'a>,
}

impl<'a> Clock<'a> {
    pub(super) fn new(
        map: Option<std::sync::Arc<CompiledMap>>, sr: u32, bpm: u32, beats: u32, curve: Curve<'a>,
    ) -> Self {
        Self { map: map.filter(|m| m.sample_rate() == sr), sr, bpm, beats, curve }
    }

    fn sections(&self) -> Option<&CompiledMap> {
        self.map.as_deref().filter(|m| m.len() > 1)
    }

    /// Whether the tempo can change along the timeline. If not, one reading holds.
    pub(super) fn moves(&self) -> bool {
        self.sections().is_some() || !self.curve.is_empty()
    }

    /// What a scripted effect is told at timeline position `pos`. Several time
    /// sections set the tempo themselves, like in playback.
    pub(super) fn sync(&self, pos: u64) -> SyncInfoV1 {
        let (at, sr) = (pos as i64, self.sr.max(1) as f64);
        if let Some(m) = self.sections() {
            let (bpm, bar_q, q) = m.sync_at(pos);
            return SyncInfoV1::block_at(at, true, bpm, bar_q, sr, q);
        }
        let bpm = self.curve.at(pos).map_or(self.bpm, crate::automation::curve_bpm);
        let den = self.map.as_deref().map_or(4, CompiledMap::lone_den);
        SyncInfoV1::block(at, true, bpm as f64, self.beats.max(1) as f64 * 4.0 / den as f64, sr)
    }

    /// The same for a hosted plugin, with the exact time signature and bar.
    pub(super) fn host(&self, pos: u64) -> HostTransport {
        HostTransport::live(&self.sync(pos), self.map.as_deref(), self.beats)
    }
}
