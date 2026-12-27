//! Lays the next song's beats on those of the present one: where the mix begins, how long it
//! is and how much faster the next song plays meanwhile.

use std::sync::Arc;

use crate::beats;
use crate::change::{Which, Why};

/// Seconds of a song's beginning that a mix may leave out.
const SKIP: f64 = 16.0;
/// At most this much faster or slower.
const MOST: f64 = 0.06;

/// The beats of a song, ready for [`plan`]. An end without a steady beat is none. A copy is
/// cheap, and so is a plan: both are fit for the callback of a sound card.
#[derive(Debug, Clone, Default)]
pub struct Ends {
    start: Option<Arc<End>>,
    end: Option<Arc<End>>,
}

impl Ends {
    pub fn new(beats: &beats::Beats) -> Self {
        let end = |end: &Option<beats::End>| {
            // Whatever a file or a server says: a beat outside of 40 to 300 a minute is none.
            let end = end
                .as_ref()
                .filter(|end| (200.0..=1500.0).contains(&end.beat_ms) && end.bar_ms.is_finite())?;
            let beat = end.beat_ms / 1000.0;
            let bars = end.low.iter().zip(&end.all).enumerate();
            let bars = bars.map(|(i, (low, all))| Bar {
                at: end.bar_ms / 1000.0 + i as f64 * beat * 4.0,
                low: beats::db(*low),
                all: beats::db(*all),
            });
            Some(Arc::new(End {
                counts: Count::both(beat, bars.collect()),
                loud: f64::from(end.loud_ms) / 1000.0,
            }))
        };
        Self {
            start: end(&beats.start),
            end: end(&beats.end),
        }
    }
}

#[derive(Debug)]
struct End {
    /// Its beats, and the same counted half as fast: 160 can follow 80.
    counts: [Count; 2],
    /// The first moment of a beginning, or the last one of an ending, that is loud enough.
    loud: f64,
}

#[derive(Debug)]
struct Count {
    /// Seconds between two beats.
    beat: f64,
    bars: Vec<Bar>,
}

impl Count {
    fn both(beat: f64, bars: Vec<Bar>) -> [Self; 2] {
        // Of each two bars, the one where more changes begins a slow bar.
        let news = |odd: usize| {
            (odd.max(2)..bars.len())
                .filter(|i| i % 2 == odd)
                .map(|i| news(&bars, i))
                .sum::<f32>()
        };
        let odd = usize::from(news(1) > news(0));
        let slow = bars[odd.min(bars.len())..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[one, two]| Bar {
                at: one.at,
                low: (one.low + two.low) / 2.0,
                all: (one.all + two.all) / 2.0,
            })
            .collect();
        [
            Self { beat, bars },
            Self {
                beat: beat * 2.0,
                bars: slow,
            },
        ]
    }
}

/// A bar of four beats: where it begins, and how loud its bass and all of it are, in dB.
#[derive(Debug, Clone, Copy)]
struct Bar {
    at: f64,
    low: f32,
    all: f32,
}

/// Where and how the next song is laid on the present one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plan {
    /// The next song begins to sound here in the present one, in seconds, at its own place `from`.
    pub at: f64,
    pub from: f64,
    pub beats: usize,
    /// Seconds between two beats of the mix.
    pub beat: f64,
    /// How much faster the next song plays while both sound.
    pub speed: f64,
}

/// How much changes with a bar, against the two before it.
fn news(bars: &[Bar], i: usize) -> f32 {
    let (a, b) = (bars[i - 1], bars[i - 2]);
    let step = |now: f32, one: f32, two: f32| (now - (one + two) / 2.0).abs().min(12.0);
    step(bars[i].low, a.low, b.low) + step(bars[i].all, a.all, b.all)
}

/// Which of four bars begins a phrase: the one where most changes.
fn phrase(bars: &[Bar]) -> usize {
    let sum = |o: usize| {
        (o..bars.len())
            .step_by(4)
            .filter(|i| *i >= 2)
            .map(|i| news(bars, i))
            .sum::<f32>()
    };
    // Of equals the first one.
    (0..4)
        .rev()
        .max_by(|a, b| sum(*a).total_cmp(&sum(*b)))
        .unwrap_or(0)
}

/// How `next` follows `song`, or why their beats do not fit. Cheap enough for the callback.
pub fn plan(song: &Ends, next: &Ends) -> Result<Plan, Why> {
    let song = song.end.as_ref().ok_or(Why::NoSteadyBeat(Which::Song))?;
    let next = next.start.as_ref().ok_or(Why::NoSteadyBeat(Which::Next))?;
    // Counted alike, or one of them half as fast.
    let ((mine, theirs), speed) = [(0, 0), (1, 0), (0, 1)]
        .map(|(m, t)| ((m, t), next.counts[t].beat / song.counts[m].beat))
        .into_iter()
        .min_by(|a, b| (a.1 - 1.0).abs().total_cmp(&(b.1 - 1.0).abs()))
        .ok_or(Why::NoPlace)?;
    if (speed - 1.0).abs() > MOST {
        let tempo = |end: &End| 60.0 / end.counts[0].beat;
        return Err(Why::TemposApart(tempo(song), tempo(next)));
    }
    let beat = song.counts[mine].beat;
    let (a, b) = (&song.counts[mine].bars, &next.counts[theirs].bars);
    let (mine, theirs) = (phrase(a), phrase(b));
    let begin = b
        .iter()
        .position(|bar| bar.at >= next.loud - 0.1)
        .ok_or(Why::NoPlace)?;
    let begin = (begin..begin + 4)
        .find(|i| i % 4 == theirs && *i < b.len())
        .unwrap_or(begin);
    let loudest = b.iter().map(|bar| bar.low).fold(f32::MIN, f32::max);
    for beats in [32usize, 16] {
        // The last phrase of the present song after which the mix still fits.
        let long = beats as f64 * beat;
        let Some(at) = a.iter().enumerate().rev().find_map(|(i, bar)| {
            (i % 4 == mine && bar.at + long <= song.loud + beat).then_some(bar.at)
        }) else {
            continue;
        };
        // The basses change over in the middle. A bass that comes in later does
        // it there, unless too much of the beginning would be lost.
        let half = beats / 8;
        let from = (begin + half..b.len())
            .take_while(|i| b[i - half].at - b[begin].at <= SKIP)
            .find(|i| {
                i % 4 == theirs && b[*i].low - b[i - 1].low > 5.0 && b[*i].low > loudest - 6.0
            })
            .map_or(begin, |i| i - half);
        return Ok(Plan {
            at,
            from: b[from].at,
            beats,
            beat,
            speed,
        });
    }
    Err(Why::NoPlace)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(beat: f64, first: f64, bars: usize, silent_bass: usize) -> End {
        // The songs that begin do so in their first seconds.
        let begins = first < 100.0;
        let all = (0..bars)
            .map(|i| Bar {
                at: first + i as f64 * beat * 4.0,
                low: if i < silent_bass { -40.0 } else { -15.0 },
                all: -12.0,
            })
            .collect();
        End {
            counts: Count::both(beat, all),
            loud: if begins {
                first
            } else {
                first + bars as f64 * beat * 4.0
            },
        }
    }

    fn starts(end: End) -> Ends {
        Ends {
            start: Some(Arc::new(end)),
            end: None,
        }
    }

    fn ends(end: End) -> Ends {
        Ends {
            start: None,
            end: Some(Arc::new(end)),
        }
    }

    #[test]
    fn half_tempo_mixes_too() {
        let slow = plan(
            &ends(song(0.75, 200.0, 24, 0)),
            &starts(song(0.37, 1.0, 48, 0)),
        )
        .unwrap();
        assert_eq!((slow.beats, slow.beat), (32, 0.75));
        assert!((slow.speed - 0.74 / 0.75).abs() < 1e-9);
    }

    #[test]
    fn bars_fall_on_bars_and_basses_meet_in_the_middle() {
        let a = ends(song(0.5, 200.0, 32, 0));
        let b = starts(song(0.48, 1.0, 32, 8));
        let plan = plan(&a, &b).unwrap();
        assert_eq!((plan.beats, plan.beat), (32, 0.5));
        assert!((plan.speed - 0.96).abs() < 1e-9);
        // The last phrase that leaves room for 32 beats.
        assert_eq!(((plan.at - 200.0) / 2.0).fract(), 0.0);
        assert!(plan.at + 16.0 <= 264.5 && plan.at + 16.0 > 256.0);
        // Its bass comes in at bar 8, four bars after the start of the mix.
        assert!((plan.from - (1.0 + 4.0 * 1.92)).abs() < 1e-9);
    }

    #[test]
    fn far_tempos_and_unsteady_songs_are_left_alone() {
        let a = ends(song(0.5, 200.0, 32, 0));
        let b = starts(song(0.4, 1.0, 32, 0));
        assert!(matches!(plan(&a, &b), Err(Why::TemposApart(..))));
        assert_eq!(
            plan(&a, &Ends::default()),
            Err(Why::NoSteadyBeat(Which::Next))
        );
    }

    #[test]
    fn measured_beats_become_the_same_bars() {
        let end = beats::End {
            beat_ms: 500.0,
            bar_ms: 1000.0,
            loud_ms: 3000,
            low: vec![110, 60],
            all: vec![120, 120],
        };
        let mut beats = beats::Beats {
            start: Some(end),
            ..Default::default()
        };
        let start = Ends::new(&beats).start.unwrap();
        let bar = start.counts[0].bars[1];
        assert_eq!((bar.at, bar.low, bar.all), (3.0, -40.0, -10.0));
        assert_eq!((start.counts[0].beat, start.loud), (0.5, 3.0));
        // Nonsense from outside is no beat.
        beats.start.as_mut().unwrap().beat_ms = 0.0;
        assert!(Ends::new(&beats).start.is_none());
    }
}
