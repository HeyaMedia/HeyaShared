//! The two decks the callback mixes: PCM at the mixing rate, the play
//! position, gains and fades. Ported from Hibiki's `deck/manager.rs`.

use std::collections::VecDeque;

use crossbeam_channel::{Receiver, Sender};

use super::blend::Blend;
use super::crossfade::GainCurve;
use super::envelope::PlaybackEnvelope;
use super::stretch::Stretch;
use super::types::{DeckId, SampleBatch, SeekRequest, TrackMeta};

/// Prepare the initial stereo samples for a streamed `AudioCommand::LoadDeck`.
/// Call this on the decoder thread. The callback never grows the ring.
pub fn prepare_pcm_ring(samples: &mut Vec<f32>, rate: u32, ahead_seconds: u64) {
    // In addition to the decode-ahead window, allow three seconds behind
    // the playhead and a batch that was sent before the decoder paused.
    let capacity = rate as usize * (ahead_seconds as usize + 4) * 2;
    let used = samples.len();
    if used < capacity {
        samples.reserve_exact(capacity - used);
        samples.resize(capacity, 0.0);
        samples.truncate(used);
    }
}

/// A fade curve advanced one frame at a time.
#[derive(Debug, Clone)]
pub struct FadeCurve {
    pub values: GainCurve,
    gain: Option<f32>,
    pub index: usize,
    pub frames_per_step: f32,
    pub frame_accum: f32,
}

impl FadeCurve {
    pub fn new(values: GainCurve, total_frames: usize) -> Self {
        let frames_per_step = (total_frames as f32 / values.len() as f32).max(f32::EPSILON);
        Self {
            gain: values.value(0),
            values,
            index: 0,
            frames_per_step,
            frame_accum: 0.0,
        }
    }

    pub fn current_gain(&self) -> Option<f32> {
        self.gain
    }

    pub fn stretch_remaining(&mut self, ratio: f32) {
        self.frames_per_step *= ratio;
        self.frame_accum *= ratio;
    }

    pub fn advance_frame(&mut self) {
        if self.index >= self.values.len() {
            return;
        }
        self.frame_accum += 1.0;
        let previous = self.index;
        while self.frame_accum >= self.frames_per_step && self.index < self.values.len() {
            self.frame_accum -= self.frames_per_step;
            self.index += 1;
        }
        if previous != self.index {
            self.gain = self.values.value(self.index);
        }
    }

    pub fn is_finished(&self) -> bool {
        self.index >= self.values.len()
    }
}

pub(super) const PCM_RECLAIM_CAPACITY: usize = 24;

/// The output owner drops this storage after the callback returns.
#[derive(Default)]
pub(super) struct RetiredPcm {
    pub ring: VecDeque<f32>,
    pub batch: Option<SampleBatch>,
    pub receiver: Option<Receiver<SampleBatch>>,
}

#[derive(Debug)]
pub struct DeckState {
    pub playback_id: u64,
    pub played_frames: u64,
    pub stretch: Stretch,
    /// The DJ mix that this song is in.
    pub blend: Option<Blend>,
    pub start_reported: bool,
    pub end_reported: bool,
    /// Interleaved PCM from `sample_offset` on; played samples are trimmed.
    pub samples: VecDeque<f32>,
    /// The read position within `samples`.
    pub position: usize,
    pub meta: Option<TrackMeta>,
    pub sample_rate: u32,
    pub channels: u16,
    pub loaded: bool,
    pub has_started_playing: bool,
    pub fade_gain: f32,
    pub norm_gain: f32,
    pub norm_fade: Option<PlaybackEnvelope>,
    pub fade_curve: Option<FadeCurve>,
    pub fully_decoded: bool,
    pub decode_error: Option<String>,
    /// Samples trimmed from the front (or skipped by a seek).
    pub sample_offset: usize,
    pub generation: u64,
    pub seek_tx: Option<crossbeam_channel::Sender<SeekRequest>>,
    pub batches: Option<Receiver<SampleBatch>>,
    pub(super) partial_batch: Option<(SampleBatch, usize)>,
    pub(super) retire: Option<Sender<RetiredPcm>>,
    /// Dropped with the track, which ends its decoder's wait for the server.
    pub held: Option<std::sync::Arc<()>>,
}

impl Default for DeckState {
    fn default() -> Self {
        Self::new()
    }
}

impl DeckState {
    pub fn new() -> Self {
        Self {
            playback_id: 0,
            played_frames: 0,
            stretch: Stretch::default(),
            blend: None,
            start_reported: false,
            end_reported: false,
            samples: VecDeque::new(),
            position: 0,
            meta: None,
            sample_rate: 44100,
            channels: 2,
            loaded: false,
            has_started_playing: false,
            fade_gain: 1.0,
            norm_gain: 1.0,
            norm_fade: None,
            fade_curve: None,
            fully_decoded: false,
            decode_error: None,
            sample_offset: 0,
            generation: 0,
            seek_tx: None,
            batches: None,
            partial_batch: None,
            retire: None,
            held: None,
        }
    }

    /// Changes loudness normalization, fading when the deck already sounds.
    pub fn set_normalization_gain(&mut self, target: f32, fade_ms: u64) {
        if self.has_started_playing {
            let fade = self.norm_fade.get_or_insert_with(|| {
                let mut fade = PlaybackEnvelope::new();
                fade.set_gain(self.norm_gain);
                fade
            });
            fade.fade_over(target, self.sample_rate, fade_ms);
        } else {
            self.norm_fade = None;
        }
        self.norm_gain = target;
    }

    pub fn next_normalization_gain(&mut self) -> f32 {
        let Some(fade) = self.norm_fade.as_mut() else {
            return self.norm_gain;
        };
        let gain = fade.next_gain();
        if fade.remaining_frames() == 0 {
            self.norm_fade = None;
        }
        gain
    }

    pub fn reset(&mut self) {
        let old = RetiredPcm {
            ring: std::mem::take(&mut self.samples),
            batch: self.partial_batch.take().map(|(batch, _)| batch),
            receiver: self.batches.take(),
        };
        self.recycle(old);
        let rate = self.sample_rate;
        let mut stretch = std::mem::take(&mut self.stretch);
        let retire = self.retire.take();
        stretch.clear();
        *self = Self::new();
        self.stretch = stretch;
        self.sample_rate = rate;
        self.retire = retire;
    }

    pub(super) fn can_recycle(&self) -> bool {
        // Leave room for deck resets at a fade or other transition, including
        // when the output owner has not had a turn since the last block.
        self.retire
            .as_ref()
            .is_none_or(|queue| queue.len() < PCM_RECLAIM_CAPACITY - 6)
    }

    pub(super) fn recycle(&self, pcm: RetiredPcm) {
        if let Some(queue) = &self.retire
            && (pcm.ring.capacity() > 0 || pcm.batch.is_some() || pcm.receiver.is_some())
        {
            let _ = queue.try_send(pcm);
        }
    }

    pub fn position_ms(&self) -> u64 {
        if self.channels == 0 || self.sample_rate == 0 {
            return 0;
        }
        (((self.sample_offset as u128 + self.position as u128) * 1000)
            / (self.sample_rate as u128 * self.channels as u128))
            .min(u64::MAX as u128) as u64
    }

    /// How fast the song plays when the listener chose `rate`.
    pub fn tempo(&self, rate: f64) -> f64 {
        self.blend.as_ref().map_or(rate, |b| rate * b.speed())
    }

    pub fn renderable(&self, rate: f64) -> usize {
        if !self.loaded || self.channels == 0 {
            return 0;
        }
        let available =
            self.samples.len().saturating_sub(self.position) / usize::from(self.channels);
        self.stretch.renderable(
            available,
            self.sample_rate,
            self.tempo(rate),
            self.fully_decoded || self.decode_error.is_some(),
        )
    }

    pub fn duration_secs(&self) -> f32 {
        if let Some(meta) = &self.meta {
            if meta.duration_ms > 0 {
                return meta.duration_ms as f32 / 1000.0;
            }
        }
        if !self.fully_decoded || self.channels == 0 || self.sample_rate == 0 {
            return 0.0;
        }
        (self.sample_offset + self.samples.len()) as f32
            / (self.sample_rate as f32 * self.channels as f32)
    }

    /// Keeps about two seconds behind the play position of a streamed deck:
    /// a backward seek beyond them asks the decoder again.
    pub fn trim_played_samples(&mut self) {
        if self.seek_tx.is_none() {
            return;
        }
        let second = self.sample_rate as usize * self.channels as usize;
        if second == 0 || self.position < second * 3 {
            return;
        }
        let remove = ((self.position - second * 2) / second) * second;
        // A prefix drain advances the ring head without moving its remaining PCM.
        self.samples.drain(..remove);
        self.sample_offset += remove;
        self.position -= remove;
    }

    pub fn is_finished(&self) -> bool {
        self.loaded && self.fully_decoded && self.position >= self.samples.len()
    }

    pub fn key(&self) -> u64 {
        self.meta.as_ref().map_or(0, |m| m.key)
    }

    pub fn album(&self) -> &str {
        self.meta.as_ref().map_or("", |m| m.album.as_str())
    }
}

pub struct DeckManager {
    pub deck_a: DeckState,
    pub deck_b: DeckState,
    active: DeckId,
}

impl Default for DeckManager {
    fn default() -> Self {
        Self::new()
    }
}

impl DeckManager {
    pub fn new() -> Self {
        Self {
            deck_a: DeckState::new(),
            deck_b: DeckState::new(),
            active: DeckId::A,
        }
    }

    pub fn active_deck(&self) -> &DeckState {
        self.deck(self.active)
    }

    pub fn active_deck_mut(&mut self) -> &mut DeckState {
        self.deck_mut(self.active)
    }

    pub fn pending_deck(&self) -> &DeckState {
        self.deck(self.active.other())
    }

    pub fn pending_deck_mut(&mut self) -> &mut DeckState {
        self.deck_mut(self.active.other())
    }

    pub fn active_id(&self) -> DeckId {
        self.active
    }

    pub fn deck(&self, id: DeckId) -> &DeckState {
        match id {
            DeckId::A => &self.deck_a,
            DeckId::B => &self.deck_b,
        }
    }

    pub fn deck_mut(&mut self, id: DeckId) -> &mut DeckState {
        match id {
            DeckId::A => &mut self.deck_a,
            DeckId::B => &mut self.deck_b,
        }
    }

    pub fn swap_roles(&mut self) {
        self.active = self.active.other();
    }

    pub fn stop_all(&mut self) {
        self.deck_a.reset();
        self.deck_b.reset();
    }

    pub fn both_decks_mut(&mut self) -> (&mut DeckState, &mut DeckState) {
        match self.active {
            DeckId::A => (&mut self.deck_a, &mut self.deck_b),
            DeckId::B => (&mut self.deck_b, &mut self.deck_a),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quarter_second_load_can_stream_past_the_first_trim() {
        let mut initial = vec![0.5; 8];
        prepare_pcm_ring(&mut initial, 16, 1);
        assert_eq!(initial, [0.5; 8]);
        let mut deck = DeckState::new();
        deck.sample_rate = 16;
        deck.channels = 2;
        deck.samples = initial.into();
        deck.seek_tx = Some(crossbeam_channel::bounded(1).0);
        let capacity = deck.samples.capacity();
        for _ in 0..32 {
            assert_eq!(deck.samples[deck.position], 0.5);
            deck.position += 8;
            deck.trim_played_samples();
            deck.samples.extend([0.5; 8]);
            assert_eq!(deck.samples.capacity(), capacity);
        }
        assert_eq!(deck.position_ms(), 8000);
        assert!(deck.sample_offset > 0);
    }

    #[test]
    fn position_duration_and_trimming() {
        let mut deck = DeckState::new();
        deck.sample_rate = 10;
        deck.channels = 2;
        deck.samples = vec![0.0; 200].into();
        deck.fully_decoded = true;
        deck.loaded = true;
        assert!((deck.duration_secs() - 10.0).abs() < 1e-5);
        deck.position = 100;
        assert_eq!(deck.position_ms(), 5000);
        let (tx, _rx) = crossbeam_channel::bounded(1);
        deck.seek_tx = Some(tx);
        deck.trim_played_samples();
        assert_eq!(deck.position_ms(), 5000);
        assert_eq!(deck.sample_offset, 60);
        assert_eq!(deck.position, 40);
        deck.reset();
        assert!(!deck.loaded && deck.samples.is_empty());
    }

    #[test]
    fn fade_curves_step_through_every_point() {
        let mut curve = FadeCurve::new(crate::crossfade::fade_in(4, 1.0), 8);
        assert_eq!(curve.current_gain(), Some(0.0));
        for _ in 0..8 {
            curve.advance_frame();
        }
        assert!(curve.is_finished());
    }
}
