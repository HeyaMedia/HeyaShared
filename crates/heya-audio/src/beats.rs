//! The beats at both ends of a song, so that the client can mix the next song in
//! on them, and the one tempo of the song.
//!
//! Beat This! (JKU Linz, MIT) says how much each 20 ms look like a beat. One line
//! is laid through all of it, so a break without drums does not bend it, and the
//! hits in the sound itself say to the millisecond where it lies.
use anyhow::{Result, ensure};
use std::f32::consts::{PI, TAU};

/// The number of this measurement. Beats with a lower one are worth measuring again.
pub const VERSION: i16 = 1;
/// Seconds that are read at each end.
pub const WINDOW: u32 = 75;
/// Shorter songs have no room for a beginning, a mix and an end.
pub const SHORTEST_MS: i32 = 90_000;
/// The rate of the model, the samples of a frame, and the bands of one.
const HZ: u32 = 22_050;
const HOP: usize = 441;
const BANDS: usize = 128;
/// The model's memory grows with the square of this: 15 seconds instead of 30.
const PIECE: usize = 750;
/// What is thrown away on both sides of a piece.
const BORDER: usize = 50;
/// Bars that are kept of each end.
const MOST_BARS: usize = 64;
/// The loudness that a byte of zero stands for, in dB, and bytes for each dB.
const FLOOR: f32 = -70.0;
const PARTS: f32 = 2.0;

/// One channel of a part of a song, at the rate of its file.
pub struct Sound {
    pub mono: Vec<f32>,
    pub rate: u32,
    /// The place of its first sample in the song.
    pub from_ms: f64,
}

/// The beginning or the end of a song that has a steady beat.
#[derive(Clone, Debug, PartialEq)]
pub struct End {
    pub beat_ms: f64,
    /// Where the first whole bar of four beats begins.
    pub bar_ms: f64,
    /// The bass and all of the sound in each bar.
    pub low: Vec<u8>,
    pub all: Vec<u8>,
    /// The first moment of a beginning, or the last one of an ending, that is loud
    /// enough for a mix.
    pub loud_ms: i32,
}

/// The loudness that a byte of a bar stands for, in dB.
pub fn db(byte: u8) -> f32 {
    f32::from(byte) / PARTS + FLOOR
}

/// The first and the last moment that is less than 9 dB under the song's own level.
/// `opening` and `ending` are the curves of `song_edges`, a byte for each tenth of a second.
pub fn loud(opening: &[u8], ending: &[u8], ending_start_ms: i32) -> Option<(i32, i32)> {
    const HEARD: u8 = ((-60.0 - FLOOR) * PARTS) as u8;
    const UNDER: u8 = (9.0 * PARTS) as u8;
    let mut heard: Vec<u8> = opening
        .iter()
        .chain(ending)
        .copied()
        .filter(|l| *l > HEARD)
        .collect();
    heard.sort_unstable();
    let own = *heard.get(heard.len() * 4 / 5)?;
    let enough = |level: &u8| *level > own.saturating_sub(UNDER);
    let first = opening.iter().position(enough)?;
    let last = ending.iter().rposition(enough)? + 1;
    Some((first as i32 * 100, ending_start_ms + last as i32 * 100))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Beats {
    pub tempo_bpm: Option<f32>,
    pub start: Option<End>,
    pub end: Option<End>,
}

/// The two networks of Beat This!, on any runtime.
pub trait Networks {
    /// Sound of 22,050 Hz into a picture: a frame of 128 bands for each 441 samples, and one.
    fn mel(&mut self, wave: &[f32]) -> Result<Vec<f32>>;
    /// Always 750 frames of the picture. How much each looks like a beat, and like the
    /// first beat of a bar: 750 logits of both.
    fn beats(&mut self, piece: &[f32]) -> Result<(Vec<f32>, Vec<f32>)>;
}

/// A piece to compare providers with: the values of quiet music.
pub fn sample() -> Vec<f32> {
    (0..PIECE * BANDS)
        .map(|i| 2.0 + ((i / BANDS) as f32 * TAU / 25.0).sin() * ((i % BANDS) as f32 / 40.0).cos())
        .collect()
}

/// Both ends of a song. `loud` is what [`loud`] says of it.
pub fn read(
    nets: &mut impl Networks,
    start: &Sound,
    end: &Sound,
    loud: (i32, i32),
) -> Result<Beats> {
    let start = look(nets, start, loud.0)?;
    let end = look(nets, end, loud.1)?;
    let sides = [&start, &end];
    // The clearer end names the tempo. For an order of songs it need not have clear bars.
    let tempo = sides
        .iter()
        .filter_map(|side| side.as_ref())
        .filter(|(grid, _)| grid.on > 0.4 && grid.drift < 0.03 && grid.hits > 1.5)
        .max_by(|a, b| {
            let clear = |grid: &Grid| (grid.steady(), grid.on);
            let (a, b) = (clear(&a.0), clear(&b.0));
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
        });
    Ok(Beats {
        tempo_bpm: tempo.map(|(grid, _)| (60.0 / grid.beat) as f32),
        start: start.and_then(|(grid, side)| grid.steady().then_some(side)),
        end: end.and_then(|(grid, side)| grid.steady().then_some(side)),
    })
}

fn look(nets: &mut impl Networks, sound: &Sound, loud_ms: i32) -> Result<Option<(Grid, End)>> {
    let small = slower(&sound.mono, sound.rate);
    let frames = 1 + small.len() / HOP;
    if frames < PIECE {
        return Ok(None);
    }
    let mel = nets.mel(&small)?;
    ensure!(mel.len() == frames * BANDS, "invalid mel output");
    let (mut beat, mut down) = (vec![0.0; frames], vec![0.0; frames]);
    let mut at = 0;
    loop {
        let from = at.min(frames - PIECE);
        let (b, d) = nets.beats(&mel[from * BANDS..(from + PIECE) * BANDS])?;
        let fine = |v: &[f32]| v.len() == PIECE && v.iter().all(|x| x.is_finite());
        ensure!(fine(&b) && fine(&d), "invalid model output");
        let first = if from == 0 { 0 } else { BORDER };
        beat[from + first..from + PIECE].copy_from_slice(&b[first..]);
        down[from + first..from + PIECE].copy_from_slice(&d[first..]);
        if from + PIECE >= frames {
            break;
        }
        at += PIECE - 2 * BORDER;
    }
    let start = sound.from_ms / 1000.0;
    let Some(grid) = grid(&beat, &down, &sound.mono, sound.rate, start) else {
        return Ok(None);
    };
    let bars = bars(&grid, &sound.mono, sound.rate, start);
    let Some(first) = bars.first() else {
        return Ok(None);
    };
    let byte = |db: f32| ((db - FLOOR) * PARTS).round().clamp(0.0, 255.0) as u8;
    let side = End {
        beat_ms: grid.beat * 1000.0,
        bar_ms: first.at * 1000.0,
        low: bars
            .iter()
            .take(MOST_BARS)
            .map(|bar| byte(bar.low))
            .collect(),
        all: bars
            .iter()
            .take(MOST_BARS)
            .map(|bar| byte(bar.all))
            .collect(),
        loud_ms,
    };
    Ok(Some((grid, side)))
}

/// The sound at the rate of the model, without a shift.
fn slower(mono: &[f32], hz: u32) -> Vec<f32> {
    if hz == HZ {
        return mono.to_vec();
    }
    let common = (1..=hz.min(HZ))
        .rev()
        .find(|n| hz.is_multiple_of(*n) && HZ.is_multiple_of(*n))
        .unwrap_or(1);
    // Each `out` samples of the model lie on `of` samples of the file.
    let (of, out) = ((hz / common) as usize, (HZ / common) as usize);
    let ratio = hz as f32 / HZ as f32;
    let wide = ratio.max(1.0);
    let reach = (24.0 * wide).ceil() as isize;
    let cut = 0.94 / wide;
    let filters: Vec<Vec<f32>> = (0..out)
        .map(|n| {
            let part = (n * of % out) as f32 / out as f32;
            let filter: Vec<f32> = (-reach + 1..=reach)
                .map(|i| {
                    let x = i as f32 - part;
                    let sinc = if x.abs() < 1e-6 {
                        1.0
                    } else {
                        (PI * x * cut).sin() / (PI * x * cut)
                    };
                    let window = 0.5 + 0.5 * (PI * x / (reach as f32 + 1.0)).cos();
                    sinc * window
                })
                .collect();
            let sum: f32 = filter.iter().sum();
            filter.iter().map(|v| v / sum).collect()
        })
        .collect();
    let count = (mono.len() as u64 * u64::from(HZ) / u64::from(hz)) as usize;
    (0..count)
        .map(|n| {
            let whole = (n as u64 * of as u64 / out as u64) as isize - reach + 1;
            let filter = &filters[n % out];
            let from = (-whole).max(0) as usize;
            let part = &mono[(whole.max(0) as usize).min(mono.len())..];
            filter[from.min(filter.len())..]
                .iter()
                .zip(part)
                .map(|(a, b)| a * b)
                .sum()
        })
        .collect()
}

/// Frames of the model in a second.
const FPS: f64 = 50.0;

#[derive(Debug, Clone, Copy)]
struct Grid {
    /// Seconds between two beats.
    beat: f64,
    /// The first beat of a bar, in seconds from the start of the song.
    first: f64,
    /// How sure the model is on the line, 0 to 1.
    on: f32,
    /// How clearly one of four beats is the first, 0 to 1.
    bar: f32,
    /// How far the line of the first half misses the second half, and the other way, in seconds.
    drift: f64,
    /// How much more begins on the line than anywhere: 1 is no more.
    hits: f64,
}

fn sure(logit: f32) -> f32 {
    1.0 / (1.0 + (-logit).exp())
}

/// The strongest value within 20 ms, so that a line between two frames loses nothing.
fn at(p: &[f32], t: f64) -> f32 {
    let i = (t * FPS).floor();
    if i < 0.0 {
        return 0.0;
    }
    let i = i as usize;
    p.get(i)
        .copied()
        .unwrap_or(0.0)
        .max(p.get(i + 1).copied().unwrap_or(0.0))
}

fn mean(p: &[f32], beat: f64, phase: f64) -> f32 {
    let (mut sum, mut n, mut t) = (0.0, 0u32, phase);
    let end = p.len() as f64 / FPS;
    while t < end {
        sum += at(p, t);
        n += 1;
        t += beat;
    }
    sum / n.max(1) as f32
}

/// The best line whose beat lies between `from` and `to` seconds.
fn line(p: &[f32], from: f64, to: f64) -> (f64, f64, f32) {
    let seconds = p.len() as f64 / FPS;
    let mut best = (from, 0.0, -1.0f32);
    let mut beat = from;
    while beat <= to {
        let mut phase = 0.0;
        while phase < beat {
            let m = mean(p, beat, phase);
            if m > best.2 {
                best = (beat, phase, m);
            }
            phase += 0.01;
        }
        // A step moves the last beat by 10 ms.
        beat += 0.01 * beat / seconds;
    }
    best
}

/// Sound that begins, low and high: how much louder it gets, in steps of 1 ms.
fn rises(mono: &[f32], hz: u32) -> Vec<f32> {
    let k = 1.0 - (-std::f32::consts::TAU * 180.0 / hz as f32).exp();
    let (mut a, mut b) = (0.0f32, 0.0f32);
    let count = (mono.len() as u64 * 1000 / u64::from(hz)) as usize;
    let place = |ms: usize| (ms as u64 * u64::from(hz) / 1000) as usize;
    let mut levels = [Vec::with_capacity(count), Vec::with_capacity(count)];
    for ms in 0..count {
        let part = &mono[place(ms)..place(ms + 1)];
        let (mut low, mut high) = (0.0, 0.0);
        for x in part {
            a += (x - a) * k;
            b += (a - b) * k;
            low += b * b;
            high += (x - a) * (x - a);
        }
        for (level, sum) in levels.iter_mut().zip([low, high]) {
            level.push((sum / part.len() as f32 + 1e-6).ln());
        }
    }
    // Five steps after a moment against the ten before it, so the moment is the start of the hit.
    let mut up = vec![0.0; count];
    for level in &levels {
        let mut sums = vec![0.0f64; count + 1];
        for (i, l) in level.iter().enumerate() {
            sums[i + 1] = sums[i] + f64::from(*l);
        }
        for i in 10..count.saturating_sub(5) {
            let (after, before) = (
                (sums[i + 5] - sums[i]) / 5.0,
                (sums[i] - sums[i - 10]) / 10.0,
            );
            up[i] += (after - before).clamp(0.0, 3.0) as f32;
        }
    }
    up
}

/// How much begins on the line, against how much begins anywhere.
fn pile(up: &[f32], beat: f64, phase: f64) -> f32 {
    let (mut sum, mut n, mut t) = (0.0, 0u32, phase * 1000.0);
    while t < 0.0 {
        t += beat * 1000.0;
    }
    while (t as usize) + 1 < up.len() {
        sum += up[t.round() as usize];
        n += 1;
        t += beat * 1000.0;
    }
    sum / n.max(1) as f32
}

/// Which of four beats is the first of a bar, and how clearly.
fn first_beat(down: &[f32], length: f64, phase: f64) -> (usize, f32) {
    let votes = [0.0, 1.0, 2.0, 3.0]
        .map(|i| mean(down, length * 4.0, phase.rem_euclid(length) + i * length));
    let one = (0..4)
        .max_by(|a, b| votes[*a].total_cmp(&votes[*b]))
        .unwrap_or(0);
    let others = (0..4).filter(|i| *i != one).map(|i| votes[i]);
    (one, votes[one] - others.fold(0.0, f32::max))
}

/// `beat` and `down` are the model's logits for `mono`, which starts at `start` in the song.
fn grid(beat: &[f32], down: &[f32], mono: &[f32], hz: u32, start: f64) -> Option<Grid> {
    let p: Vec<f32> = beat.iter().map(|x| sure(*x)).collect();
    let d: Vec<f32> = down.iter().map(|x| sure(*x)).collect();
    if (p.len() as f64) < 20.0 * FPS {
        return None;
    }
    // 80 to 160 beats a minute: slower and faster music is counted double or half.
    let (mut length, mut phase, _) = line(&p, 60.0 / 160.0, 60.0 / 80.0);
    // The line may skip every other beat. Then beats are heard in between, and
    // as strong ones, or with bars that are clearer in the faster count.
    let between = mean(&p, length, phase + length / 2.0) / mean(&p, length, phase).max(1e-6);
    let clearer = || first_beat(&d, length / 2.0, phase).1 > first_beat(&d, length, phase).1 + 0.1;
    if length > 60.0 / 100.0 && (between > 0.75 || between > 0.2 && clearer()) {
        length /= 2.0;
        phase %= length;
    }
    // The sound itself says where a beat begins, finer than the model's 20 ms: all beats are laid
    // on each other, and the right line is where their hits pile up.
    let up = rises(mono, hz);
    let seconds = p.len() as f64 / FPS;
    let middle = seconds / 2.0;
    // The middle beat stays in its place while the length changes.
    let mark = phase + ((middle - phase) / length).round() * length;
    let mut best = (-1.0f32, length, mark);
    for l in -30..=30 {
        // The outermost beats move by up to 30 ms.
        let beat = length * (1.0 + f64::from(l) * 0.001 / middle);
        for m in -45..=45 {
            let mark = mark + f64::from(m) * 0.001;
            let v = pile(&up, beat, mark - (mark / beat).floor() * beat);
            if v > best.0 {
                best = (v, beat, mark);
            }
        }
    }
    let (top, beat, mark) = best;
    let around = up.iter().sum::<f32>() / up.len() as f32;
    let hits = f64::from(top / around.max(1e-6));
    let (length, phase) = (beat, mark - (mark / beat).floor() * beat);
    let half = p.len() / 2;
    let miss = |part: &[f32], from: f64| {
        let (mut best, mut shift) = (-1.0f32, 0.0);
        for s in -8..=8 {
            let s = f64::from(s) * 0.01;
            let first = (phase - from + s).rem_euclid(length);
            let m = mean(part, length, first);
            if m > best {
                (best, shift) = (m, s);
            }
        }
        shift
    };
    let drift = (miss(&p[..half], 0.0) - miss(&p[half..], half as f64 / FPS)).abs();
    let (one, bar) = first_beat(&d, length, phase);
    let phase = phase.rem_euclid(length);
    Some(Grid {
        beat: length,
        first: start + phase + one as f64 * length,
        on: mean(&p, length, phase),
        bar,
        drift,
        hits,
    })
}

/// A bar of four beats: where it begins, and how loud its bass and all of it are, in dB.
#[derive(Clone, Copy)]
struct Bar {
    at: f64,
    low: f32,
    all: f32,
}

fn bars(grid: &Grid, mono: &[f32], hz: u32, start: f64) -> Vec<Bar> {
    let bar = grid.beat * 4.0;
    let mut at = grid.first - ((grid.first - start) / bar).floor() * bar;
    let place = |t: f64| ((t - start) * f64::from(hz)) as usize;
    let k = 1.0 - (-std::f32::consts::TAU * 150.0 / hz as f32).exp();
    let mut out = Vec::new();
    while place(at + bar) <= mono.len() {
        let sound = &mono[place(at)..place(at + bar)];
        let (mut a, mut b, mut low, mut all) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for x in sound {
            a += (x - a) * k;
            b += (a - b) * k;
            low += b * b;
            all += x * x;
        }
        let db = |sum: f32| 10.0 * (sum / sound.len() as f32 + 1e-7).log10();
        out.push(Bar {
            at,
            low: db(low),
            all: db(all),
        });
        at += bar;
    }
    out
}

impl Grid {
    /// Good enough to lay another song's beats on it.
    fn steady(&self) -> bool {
        self.on > 0.45 && self.drift < 0.025 && self.hits > 1.9 && self.bar > 0.15
    }
}

/// Made-up drums, in one channel: `first` is the first hit, in seconds.
#[cfg(test)]
pub(crate) fn drums(hz: u32, tempo: f64, seconds: usize, first: f64) -> Vec<f32> {
    let beat = 60.0 / tempo;
    let mut mono = vec![0.0f32; hz as usize * seconds];
    let mut noise = 1u32;
    for n in 0.. {
        let from = ((first + f64::from(n) * beat) * f64::from(hz)) as usize;
        if from + 6000 > mono.len() {
            return mono;
        }
        for (i, sample) in mono[from..from + 6000].iter_mut().enumerate() {
            let t = i as f32 / hz as f32;
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = noise as f32 / u32::MAX as f32 - 0.5;
            let turn = std::f32::consts::TAU * (50.0 * t + 6.0 * (1.0 - (-t * 40.0).exp()));
            let kick = turn.sin() * (-t * 18.0).exp();
            let snare = if n % 2 == 1 { (-t * 25.0).exp() } else { 0.0 };
            let crash = if n % 4 == 0 {
                (-t * 8.0).exp() * 0.4
            } else {
                0.0
            };
            *sample = kick * 0.4 + hiss * (snare * 0.4 + crash);
        }
    }
    mono
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slower_sound_keeps_its_place_and_its_level() {
        for hz in [44_100, 48_000, 96_000, 32_000, 16_000] {
            let tone = |t: f32| (TAU * 440.0 * t).sin();
            let sound: Vec<f32> = (0..hz).map(|i| tone(i as f32 / hz as f32)).collect();
            let small = slower(&sound, hz);
            assert_eq!(small.len(), HZ as usize);
            let off = (1000..HZ as usize - 1000)
                .map(|i| (small[i] - tone(i as f32 / HZ as f32)).abs())
                .fold(0.0, f32::max);
            assert!(off < 0.01, "{hz}: {off}");
        }
    }

    #[test]
    fn a_mix_leaves_out_the_quiet_start_and_the_fade() {
        let mut opening = vec![60; 600];
        opening[..50].fill(30);
        let mut ending = vec![60; 600];
        ending[560..].fill(20);
        assert_eq!(loud(&opening, &ending, 100_000), Some((5_000, 156_000)));
        assert_eq!(loud(&[0; 600], &[0; 600], 0), None);
    }

    /// A model that hears a beat at each hit of the made-up drums, a bar on each fourth.
    #[test]
    fn a_line_through_the_beats_finds_tempo_place_and_bars() {
        let (hz, tempo, first) = (44_100, 124.0, 0.25);
        let mono = drums(hz, tempo, 75, first);
        let (mut beat, mut down) = (vec![-8.0; 3751], vec![-8.0; 3751]);
        for n in 0..150 {
            let frame = ((first + f64::from(n) * 60.0 / tempo) * FPS).round() as usize;
            if frame < beat.len() {
                beat[frame] = 5.0;
                if n % 4 == 0 {
                    down[frame] = 5.0;
                }
            }
        }
        let grid = grid(&beat, &down, &mono, hz, 100.0).unwrap();
        assert!(grid.steady(), "{grid:?}");
        assert!((60.0 / grid.beat - tempo).abs() < 0.05, "{grid:?}");
        let bars = bars(&grid, &mono, hz, 100.0);
        assert!((bars[0].at - 100.0 - first).abs() < 0.006, "{}", bars[0].at);
        assert!(bars.len() >= 37 && bars.len() <= MOST_BARS);
    }
}
