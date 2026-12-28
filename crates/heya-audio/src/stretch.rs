//! Plays a song faster or slower at its own pitch. A few percent, as in a DJ mix, go through
//! [`Spectral`]. Larger changes use waveform similarity overlap-add (WSOLA): each grain plays
//! as it is, the source clock says where the next one starts, and a short search aligns the
//! two. Both channels share the edit. At the usual speed the song passes untouched.

use crate::spectral::{self, Spectral};
use std::collections::VecDeque;
use std::ops::Range;

pub fn playback_rate(rate: f64) -> f64 {
    if rate.is_finite() {
        rate.clamp(0.5, 2.0)
    } else {
        1.0
    }
}

/// Up to here the spectral way sounds better, beyond it the grains.
const NEAR: f64 = 0.12;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Way {
    #[default]
    Untouched,
    Spectral,
    Grains,
}

#[derive(Debug, Default)]
pub struct Stretch {
    fraction: f64,
    way: Way,
    /// The way before this one, and for how many frames it has been fading out.
    last: Option<(Way, usize)>,
    spectral: Option<Box<Spectral>>,
    grains: Grains,
}

#[derive(Debug, Default)]
struct Grains {
    grain: Option<Grain>,
    tail: Option<usize>,
}

#[derive(Debug)]
struct Grain {
    start: usize,
    tail: Option<usize>,
    index: usize,
    hop: usize,
}

impl Stretch {
    /// Makes ready for this mixing rate, so that the sound thread need not reserve memory.
    pub fn prepare(&mut self, hz: u32) {
        if !self.spectral.as_ref().is_some_and(|s| s.fits(hz)) {
            self.spectral = Some(Box::new(Spectral::new(hz)));
        }
    }

    /// Forgets the song and keeps the memory.
    pub fn clear(&mut self) {
        *self = Self {
            spectral: self.spectral.take(),
            ..Self::default()
        };
    }

    /// Limit output by the source clock and reserve lookahead for a live deck.
    pub fn renderable(&self, source_frames: usize, hz: u32, rate: f64, ended: bool) -> usize {
        let reserve = if ended || (rate == 1.0 && self.way == Way::Untouched) {
            0
        } else {
            (hop(hz) * 2 + search_radius(hz)).max(spectral::ahead(hz))
        };
        self.until_source_frame(source_frames.saturating_sub(reserve), rate)
    }

    pub fn until_source_frame(&self, distance: usize, rate: f64) -> usize {
        ((distance as f64 - self.fraction) / rate).ceil().max(0.0) as usize
    }

    pub fn next(
        &mut self,
        samples: &VecDeque<f32>,
        offset: usize,
        position: &mut usize,
        channels: usize,
        hz: u32,
        rate: f64,
    ) -> [f32; 2] {
        let source = (offset + *position) / channels;
        let first = offset / channels;
        let end = first + samples.len() / channels;
        let read = |frame: usize| {
            let frame = frame.clamp(first, end - 1) - first;
            let i = frame * channels;
            [samples[i], samples[i + usize::from(channels > 1)]]
        };
        // Silence lies around what is there.
        let around = |frame: i64| {
            if frame < first as i64 || frame >= end as i64 {
                [0.0; 2]
            } else {
                read(frame as usize)
            }
        };
        self.choose(source, hz, rate, &around);
        let mut output = self.sound(self.way, source, first..end, hz, rate, &read, &around);
        if let Some((way, frame)) = self.last {
            let old = self.sound(way, source, first..end, hz, rate, &read, &around);
            let part = frame as f32 / hop(hz) as f32;
            for (sample, old) in output.iter_mut().zip(old) {
                *sample = old + (*sample - old) * part;
            }
            self.last = (frame + 1 < hop(hz)).then_some((way, frame + 1));
        }
        let advance = self.fraction + rate;
        self.fraction = advance.fract();
        *position = (*position + advance.floor() as usize * channels).min(samples.len());
        output
    }

    /// The way that fits the speed. Back to the untouched song each way finds by itself.
    fn choose(&mut self, source: usize, hz: u32, rate: f64, read: &impl Fn(i64) -> [f32; 2]) {
        if self.last.is_some() {
            return;
        }
        let way = if rate == 1.0 {
            let there = match self.way {
                Way::Untouched => true,
                Way::Spectral => self.spectral.as_ref().is_none_or(|s| s.settled()),
                Way::Grains => self.grains.grain.is_none() && self.grains.tail.is_none(),
            };
            if there { Way::Untouched } else { self.way }
        } else if (rate - 1.0).abs() <= NEAR {
            Way::Spectral
        } else {
            Way::Grains
        };
        if way == self.way {
            return;
        }
        match way {
            Way::Spectral => {
                self.prepare(hz);
                if let Some(spectral) = &mut self.spectral {
                    spectral.start(source as i64, read);
                }
            }
            Way::Grains => self.grains = Grains::default(),
            Way::Untouched => {}
        }
        if way != Way::Untouched && self.way != Way::Untouched {
            self.last = Some((self.way, 0));
        }
        self.way = way;
    }

    #[allow(clippy::too_many_arguments)]
    fn sound(
        &mut self,
        way: Way,
        source: usize,
        there: Range<usize>,
        hz: u32,
        rate: f64,
        read: &impl Fn(usize) -> [f32; 2],
        around: &impl Fn(i64) -> [f32; 2],
    ) -> [f32; 2] {
        match (way, &mut self.spectral) {
            (Way::Spectral, Some(spectral)) => spectral.next(source as i64, rate, around),
            (Way::Grains, _) => self.grains.next(source, there, hz, rate, read),
            _ => read(source),
        }
    }
}

impl Grains {
    fn next(
        &mut self,
        source: usize,
        there: Range<usize>,
        hz: u32,
        rate: f64,
        read: &impl Fn(usize) -> [f32; 2],
    ) -> [f32; 2] {
        let Range { start: first, end } = there;
        let grain = self.grain.get_or_insert_with(|| {
            let hop = hop(hz).min(end - first);
            let tail = self.tail;
            let start = if rate == 1.0 || tail.is_none() {
                source
            } else {
                let tail = tail.unwrap();
                let search = search_radius(hz);
                let last = end - hop;
                let nominal = source.min(last);
                let mut best = (f32::NEG_INFINITY, nominal);
                // Coarse correlation is sufficient for alignment and bounds
                // the work per grain. Use both channels even out of phase.
                let step = (hz / 12_000).max(1) as usize;
                let lo = nominal.saturating_sub(search).max(first);
                let hi = nominal.saturating_add(search).min(last);
                let overlap = hop.min(end.saturating_sub(tail));
                for candidate in (lo..=hi).step_by(step).chain(std::iter::once(nominal)) {
                    let (mut dot, mut aa, mut bb) = (0.0, 0.0, 0.0);
                    for i in (0..overlap).step_by(step * 2) {
                        let [a, b] = read(tail + i);
                        let [c, d] = read(candidate + i);
                        dot += a * c + b * d;
                        aa += a * a + b * b;
                        bb += c * c + d * d;
                    }
                    let correlation = dot / ((aa * bb).sqrt() + 1e-12);
                    let score =
                        correlation - 0.015 * candidate.abs_diff(nominal) as f32 / search as f32;
                    if score > best.0 {
                        best = (score, candidate);
                    }
                }
                best.1
            };
            Grain {
                start,
                tail,
                index: 0,
                hop,
            }
        });
        let mut out = read(grain.start + grain.index);
        if let Some(tail) = grain.tail {
            if tail + grain.index < end {
                let old = read(tail + grain.index);
                let blend = grain.index as f32 / grain.hop.saturating_sub(1).max(1) as f32;
                for (sample, old) in out.iter_mut().zip(old) {
                    *sample = old + (*sample - old) * blend;
                }
            }
        }
        grain.index += 1;
        if grain.index == grain.hop {
            // At unity, return to bit-for-bit playback once the old
            // grain has blended back into the source clock.
            self.tail = (rate != 1.0 || grain.start + grain.index != source + 1)
                .then_some(grain.start + grain.hop);
            self.grain = None;
        }
        out
    }
}

fn hop(hz: u32) -> usize {
    (hz / 40).max(1) as usize
}
fn search_radius(hz: u32) -> usize {
    (hz / 100).max(1) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stretch_preserves_stereo_pitch_and_advances_source_time() {
        let hz = 48000;
        let samples: VecDeque<_> = (0..hz)
            .flat_map(|i| {
                let tone = (i as f32 * std::f32::consts::TAU * 523.25 / hz as f32).sin();
                [tone, -tone]
            })
            .collect();
        for rate in [0.5, 1.0, 1.25, 2.0] {
            let mut stretch = Stretch::default();
            let mut position = 0;
            let frames = stretch.renderable(hz as usize, hz, rate, true);
            let output: Vec<_> = (0..frames)
                .map(|_| stretch.next(&samples, 0, &mut position, 2, hz, rate))
                .collect();
            assert_eq!(position, samples.len());
            assert_eq!(frames, (hz as f64 / rate).ceil() as usize);
            assert!(output.iter().all(|[l, r]| (l + r).abs() < 1e-6));
            let steady = &output[2000..output.len() - 2000];
            let cycles = steady
                .windows(2)
                .filter(|pair| pair[0][0] <= 0.0 && pair[1][0] > 0.0)
                .count();
            let pitch = cycles as f64 * hz as f64 / steady.len() as f64;
            assert!((pitch - 523.25).abs() < 9.0, "rate {rate}: {pitch} Hz");
        }
    }

    const HZ: u32 = 48000;

    /// Plays all of `song`; `rate` goes by the frame.
    fn play(song: &[f32], rate: impl Fn(usize) -> f64) -> (Vec<f32>, Stretch) {
        let samples: VecDeque<_> = song.iter().flat_map(|s| [*s, *s]).collect();
        let (mut stretch, mut position, mut out) = (Stretch::default(), 0, Vec::new());
        stretch.prepare(HZ);
        while position < samples.len() {
            let rate = rate(out.len());
            out.push(stretch.next(&samples, 0, &mut position, 2, HZ, rate)[0]);
        }
        (out, stretch)
    }

    fn tone(hz: f32, seconds: usize) -> Vec<f32> {
        (0..seconds * HZ as usize)
            .map(|i| (i as f32 * std::f32::consts::TAU * hz / HZ as f32).sin() * 0.5)
            .collect()
    }

    #[test]
    fn a_deep_tone_stays_clean() {
        let (out, _) = play(&tone(60.0, 4), |_| 138.0 / 145.0);
        let steady = &out[24000..24000 + 96000];
        // What is left once the tone itself is taken away.
        let (mut sin, mut cos) = (0.0f64, 0.0f64);
        let angle = |i: usize| i as f64 * std::f64::consts::TAU * 60.0 / f64::from(HZ);
        for (i, s) in steady.iter().enumerate() {
            sin += f64::from(*s) * angle(i).sin() / 48000.0;
            cos += f64::from(*s) * angle(i).cos() / 48000.0;
        }
        let rest = steady
            .iter()
            .enumerate()
            .map(|(i, s)| (f64::from(*s) - sin * angle(i).sin() - cos * angle(i).cos()).powi(2))
            .sum::<f64>();
        let db = 10.0 * (rest / 96000.0 / 0.125).log10();
        assert!(db < -60.0, "{db} dB beside the tone");
    }

    #[test]
    fn a_hit_stays_one_hit_and_comes_on_time() {
        let mut song = vec![0.0; 4 * HZ as usize];
        let beat = 19862;
        for at in (beat..song.len()).step_by(beat) {
            song[at] = 0.8;
        }
        let rate = 138.0 / 145.0;
        let (out, _) = play(&song, |_| rate);
        for n in 1..9 {
            let due = (f64::from(n * beat as i32) / rate).round() as usize;
            let near = &out[due - 4000..due + 4000];
            let (at, top) = near
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
                .unwrap();
            assert!(
                at.abs_diff(4000) <= 24,
                "hit {n} is {} frames off",
                at as i64 - 4000
            );
            assert!(*top > 0.7, "hit {n} is {top} high");
            let second = near
                .iter()
                .enumerate()
                .filter(|(i, _)| i.abs_diff(at) > 12)
                .map(|(_, s)| s.abs())
                .fold(0.0, f32::max);
            assert!(second < 0.1, "hit {n} has a second one of {second}");
        }
    }

    #[test]
    fn back_at_the_usual_speed_it_is_the_song_itself_without_a_click() {
        let song: Vec<f32> = tone(97.0, 12)
            .iter()
            .zip(tone(1033.0, 12))
            .map(|(a, b)| a + b * 0.3)
            .collect();
        let speed = |n: usize| {
            let part = (n as f64 / f64::from(HZ) / 4.0 - 0.5).clamp(0.0, 1.0);
            0.952 + 0.048 * part
        };
        let (out, stretch) = play(&song, speed);
        assert_eq!(stretch.way, Way::Untouched);
        let last = HZ as usize;
        assert_eq!(out[out.len() - last..], song[song.len() - last..]);
        // The steepest step of a clean sound of these two tones, and no more.
        let steepest = |s: &[f32]| {
            s.windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0, f32::max)
        };
        assert!(
            steepest(&out) < steepest(&song) * 1.05,
            "{}",
            steepest(&out)
        );
    }

    #[test]
    fn from_one_speed_to_another_without_a_click() {
        let song = tone(220.0, 6);
        let speeds = [1.0, 1.05, 1.5, 0.95, 1.0, 1.25, 1.0];
        let (out, _) = play(&song, |n| speeds[(n / 30000).min(6)]);
        let steepest = out
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max);
        assert!(steepest < 0.03, "{steepest}");
    }
}
