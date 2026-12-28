//! The device output: a thread that owns a cpal stream of the default
//! device on macOS, Windows, and Linux, renders the callback state into it, pauses
//! the stream while nothing sounds, and reopens it after a device failure.
//! Elsewhere there is no output and the engine reports itself unavailable.
//! Simplified from Hibiki's `audio_engine/output/` (owner, device_render).

use std::sync::{Arc, Mutex};

use super::OutputDevice;
use super::callback::{AudioCallbackState, SharedAtomics};

/// Wakes the output thread, which rests while nothing plays.
#[derive(Clone)]
pub struct Wake(
    crossbeam_channel::Sender<()>,
    crossbeam_channel::Receiver<()>,
);

impl Wake {
    pub fn new() -> Self {
        let (ring, bell) = crossbeam_channel::bounded(1);
        Self(ring, bell)
    }

    pub fn ring(&self) {
        let _ = self.0.try_send(());
    }

    /// Waits for a ring, at most `rest`. Says whether one came.
    fn wait(&self, rest: std::time::Duration) -> bool {
        self.1.recv_timeout(rest).is_ok()
    }
}

/// The running output. Dropping it stops the stream and its thread.
pub struct Output {
    stop: Arc<std::sync::atomic::AtomicBool>,
    wake: Wake,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Output {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        self.wake.ring();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod device {
    use std::{
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
        },
        time::{Duration, Instant},
    };

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{
        BufferSize, Device, FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
        SupportedBufferSize, SupportedStreamConfig,
    };

    use super::OutputDevice;
    use crate::callback::{
        AudioCallbackState, RENDERED_CROSSFADE, RENDERED_TEMPO_CHANGE, SharedAtomics,
    };
    use crate::deck::PCM_RECLAIM_CAPACITY;
    use crate::device_rate::DeviceRate;

    /// Stereo frames rendered per callback chunk.
    const CHUNK_FRAMES: usize = 2048;
    /// How long the output stays open with nothing to play.
    const IDLE_PAUSE: Duration = Duration::from_secs(2);
    /// How often the thread looks while something plays or was just asked for.
    const BUSY: Duration = Duration::from_millis(20);
    /// How often it looks at rest. A command wakes it at once.
    const REST: Duration = Duration::from_millis(250);
    /// How long after a command it stays busy.
    const SETTLE: Duration = Duration::from_secs(1);
    const DEVICE_POLL: Duration = Duration::from_millis(750);
    const STREAMING: u8 = 0;
    const FADING_OUT: u8 = 1;
    const SILENT: u8 = 2;
    const FAILED: u8 = 3;
    const REPORT_INTERVAL: Duration = Duration::from_secs(30);

    #[derive(Default)]
    struct CallbackHealth {
        overruns: AtomicU64,
        late_gaps: AtomicU64,
        missed_locks: AtomicU64,
        worst_work_us: AtomicU64,
        worst_gap_us: AtomicU64,
        peak_load: AtomicU64,
        modes: AtomicU8,
    }

    impl CallbackHealth {
        fn record(&self, work: Duration, budget: Duration, gap: Duration, missed: u64, modes: u8) {
            let over = budget > Duration::ZERO && work >= budget;
            if !over && gap.is_zero() && missed == 0 {
                return;
            }
            self.worst_work_us
                .fetch_max(work.as_micros() as u64, Ordering::Relaxed);
            self.worst_gap_us
                .fetch_max(gap.as_micros() as u64, Ordering::Relaxed);
            if !budget.is_zero() {
                let percent = (100 * work.as_nanos() / budget.as_nanos()) as u64;
                self.peak_load.fetch_max(percent, Ordering::Relaxed);
            }
            self.modes.fetch_or(modes, Ordering::Relaxed);
            self.overruns.fetch_add(u64::from(over), Ordering::Release);
            self.late_gaps
                .fetch_add(u64::from(!gap.is_zero()), Ordering::Release);
            self.missed_locks.fetch_add(missed, Ordering::Release);
        }

        fn report(&self) -> bool {
            let overruns = self.overruns.swap(0, Ordering::AcqRel);
            let gaps = self.late_gaps.swap(0, Ordering::AcqRel);
            let locks = self.missed_locks.swap(0, Ordering::AcqRel);
            if overruns == 0 && gaps == 0 && locks == 0 {
                return false;
            }
            let work = self.worst_work_us.swap(0, Ordering::Relaxed) as f64 / 1000.0;
            let gap = self.worst_gap_us.swap(0, Ordering::Relaxed) as f64 / 1000.0;
            let load = self.peak_load.swap(0, Ordering::Relaxed);
            let modes = self.modes.swap(0, Ordering::Relaxed);
            eprintln!(
                "Heya audio output: {overruns} overruns, {gaps} late callbacks, {locks} missed locks, worst render {work:.2} ms ({load}% of a block), worst late start {gap:.2} ms, crossfade {}, tempo change {}",
                modes & RENDERED_CROSSFADE != 0,
                modes & RENDERED_TEMPO_CHANGE != 0,
            );
            true
        }
    }

    /// Why no output device plays, if none does.
    pub fn unavailable() -> Option<String> {
        preferred_device().err()
    }

    fn preferred_device() -> Result<(Device, SupportedStreamConfig), String> {
        let host = cpal::default_host();
        let default = host.default_output_device().ok_or("no audio output device");
        let configured = |device: Device| {
            let config = device
                .default_output_config()
                .map_err(|e| format!("audio output: {e}"))?;
            if !(8000..=768000).contains(&config.sample_rate()) || config.channels() == 0 {
                return Err("unsupported device audio rate or channels".into());
            }
            Ok((device, config))
        };
        let result = default.map_err(str::to_string).and_then(configured);
        #[cfg(target_os = "linux")]
        if result.is_err() {
            // CPAL uses ALSA. Honor its configured default first, then use an
            // installed sound-server PCM when the default cannot be opened.
            for name in ["pipewire", "pulse"] {
                let id = cpal::DeviceId::new(host.id(), name);
                if let Some(device) = host.device_by_id(&id)
                    && let Ok(pair) = configured(device)
                {
                    return Ok(pair);
                }
            }
        }
        result
    }

    fn identity(device: &Device) -> OutputDevice {
        let native_id = device.id().ok();
        let description = device.description().ok();
        let name = description
            .as_ref()
            .map(|d| d.name())
            .unwrap_or("System default");
        let mut output = OutputDevice {
            id: native_id
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_else(|| "system-default".into()),
            name: name.into(),
            stable: native_id.as_ref().is_some_and(|id| !id.id().is_empty()),
            transport: description
                .as_ref()
                .and_then(|d| match d.interface_type() {
                    cpal::InterfaceType::BuiltIn => Some("Built-in"),
                    cpal::InterfaceType::Usb => Some("USB"),
                    cpal::InterfaceType::Bluetooth => Some("Bluetooth"),
                    cpal::InterfaceType::Line => Some("Analog"),
                    cpal::InterfaceType::Hdmi => Some("HDMI"),
                    cpal::InterfaceType::Network => Some("Network"),
                    _ => None,
                })
                .map(str::to_owned),
        };
        #[cfg(target_os = "macos")]
        if let Some(id) = &native_id {
            let (transport, headphones) = crate::coreaudio_route::metadata(id.id());
            if let Some(transport) = transport {
                output.transport = Some(transport.into());
            }
            if headphones {
                output.id.push_str(":headphone-jack");
                output.name = "Headphones".into();
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(id) = &native_id {
            let pcm = id.id();
            // Sound-server aliases and numeric ALSA card positions do not identify hardware.
            output.stable = pcm
                .split(':')
                .nth(1)
                .is_some_and(|params| params.starts_with("CARD="));
        }
        output
    }

    /// The default device's rate, at least 44.1 kHz; 48 kHz when unknown.
    pub fn mix_rate() -> u32 {
        preferred_device()
            .ok()
            .map(|(_, config)| config.sample_rate().max(44100))
            .unwrap_or(48000)
    }

    fn preferred_buffer(rate: u32, supported: SupportedBufferSize) -> BufferSize {
        match supported {
            SupportedBufferSize::Range { min, max } if min <= max && max > 0 => {
                BufferSize::Fixed(rate.div_ceil(25).clamp(min.max(1), max))
            }
            _ => BufferSize::Default,
        }
    }

    fn open(
        device: &Device,
        supported: SupportedStreamConfig,
        state: &Arc<Mutex<AudioCallbackState>>,
        rate: u32,
        signal: Arc<AtomicU8>,
        health: &Arc<CallbackHealth>,
        ready: &mut impl FnMut(),
    ) -> Result<Stream, String> {
        let preferred = preferred_buffer(supported.sample_rate(), *supported.buffer_size());
        let mut start = |buffer_size| {
            let mut config = supported.config();
            config.buffer_size = buffer_size;
            let s = state.clone();
            let signal = signal.clone();
            let health = health.clone();
            let stream = match supported.sample_format() {
                SampleFormat::F32 => build::<f32>(device, config, rate, s, signal, health),
                SampleFormat::F64 => build::<f64>(device, config, rate, s, signal, health),
                SampleFormat::I8 => build::<i8>(device, config, rate, s, signal, health),
                SampleFormat::I16 => build::<i16>(device, config, rate, s, signal, health),
                SampleFormat::I24 => build::<cpal::I24>(device, config, rate, s, signal, health),
                SampleFormat::I32 => build::<i32>(device, config, rate, s, signal, health),
                SampleFormat::I64 => build::<i64>(device, config, rate, s, signal, health),
                SampleFormat::U8 => build::<u8>(device, config, rate, s, signal, health),
                SampleFormat::U16 => build::<u16>(device, config, rate, s, signal, health),
                SampleFormat::U24 => build::<cpal::U24>(device, config, rate, s, signal, health),
                SampleFormat::U32 => build::<u32>(device, config, rate, s, signal, health),
                SampleFormat::U64 => build::<u64>(device, config, rate, s, signal, health),
                other => return Err(format!("unsupported output sample format {other}")),
            }
            .map_err(|e| format!("audio output stream: {e}"))?;
            ready();
            stream
                .play()
                .map_err(|e| format!("audio output play: {e}"))?;
            Ok(stream)
        };
        start(preferred).or_else(|error| match preferred {
            BufferSize::Fixed(_) => {
                signal.store(STREAMING, Ordering::Release);
                start(BufferSize::Default)
            }
            BufferSize::Default => Err(error),
        })
    }

    fn build<T: SizedSample + FromSample<f32>>(
        device: &Device,
        config: StreamConfig,
        mix_rate: u32,
        state: Arc<Mutex<AudioCallbackState>>,
        signal: Arc<AtomicU8>,
        health: Arc<CallbackHealth>,
    ) -> Result<Stream, cpal::Error> {
        let channels = usize::from(config.channels.max(1));
        let device_rate = config.sample_rate;
        let mut adapter =
            (mix_rate != device_rate).then(|| DeviceRate::new(mix_rate, device_rate, CHUNK_FRAMES));
        let fade_frames = (device_rate / 200).max(1) as usize;
        let mut fade = 0_usize;
        let mut stereo = vec![0.0_f32; CHUNK_FRAMES * 2];
        let failure = signal.clone();
        let atomics = state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .atomics
            .clone();
        let mut previous: Option<(Instant, Duration, bool)> = None;
        device.build_output_stream(
            config,
            move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
                let started = Instant::now();
                let times = info.timestamp();
                let heard = started + times.playback.duration_since(times.callback);
                let frames = data.len() / channels;
                let budget = Duration::from_secs_f64(frames as f64 / f64::from(device_rate));
                let active = !atomics.output_idle.load(Ordering::Relaxed);
                let gap = previous
                    .replace((started, budget, active))
                    .filter(|&(_, _, was_active)| was_active && active)
                    .map_or(Duration::ZERO, |(last, period, _)| {
                        let excess = (started - last).saturating_sub(period);
                        // Ignore routine jitter below one eighth of a period.
                        if excess > period / 8 {
                            excess
                        } else {
                            Duration::ZERO
                        }
                    });
                let mut missed = 0;
                let mut modes = 0;
                let mut done = 0;
                while done < frames {
                    let status = signal.load(Ordering::Acquire);
                    let fade_out = status == FADING_OUT;
                    if status == SILENT || status == FAILED {
                        break;
                    }
                    let mut n = (frames - done).min(CHUNK_FRAMES);
                    if fade_out {
                        n = n.min(fade);
                    }
                    let pcm = &mut stereo[..n * 2];
                    // Never wait: the control side does not hold this lock
                    // while a stream renders.
                    match state.try_lock() {
                        Ok(mut s) => {
                            // Later chunks of this block follow on from here.
                            s.heard_at = Some(
                                heard
                                    + Duration::from_secs_f64(done as f64 / f64::from(device_rate)),
                            );
                            if let Some(adapter) = &mut adapter {
                                adapter.render(pcm, |input| {
                                    for chunk in input.chunks_mut(CHUNK_FRAMES * 2) {
                                        s.process_callback(chunk);
                                        modes |= s.render_activity;
                                    }
                                });
                            } else {
                                s.process_callback(pcm);
                                modes |= s.render_activity;
                            }
                        }
                        Err(_) => {
                            missed += 1;
                            pcm.fill(0.0);
                        }
                    }
                    let out = &mut data[done * channels..(done + n) * channels];
                    for (frame, lr) in out.chunks_exact_mut(channels).zip(pcm.chunks_exact(2)) {
                        let gain = if fade_out {
                            fade -= 1;
                            fade as f32 / fade_frames as f32
                        } else {
                            let gain = fade as f32 / fade_frames as f32;
                            fade = (fade + 1).min(fade_frames);
                            gain
                        };
                        let safe = |v: f32| {
                            if v.is_finite() {
                                (v * gain).clamp(-1.0, 1.0)
                            } else {
                                0.0
                            }
                        };
                        if channels == 1 {
                            frame[0] = T::from_sample(safe((lr[0] + lr[1]) * 0.5));
                        } else {
                            frame[0] = T::from_sample(safe(lr[0]));
                            frame[1] = T::from_sample(safe(lr[1]));
                            for extra in &mut frame[2..] {
                                *extra = T::from_sample(0.0);
                            }
                        }
                    }
                    done += n;
                    if fade_out && fade == 0 {
                        let _ = signal.compare_exchange(
                            FADING_OUT,
                            SILENT,
                            Ordering::Release,
                            Ordering::Relaxed,
                        );
                        break;
                    }
                }
                for sample in &mut data[done * channels..] {
                    *sample = T::from_sample(0.0);
                }
                health.record(started.elapsed(), budget, gap, missed, modes);
            },
            move |_| failure.store(FAILED, Ordering::Release),
            None,
        )
    }

    /// Runs the output until `stop`: opens the stream, pauses it when idle,
    /// takes commands while paused, and reopens it after a failure.
    pub fn run(
        state: Arc<Mutex<AudioCallbackState>>,
        atomics: Arc<SharedAtomics>,
        rate: u32,
        stop: Arc<AtomicBool>,
        wake: super::Wake,
        route: impl Fn(Option<OutputDevice>),
    ) {
        let poll = |disconnected| {
            if let Ok(mut s) = state.try_lock() {
                s.poll_without_output();
                if disconnected {
                    s.output_disconnected();
                }
            }
        };
        let (reclaim, garbage) = crossbeam_channel::bounded(PCM_RECLAIM_CAPACITY);
        state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_pcm_reclaimer(Some(reclaim));
        let health = Arc::new(CallbackHealth::default());
        let mut next_report = Instant::now();
        while !stop.load(Ordering::Acquire) {
            let signal = Arc::new(AtomicU8::new(STREAMING));
            let opened = preferred_device().and_then(|(device, config)| {
                let id = identity(&device);
                let mut announce = Some(id.clone());
                let mut ready = || {
                    if let Some(output) = announce.take() {
                        route(Some(output));
                    }
                };
                let mut start = |at: &Device| {
                    signal.store(STREAMING, Ordering::Release);
                    open(
                        at,
                        config,
                        &state,
                        rate,
                        signal.clone(),
                        &health,
                        &mut ready,
                    )
                };
                #[cfg(target_os = "macos")]
                let stream = device
                    .id()
                    .ok()
                    .and_then(|uid| cpal::default_host().device_by_id(&uid))
                    .and_then(|pinned| start(&pinned).ok())
                    .map_or_else(|| start(&device), Ok)?;
                #[cfg(not(target_os = "macos"))]
                let stream = start(&device)?;
                Ok((stream, id, config))
            });
            let (stream, id, config) = match opened {
                Ok(opened) => opened,
                Err(_) => {
                    route(None);
                    let until = Instant::now() + Duration::from_secs(1);
                    while Instant::now() < until && !stop.load(Ordering::Acquire) {
                        poll(true);
                        garbage.try_iter().for_each(drop);
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    continue;
                }
            };
            if let Ok(mut info) = atomics.output_format.lock() {
                let conversion = if config.sample_rate() != rate {
                    "resampled to "
                } else {
                    ""
                };
                *info = Some(format!(
                    "Device · {conversion}{} Hz · {} · {} ch",
                    config.sample_rate(),
                    config.sample_format(),
                    config.channels()
                ));
            }
            let mut running = true;
            let mut can_pause = true;
            let mut idle_since: Option<Instant> = None;
            let mut next_device_poll = Instant::now() + DEVICE_POLL;
            let mut busy_until = Instant::now();
            while !stop.load(Ordering::Acquire) && signal.load(Ordering::Acquire) != FAILED {
                if running {
                    std::thread::sleep(BUSY);
                } else if wake.wait(if Instant::now() < busy_until {
                    BUSY
                } else {
                    REST
                }) {
                    busy_until = Instant::now() + SETTLE;
                }
                garbage.try_iter().for_each(drop);
                if Instant::now() >= next_report && health.report() {
                    next_report = Instant::now() + REPORT_INTERVAL;
                }
                if Instant::now() >= next_device_poll {
                    next_device_poll = Instant::now() + DEVICE_POLL;
                    let host = cpal::default_host();
                    if let Some(device) = host.default_output_device() {
                        let current_device = identity(&device);
                        // Opening a second ALSA PCM to probe its rate can fail.
                        let current_config = device.default_output_config();
                        if current_config.as_ref().is_ok_and(|current| {
                            id != current_device
                                || config.sample_rate() != current.sample_rate()
                                || config.sample_format() != current.sample_format()
                                || config.channels() != current.channels()
                        }) || (cfg!(target_os = "macos") && id != current_device)
                        {
                            if running && !atomics.output_idle.load(Ordering::Relaxed) {
                                let _ = signal.compare_exchange(
                                    STREAMING,
                                    FADING_OUT,
                                    Ordering::Release,
                                    Ordering::Relaxed,
                                );
                                let deadline = Instant::now() + Duration::from_millis(80);
                                while Instant::now() < deadline
                                    && signal.load(Ordering::Acquire) == FADING_OUT
                                {
                                    std::thread::sleep(Duration::from_millis(2));
                                }
                            }
                            break;
                        }
                    }
                }
                let idle = atomics.output_idle.load(Ordering::Relaxed);
                if running {
                    if !idle {
                        idle_since = None;
                    } else if can_pause
                        && idle_since.get_or_insert_with(Instant::now).elapsed() >= IDLE_PAUSE
                    {
                        if stream.pause().is_ok() {
                            running = false;
                        } else {
                            can_pause = false;
                        }
                    }
                } else {
                    poll(false);
                    if !atomics.output_idle.load(Ordering::Relaxed) {
                        if stream.play().is_err() {
                            break;
                        }
                        running = true;
                        idle_since = None;
                    }
                }
            }
            if let Ok(mut info) = atomics.output_format.lock() {
                *info = None;
            }
            drop(stream);
            if !stop.load(Ordering::Acquire) {
                poll(true);
            }
        }
        state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_pcm_reclaimer(None);
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn forty_milliseconds_uses_the_range_that_the_device_reports() {
            let range = |min, max| SupportedBufferSize::Range { min, max };
            assert_eq!(
                preferred_buffer(48_000, range(16, 4096)),
                BufferSize::Fixed(1920)
            );
            assert_eq!(
                preferred_buffer(44_100, range(16, 4096)),
                BufferSize::Fixed(1764)
            );
            assert_eq!(
                preferred_buffer(48_000, range(16, 512)),
                BufferSize::Fixed(512)
            );
            assert_eq!(
                preferred_buffer(48_000, range(2048, 4096)),
                BufferSize::Fixed(2048)
            );
            assert_eq!(
                preferred_buffer(48_000, SupportedBufferSize::Unknown),
                BufferSize::Default
            );
        }

        #[test]
        fn timing_counts_gaps_overruns_and_lock_failures_separately() {
            let health = CallbackHealth::default();
            let ms = Duration::from_millis;
            health.record(ms(11), ms(10), ms(2), 0, RENDERED_CROSSFADE);
            health.record(ms(3), ms(10), Duration::ZERO, 2, RENDERED_TEMPO_CHANGE);
            health.record(ms(4), ms(10), Duration::ZERO, 0, 0);
            assert_eq!(health.overruns.load(Ordering::Relaxed), 1);
            assert_eq!(health.late_gaps.load(Ordering::Relaxed), 1);
            assert_eq!(health.missed_locks.load(Ordering::Relaxed), 2);
            assert_eq!(health.worst_work_us.load(Ordering::Relaxed), 11_000);
            assert_eq!(health.worst_gap_us.load(Ordering::Relaxed), 2000);
            assert_eq!(health.peak_load.load(Ordering::Relaxed), 110);
            assert_eq!(
                health.modes.load(Ordering::Relaxed),
                RENDERED_CROSSFADE | RENDERED_TEMPO_CHANGE
            );
            assert!(health.report());
            assert!(!health.report());
        }
    }
}

/// Why no output plays here, if none does.
pub fn unavailable() -> Option<String> {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    {
        device::unavailable()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        Some("native audio output is built for macOS, Windows, and Linux".into())
    }
}

/// The rate the engine mixes at.
pub fn mix_rate() -> u32 {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    {
        device::mix_rate()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        48000
    }
}

/// Starts the output thread for `state`.
pub fn start(
    state: Arc<Mutex<AudioCallbackState>>,
    atomics: Arc<SharedAtomics>,
    rate: u32,
    wake: Wake,
    route: impl Fn(Option<OutputDevice>) + Send + 'static,
) -> Result<Output, String> {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    {
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = stop.clone();
        let bell = wake.clone();
        let thread = std::thread::Builder::new()
            .name("heya-audio-output".into())
            .spawn(move || device::run(state, atomics, rate, flag, bell, route))
            .map_err(|e| format!("audio output thread: {e}"))?;
        Ok(Output {
            stop,
            wake,
            thread: Some(thread),
        })
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = (state, atomics, rate, wake, route);
        Err("native audio output is built for macOS, Windows, and Linux".into())
    }
}
