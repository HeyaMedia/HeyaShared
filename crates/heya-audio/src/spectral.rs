//! Changes the tempo of music by a few percent and leaves its pitch alone (a phase vocoder).
//!
//! Overlapping frames are read a little closer together or further apart than they are written.
//! Each partial, with the bins around it, is turned so that it goes on where the frame before
//! left it. One turn goes for both channels, so the stereo picture stays. What has just begun,
//! such as a drum hit, is not turned: it has nothing to go on from and keeps its own shape.
//! The frames around a hit are read at the usual speed, so all of them hold it at the same
//! place, and on time. What this takes is made up for between the hits.
//!
//! At the usual speed the turns go slowly back to nothing. The frames are then the song itself,
//! and [`Spectral::settled`] says that the untouched sound may take over.

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;

/// So many frames overlap at each moment.
const OVERLAP: usize = 8;
/// A partial that has this many times the energy of a moment ago is a new one.
const NEW: f32 = 4.0;
/// At the usual speed a partial turns back by this many radians in each frame, about 0.3 Hz.
const HOME: f32 = 0.02;

/// A hit has this many times the energy of the moment before it.
const HIT: f32 = 8.0;
/// The energy before a hit is that of so many milliseconds.
const CALM: usize = 8;

pub struct Spectral {
    hz: u32,
    size: usize,
    hop: usize,
    window: Vec<f32>,
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    scratch: Vec<Complex32>,
    time: Vec<f32>,
    /// The frame to write, the song one step before it, and what was written last.
    now: [Vec<Complex32>; 2],
    before: [Vec<Complex32>; 2],
    written: [Vec<Complex32>; 2],
    power: Vec<f32>,
    /// The sum of the frames, from the present step on.
    sum: [Vec<f32>; 2],
    index: usize,
    /// Frames in a row that are the song itself.
    same: usize,
}

impl std::fmt::Debug for Spectral {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spectral").field("hz", &self.hz).finish()
    }
}

/// About 85 ms.
fn size(hz: u32) -> usize {
    (hz as usize * 3 / 40).max(64).next_power_of_two()
}

/// How far ahead of the play position it reads, in frames of the song.
pub fn ahead(hz: u32) -> usize {
    size(hz) * 5 / 4
}

impl Spectral {
    pub fn new(hz: u32) -> Self {
        let size = size(hz);
        let mut planner = RealFftPlanner::new();
        let (forward, inverse) = (
            planner.plan_fft_forward(size),
            planner.plan_fft_inverse(size),
        );
        let scratch = forward.get_scratch_len().max(inverse.get_scratch_len());
        let bins = || [(); 2].map(|_| vec![Complex32::default(); size / 2 + 1]);
        Self {
            hz,
            size,
            hop: size / OVERLAP,
            window: (0..size)
                .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / size as f32).cos())
                .collect(),
            forward,
            inverse,
            scratch: vec![Complex32::default(); scratch],
            time: vec![0.0; size],
            now: bins(),
            before: bins(),
            written: bins(),
            power: vec![0.0; size / 2 + 1],
            sum: [(); 2].map(|_| vec![0.0; size]),
            index: 0,
            same: 0,
        }
    }

    pub fn fits(&self, hz: u32) -> bool {
        self.hz == hz
    }

    /// Begins at `source`, as if the untouched song had played up to there.
    pub fn start(&mut self, source: i64, read: &impl Fn(i64) -> [f32; 2]) {
        let gain = self.gain();
        for t in 0..self.size {
            let earlier: f32 = (t + self.hop..self.size)
                .step_by(self.hop)
                .map(|i| self.window[i].powi(2))
                .sum();
            let frame = read(source + t as i64);
            for (sum, sample) in self.sum.iter_mut().zip(frame) {
                sum[t] = sample * earlier * gain;
            }
        }
        self.analyse(source - self.hop as i64, read, false);
        for (written, now) in self.written.iter_mut().zip(&self.now) {
            written.copy_from_slice(now);
        }
        self.index = 0;
        self.same = 0;
    }

    /// The untouched song may go on from here: what comes is the same.
    pub fn settled(&self) -> bool {
        self.same >= OVERLAP && self.index == 0
    }

    pub fn next(&mut self, source: i64, rate: f64, read: &impl Fn(i64) -> [f32; 2]) -> [f32; 2] {
        if self.index == 0 {
            self.frame(source, rate, read);
        }
        let out = [self.sum[0][self.index], self.sum[1][self.index]];
        self.index += 1;
        if self.index == self.hop {
            self.index = 0;
            for sum in &mut self.sum {
                sum.copy_within(self.hop.., 0);
                sum[self.size - self.hop..].fill(0.0);
            }
        }
        out
    }

    /// Makes the sum of the squared windows one.
    fn gain(&self) -> f32 {
        1.0 / (OVERLAP as f32 * 0.375)
    }

    /// The spectra of the song from `from` on: into `before`, or else into `now`.
    fn analyse(&mut self, from: i64, read: &impl Fn(i64) -> [f32; 2], before: bool) {
        let into = if before {
            &mut self.before
        } else {
            &mut self.now
        };
        for (channel, bins) in into.iter_mut().enumerate() {
            for (i, (sample, window)) in self.time.iter_mut().zip(&self.window).enumerate() {
                *sample = read(from + i as i64)[channel] * window;
            }
            // The lengths are those of the plan, so it cannot fail.
            let _ = self
                .forward
                .process_with_scratch(&mut self.time, bins, &mut self.scratch);
        }
    }

    fn frame(&mut self, source: i64, rate: f64, read: &impl Fn(i64) -> [f32; 2]) {
        // The middle of the frame sounds half a frame from now.
        let half = self.size as f64 / 2.0;
        let mut middle = source as f64 + half * rate;
        if let Some(hit) = self.hit(middle as i64, read) {
            middle = hit + (middle - hit) / rate;
        }
        let from = middle.round() as i64 - half as i64;
        self.analyse(from, read, false);
        self.analyse(from - self.hop as i64, read, true);
        for (k, power) in self.power.iter_mut().enumerate() {
            *power = self.now[0][k].norm_sqr() + self.now[1][k].norm_sqr();
        }
        let same = self.turn(rate == 1.0);
        self.same = if same { self.same + 1 } else { 0 };
        let gain = self.gain() / self.size as f32;
        for (channel, sum) in self.sum.iter_mut().enumerate() {
            self.written[channel].copy_from_slice(&self.now[channel]);
            let bins = &mut self.now[channel];
            bins[0].im = 0.0;
            bins[self.size / 2].im = 0.0;
            let _ = self
                .inverse
                .process_with_scratch(bins, &mut self.time, &mut self.scratch);
            for ((sum, sample), window) in sum.iter_mut().zip(&self.time).zip(&self.window) {
                *sum += sample * window * gain;
            }
        }
    }

    /// The strongest hit in the frame around `middle`.
    fn hit(&self, middle: i64, read: &impl Fn(i64) -> [f32; 2]) -> Option<f64> {
        let part = (self.hz as i64 / 1000).max(1);
        let half = self.size as i64 / 2;
        let mut calm = [0.0f32; CALM];
        let mut best = (0.0, None);
        // Always the same parts of the song, so that each frame finds a hit at the same place.
        let first = (middle - half).div_euclid(part) - CALM as i64;
        let last = (middle + half).div_euclid(part);
        let mut previous = read(first * part - 1);
        for (n, at) in (first..last).enumerate() {
            let mut energy = 0.0;
            for i in at * part..(at + 1) * part {
                let frame = read(i);
                // The step between two samples: short sounds count more than deep ones.
                energy += (frame[0] - previous[0]).powi(2) + (frame[1] - previous[1]).powi(2);
                previous = frame;
            }
            let before = calm.iter().sum::<f32>() / CALM as f32;
            calm[n % CALM] = energy;
            let from = ((at * part - middle).abs() as f32 / half as f32).min(1.0);
            let strength = (energy - before) * (1.0 - from * from);
            if n >= CALM && energy > HIT * before + 1e-9 && strength > best.0 {
                best = (strength, Some((at * part) as f64));
            }
        }
        best.1
    }

    /// Turns each partial to where the last frame left it. True when nothing was turned.
    fn turn(&mut self, home: bool) -> bool {
        let bins = self.power.len();
        let mut same = true;
        let mut first = 0;
        while first < bins {
            // Up to the top of the partial, then down to the valley behind it.
            let mut end = first + 1;
            let mut top = first;
            while end < bins && self.power[end] >= self.power[end - 1] {
                top = end;
                end += 1;
            }
            while end < bins && self.power[end] <= self.power[end - 1] {
                end += 1;
            }
            let near = top.saturating_sub(2).max(first)..(top + 3).min(end);
            let mut turn = Complex32::default();
            let (mut fresh, mut old) = (0.0, 0.0);
            for k in near {
                fresh += self.power[k];
                for (written, before) in self.written.iter().zip(&self.before) {
                    turn += written[k] * before[k].conj();
                    old += before[k].norm_sqr();
                }
            }
            let mut angle = turn.im.atan2(turn.re);
            if fresh > NEW * old {
                angle = 0.0;
            } else if home {
                angle -= angle.clamp(-HOME, HOME);
            }
            if angle.abs() > 1e-4 {
                // What nobody can hear does not keep the song from its own sound.
                same &= fresh < 1e-6;
                let turn = Complex32::from_polar(1.0, angle);
                for now in &mut self.now {
                    for bin in &mut now[first..end] {
                        *bin *= turn;
                    }
                }
            }
            first = end;
        }
        same
    }
}
