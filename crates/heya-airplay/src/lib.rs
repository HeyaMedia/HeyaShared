//! Sends sound to speakers that take AirPlay 2. It is written from public
//! standards (SRP, HKDF, RTP, PTP, ALAC) and from what a receiver answers.
//!
//! Such a speaker plays each sample at a stated time of a shared clock, so
//! several speakers stay together. That clock needs UDP ports 319 and 320 in
//! the home network. The program `heya-clock` holds them, so that a server in
//! a container of its own needs neither.
pub mod clock;
mod pair;
mod rtsp;
mod sound;

pub use clock::Clock;
pub use rtsp::Refused;
pub use sound::{FRAMES, RATE, Sender, Song, Speaker};
