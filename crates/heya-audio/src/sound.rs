//! What the engine is told about the sound, and what it tells.

/// The system output in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputDevice {
    pub id: String,
    pub name: String,
    /// Whether the ID names hardware rather than a route of the system.
    pub stable: bool,
    pub transport: Option<String>,
}

/// The listener's ten-band equalizer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tone {
    pub gains: Vec<f64>,
    pub on: bool,
}

/// One filter of a correction for headphones (PK, LSC or HSC).
#[derive(Debug, Clone, PartialEq)]
pub struct CorrectionFilter {
    pub kind: String,
    pub frequency: f64,
    pub gain_db: f64,
    pub q: f64,
}

/// A correction for one device, with the preamp in decibels.
#[derive(Debug, Clone, PartialEq)]
pub struct Correction {
    pub preamp_db: f64,
    pub filters: Vec<CorrectionFilter>,
}

/// Equalizer and correction for a stable output ID. Without a tone the general one counts.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceSound {
    pub id: String,
    pub tone: Option<Tone>,
    pub correction: Option<Correction>,
}

/// Recent stereo amplitudes, measured before the playback volume.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Levels {
    pub left_rms: f64,
    pub right_rms: f64,
    pub left_peak: f64,
    pub right_peak: f64,
}
