//! The sound of Heya, for the app and the server alike: beats, mixing, equalizer,
//! loudness, and with the feature `device` a whole player. No model runtime and no user
//! interface in here: whoever uses it brings those along.

mod bass;
pub mod beats;
pub mod blend;
pub mod callback;
pub mod change;
#[cfg(all(feature = "device", target_os = "macos"))]
mod coreaudio_route;
pub mod crossfade;
pub mod deck;
#[cfg(feature = "decode")]
pub mod decode;
#[cfg(feature = "device")]
mod device_eq;
#[cfg(all(
    feature = "device",
    any(target_os = "macos", target_os = "windows", target_os = "linux")
))]
mod device_rate;
pub mod dsp;
#[cfg(feature = "device")]
pub mod engine;
mod envelope;
#[cfg(feature = "decode")]
mod filler;
#[cfg(feature = "he-aac")]
mod he_aac;
pub mod loudness;
pub mod mix;
mod mixer;
#[cfg(feature = "device")]
mod output;
pub mod ramp;
#[cfg(feature = "decode")]
pub mod remote;
#[cfg(feature = "decode")]
mod resample;
mod sound;
#[cfg(feature = "decode")]
mod source;
mod spectral;
pub mod spectrum;
#[cfg(feature = "decode")]
pub mod stored;
pub mod stretch;
#[cfg(all(test, feature = "device"))]
mod tests;
pub mod types;

#[cfg(feature = "device")]
/// Why there is no output on this system, if there is none.
pub use output::unavailable as output_unavailable;
pub use sound::{Correction, CorrectionFilter, DeviceSound, Levels, OutputDevice, Tone};
