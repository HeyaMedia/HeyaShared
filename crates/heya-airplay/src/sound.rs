//! Sound in packets, each with the time at which it is to be heard.
use crate::{
    clock::Clock,
    pair::{Line, cipher, seal},
    rtsp::{Control, PLIST},
};
use anyhow::{Context, Result, ensure};
use chacha20poly1305::ChaCha20Poly1305;
use plist::{Dictionary, Value};
use std::{
    collections::VecDeque,
    net::{IpAddr, SocketAddr},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    net::{TcpStream, UdpSocket},
    task::JoinHandle,
};

pub const RATE: u32 = 44_100;
/// Frames in one packet.
pub const FRAMES: usize = 352;
/// From leaving here to the time that a speaker is told for it.
const AHEAD: u32 = 77_175;
/// Every speaker plays a quarter of a second after the time that it is told.
const LATER: u32 = 11_025;
/// So many sent packets can be sent once more, about four seconds.
const KEPT: usize = 512;
const SECOND: i64 = 1_000_000_000;

#[derive(Clone, Copy, Debug)]
pub struct Speaker {
    pub address: SocketAddr,
}

/// What a speaker with a screen shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Song {
    pub title: String,
    pub artist: String,
    pub album: String,
}

/// Which frame is heard at which time of the clock.
#[derive(Clone, Copy, Debug)]
struct Anchor {
    frame: u32,
    sent: i64,
}

impl Anchor {
    /// When this frame leaves here.
    fn leaves(self, frame: u32) -> i64 {
        self.sent + i64::from(frame.wrapping_sub(self.frame)) * SECOND / i64::from(RATE)
    }
}

struct Shared {
    clock: Mutex<Clock>,
    /// None while nothing plays.
    playing: Mutex<Option<(Anchor, u32, bool)>>,
    sent: Mutex<VecDeque<(u16, Vec<u8>)>>,
    /// The next frame to be sent.
    frame: AtomicU32,
}

pub struct Sender {
    remote: Remote,
    shared: Arc<Shared>,
    data: UdpSocket,
    cipher: ChaCha20Poly1305,
    ssrc: u32,
    sequence: u16,
    frame: u32,
    count: u64,
    anchor: Option<Anchor>,
    tasks: Vec<JoinHandle<()>>,
}

/// What steers a speaker. It waits for answers, so it does not belong where the
/// sound is sent.
#[derive(Clone)]
pub struct Remote {
    control: Arc<tokio::sync::Mutex<Control>>,
    shared: Arc<Shared>,
    speaker: IpAddr,
    /// How loud the speaker says that it begins.
    first: Option<f32>,
    /// What the speaker says that it can do, a bit for each thing.
    can: Option<u64>,
}

/// The bits of what a speaker with a screen shows.
const PICTURE: u64 = 1 << 15;
const PROGRESS: u64 = 1 << 16;
const TEXT: u64 = 1 << 17;

impl Drop for Sender {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

fn dictionary(items: Vec<(&str, Value)>) -> Dictionary {
    items.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn port(from: &Dictionary, name: &str) -> Option<u16> {
    let port = from.get(name)?.as_unsigned_integer()?;
    u16::try_from(port).ok().filter(|port| *port > 0)
}

impl Sender {
    /// Connect, pair and make the speaker ready. It is silent until `send`.
    pub async fn connect(speaker: Speaker, clock: Clock, name: &str) -> Result<Self> {
        let mut mac: [u8; 6] = rand::random();
        mac[0] = mac[0] & 0xfc | 2;
        let device = mac.map(|b| format!("{b:02X}")).join(":");
        let mut control = Control::open(speaker.address, rand::random(), &device).await?;
        // Some speakers want to be asked who they are before anything else.
        let about = control.ask("GET", Some("/info"), "", None).await?.body;
        let about = Value::from_reader(std::io::Cursor::new(about)).ok();
        let about = about.as_ref().and_then(Value::as_dictionary);
        let first = about.and_then(|about| about.get("initialVolume")?.as_real());
        let can = about.and_then(|about| about.get("features")?.as_unsigned_integer());
        let key = control.pair().await?;
        let (own, ip) = (control.own()?.ip(), speaker.address.ip());
        let peer = Value::Dictionary(dictionary(vec![
            (
                "Addresses",
                Value::Array(vec![clock.address.to_string().into()]),
            ),
            ("ID", clock.address.to_string().into()),
            ("SupportsClockPortMatchingOverride", false.into()),
        ]));
        let session = uuid();
        let answer = control
            .plist(
                "SETUP",
                dictionary(vec![
                    ("deviceID", device.as_str().into()),
                    ("macAddress", device.as_str().into()),
                    ("sessionUUID", session.as_str().into()),
                    ("groupUUID", session.as_str().into()),
                    ("groupContainsGroupLeader", false.into()),
                    ("isMultiSelectAirPlay", true.into()),
                    ("name", name.into()),
                    ("model", "Heya".into()),
                    ("sourceVersion", "550.10".into()),
                    ("timingProtocol", "PTP".into()),
                    ("timingPeerInfo", peer.clone()),
                    ("timingPeerList", Value::Array(vec![peer])),
                ]),
            )
            .await?;
        let mut tasks = Vec::new();
        // The speaker says on this line what is pressed on it. It must be open.
        if let Some(port) = port(&answer, "eventPort") {
            let events = TcpStream::connect((ip, port)).await?;
            let read = Line::new(&key, "Events-Salt", "Events-Read-Encryption-Key");
            tasks.push(tokio::spawn(listen(events, read)));
        }
        let any: IpAddr = if own.is_ipv4() {
            [0; 4].into()
        } else {
            [0; 16].into()
        };
        let marks = Arc::new(UdpSocket::bind((any, 0)).await?);
        let secret: [u8; 32] = rand::random();
        let stream = dictionary(vec![
            ("type", 96.into()),
            // ALAC, 44.1 kHz, 16 bits, two channels.
            ("ct", 2.into()),
            ("audioFormat", 0x40000.into()),
            ("audioMode", "default".into()),
            ("sr", RATE.into()),
            ("spf", (FRAMES as u32).into()),
            ("isMedia", true.into()),
            ("latencyMin", LATER.into()),
            ("latencyMax", 88200.into()),
            ("supportsDynamicStreamID", false.into()),
            ("streamConnectionID", rand::random::<u32>().into()),
            ("controlPort", marks.local_addr()?.port().into()),
            ("shk", Value::Data(secret.to_vec())),
        ]);
        let streams = Value::Array(vec![Value::Dictionary(stream)]);
        let answer = control
            .plist("SETUP", dictionary(vec![("streams", streams)]))
            .await?;
        let stream = answer
            .get("streams")
            .and_then(|s| s.as_array()?.first()?.as_dictionary())
            .context("the speaker opened no stream")?;
        let to = |name| Some(SocketAddr::new(ip, port(stream, name)?));
        let data_to = to("dataPort").context("the speaker named no port for sound")?;
        let marks_to = to("controlPort").context("the speaker named no port for time")?;
        let data = UdpSocket::bind((any, 0)).await?;
        data.connect(data_to).await?;
        let peers: Vec<Value> = [ip, clock.address].map(|a| a.to_string().into()).to_vec();
        let mut list = Vec::new();
        Value::Array(peers).to_writer_binary(&mut list)?;
        control
            .ask("SETPEERS", None, "", Some(("/peer-list-changed", &list)))
            .await?;
        control.must("RECORD", None, "", None).await?;
        let frame = rand::random();
        let shared = Arc::new(Shared {
            clock: Mutex::new(clock),
            playing: Mutex::new(None),
            sent: Mutex::default(),
            frame: AtomicU32::new(frame),
        });
        tasks.push(tokio::spawn(mark(marks.clone(), marks_to, shared.clone())));
        tasks.push(tokio::spawn(again(marks, marks_to.ip(), shared.clone())));
        let remote = Remote {
            control: Arc::new(tokio::sync::Mutex::new(control)),
            shared: shared.clone(),
            speaker: ip,
            first: first.map(|level| share(level as f32)),
            can,
        };
        Ok(Self {
            remote,
            shared,
            data,
            cipher: cipher(&secret),
            ssrc: rand::random(),
            sequence: rand::random(),
            frame,
            count: 0,
            anchor: None,
            tasks,
        })
    }

    /// The clock drifts a little from ours: tell what it says now.
    pub fn set_clock(&self, clock: Clock) {
        *self.shared.clock.lock().unwrap() = clock;
    }

    /// The time of the clock at which the next frame leaves here. To play in
    /// several rooms, begin all of them with the same one.
    pub fn begin(&mut self, at: i64) {
        self.anchor = Some(Anchor {
            frame: self.frame,
            sent: at,
        });
    }

    /// Send one packet: `FRAMES` frames of left and right. It waits until the
    /// packet is due, so whoever sends without a pause keeps the right speed.
    pub async fn send(&mut self, frames: &[i16]) -> Result<()> {
        ensure!(frames.len() == FRAMES * 2, "a packet has {FRAMES} frames");
        let now = || self.shared.clock.lock().unwrap().now();
        let anchor = *self.anchor.get_or_insert_with(|| Anchor {
            frame: self.frame,
            sent: now(),
        });
        let wait = anchor.leaves(self.frame) - now();
        if wait > 0 {
            tokio::time::sleep(Duration::from_nanos(wait as u64)).await;
        }
        let first = {
            let mut playing = self.shared.playing.lock().unwrap();
            let first = playing.is_none();
            let next = self.frame.wrapping_add(FRAMES as u32);
            let marked = playing.is_some_and(|(_, _, marked)| marked);
            *playing = Some((anchor, next, marked));
            first
        };
        let mut packet = vec![0x80, if first { 0xe0 } else { 0x60 }];
        packet.extend(self.sequence.to_be_bytes());
        packet.extend(self.frame.to_be_bytes());
        packet.extend(self.ssrc.to_be_bytes());
        let tail = self.count.to_le_bytes();
        let sealed = seal(&self.cipher, tail, &alac(frames), &packet[4..12])?;
        packet.extend(sealed);
        packet.extend(tail);
        // A full queue loses one packet, and the speaker asks for it again.
        let _ = self.data.send(&packet).await;
        {
            let mut sent = self.shared.sent.lock().unwrap();
            if sent.len() == KEPT {
                sent.pop_front();
            }
            sent.push_back((self.sequence, packet));
        }
        self.sequence = self.sequence.wrapping_add(1);
        self.frame = self.frame.wrapping_add(FRAMES as u32);
        self.shared.frame.store(self.frame, Ordering::Relaxed);
        self.count += 1;
        Ok(())
    }

    /// How late the next packet is. A speaker drops what is much too late.
    pub fn late(&self) -> Duration {
        let Some(anchor) = self.anchor else {
            return Duration::ZERO;
        };
        let now = self.shared.clock.lock().unwrap().now();
        Duration::from_nanos((now - anchor.leaves(self.frame)).max(0) as u64)
    }

    /// How long until the last sound that was sent is heard.
    pub fn left(&self) -> Duration {
        let Some(anchor) = self.anchor else {
            return Duration::ZERO;
        };
        let now = self.shared.clock.lock().unwrap().now();
        let end = anchor.leaves(self.frame) + i64::from(AHEAD + LATER) * SECOND / i64::from(RATE);
        Duration::from_nanos((end - now).max(0) as u64)
    }

    /// Be silent at once and forget what was not heard yet: for a pause, a
    /// seek and another song. The next `send` begins anew.
    pub async fn flush(&mut self) -> Result<()> {
        let info = format!("RTP-Info: seq={};rtptime={}\r\n", self.sequence, self.frame);
        *self.shared.playing.lock().unwrap() = None;
        self.anchor = None;
        self.shared.sent.lock().unwrap().clear();
        let mut control = self.remote.control.lock().await;
        control.must("FLUSH", None, &info, None).await?;
        Ok(())
    }

    /// Steers the speaker while this sends.
    pub fn remote(&self) -> Remote {
        self.remote.clone()
    }

    pub async fn close(self) -> Result<()> {
        let mut body = Vec::new();
        Value::Dictionary(Dictionary::new()).to_writer_binary(&mut body)?;
        let mut control = self.remote.control.lock().await;
        control
            .ask("TEARDOWN", None, "", Some((PLIST, &body)))
            .await?;
        Ok(())
    }
}

/// A level in decibels as a share from 0 to 1.
fn share(level: f32) -> f32 {
    ((level + 30.0) / 30.0).clamp(0.0, 1.0)
}

impl Remote {
    /// How loud the speaker is, from 0 to 1. Not every one says it.
    pub async fn loudness(&self) -> Option<f32> {
        let body = Some(("text/parameters", &b"volume\r\n"[..]));
        let mut control = self.control.lock().await;
        let reply = control.ask("GET_PARAMETER", None, "", body).await.ok()?;
        let text = String::from_utf8(reply.body).ok()?;
        let level = text.trim().strip_prefix("volume:");
        let level = level.and_then(|level| level.trim().parse().ok());
        level.map(share).or(self.first)
    }

    /// From 0 to 1.
    pub async fn volume(&self, volume: f32) -> Result<()> {
        let level = if volume <= 0.0 {
            -144.0
        } else {
            volume.min(1.0) * 30.0 - 30.0
        };
        let body = format!("volume: {level:.6}\r\n");
        self.set("text/parameters", body.as_bytes()).await
    }

    /// Whether it shows this. One that does not say so is not asked: it could
    /// leave the question without an answer.
    fn shows(&self, what: u64) -> bool {
        self.can.is_some_and(|can| can & what != 0)
    }

    /// Whether the speaker takes a picture.
    pub fn takes_pictures(&self) -> bool {
        self.shows(PICTURE)
    }

    pub async fn song(&self, song: &Song) -> Result<()> {
        if !self.shows(TEXT) {
            return Ok(());
        }
        let mut inner = Vec::new();
        for (name, value) in [
            (b"minm", &song.title),
            (b"asar", &song.artist),
            (b"asal", &song.album),
        ] {
            tagged(&mut inner, name, value.as_bytes());
        }
        let mut body = Vec::new();
        tagged(&mut body, b"mlit", &inner);
        self.set("application/x-dmap-tagged", &body).await
    }

    /// A picture as JPEG or PNG.
    pub async fn picture(&self, kind: &str, bytes: &[u8]) -> Result<()> {
        if !self.takes_pictures() {
            return Ok(());
        }
        self.set(kind, bytes).await
    }

    /// Where the song stands. The next frame to be sent is at `position`.
    pub async fn progress(&self, position: Duration, length: Duration) -> Result<()> {
        if !self.shows(PROGRESS) {
            return Ok(());
        }
        let frames = |time: Duration| (time.as_secs_f64() * f64::from(RATE)) as u64 as u32;
        let next = self.shared.frame.load(Ordering::Relaxed);
        let start = next.wrapping_sub(frames(position));
        let end = start.wrapping_add(frames(length));
        let body = format!("progress: {start}/{next}/{end}\r\n");
        self.set("text/parameters", body.as_bytes()).await
    }

    /// What a speaker cannot show or set it may refuse.
    async fn set(&self, kind: &str, body: &[u8]) -> Result<()> {
        let next = self.shared.frame.load(Ordering::Relaxed);
        let info = format!("RTP-Info: rtptime={next}\r\n");
        let mut control = self.control.lock().await;
        control
            .ask("SET_PARAMETER", None, &info, Some((kind, body)))
            .await?;
        Ok(())
    }

    /// Keep the speaker and its clock at `helper`, until the speaker is gone.
    /// One that hears nothing for some time lets go.
    pub async fn keep(&self, helper: SocketAddr) -> anyhow::Error {
        for tick in 0u64.. {
            tokio::time::sleep(Duration::from_secs(2)).await;
            // While the helper starts anew, the time goes on as before.
            if tick % 4 == 3
                && let Ok(clock) = Clock::ask(helper, &[self.speaker]).await
            {
                *self.shared.clock.lock().unwrap() = clock;
            }
            let mut control = self.control.lock().await;
            if let Err(error) = control.ask("POST", Some("/feedback"), "", None).await {
                return error;
            }
        }
        unreachable!("the ticks have no end")
    }
}

fn uuid() -> String {
    let mut bytes: [u8; 16] = rand::random();
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex = bytes.map(|b| format!("{b:02X}")).concat();
    [
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..],
    ]
    .join("-")
}

fn tagged(out: &mut Vec<u8>, name: &[u8; 4], value: &[u8]) {
    out.extend(name);
    out.extend((value.len() as u32).to_be_bytes());
    out.extend(value);
}

/// ALAC in its form without compression: 23 bits before the samples, which
/// say so, and three after them.
fn alac(frames: &[i16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(frames.len() * 2 + 4);
    out.extend([0x20, 0]);
    // The third byte ends with the first bit of the first sample.
    let mut held: u8 = 0b10;
    for sample in frames {
        for byte in sample.to_be_bytes() {
            out.push(held | byte >> 7);
            held = byte << 1;
        }
    }
    out.push(held | 1);
    out.push(0b1100_0000);
    out
}

/// Say twice a second which frame belongs to which time.
async fn mark(socket: Arc<UdpSocket>, to: SocketAddr, shared: Arc<Shared>) {
    loop {
        let now = {
            let mut playing = shared.playing.lock().unwrap();
            playing.as_mut().map(|(anchor, next, marked)| {
                let first = !std::mem::replace(marked, true);
                (*anchor, *next, first)
            })
        };
        let Some((anchor, next, first)) = now else {
            // The marks must begin with the first packet, or all is late.
            tokio::time::sleep(Duration::from_millis(2)).await;
            continue;
        };
        let identity = shared.clock.lock().unwrap().identity;
        let mut out = vec![if first { 0x90 } else { 0x80 }, 0xd7, 0, 6];
        out.extend(next.wrapping_sub(AHEAD).to_be_bytes());
        out.extend(anchor.leaves(next).to_be_bytes());
        out.extend(next.to_be_bytes());
        out.extend(identity);
        let _ = socket.send_to(&out, to).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Send packets once more that did not arrive.
async fn again(socket: Arc<UdpSocket>, speaker: IpAddr, shared: Arc<Shared>) {
    let mut buffer = [0; 512];
    loop {
        let Ok((length, from)) = socket.recv_from(&mut buffer).await else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        if from.ip().to_canonical() != speaker.to_canonical() {
            continue;
        }
        for packet in wanted(&buffer[..length], &shared.sent.lock().unwrap()) {
            let _ = socket.try_send_to(&packet, from);
        }
    }
}

fn wanted(request: &[u8], sent: &VecDeque<(u16, Vec<u8>)>) -> Vec<Vec<u8>> {
    let [_, 0xd5, _, _, a, b, c, d, ..] = *request else {
        return Vec::new();
    };
    let (first, count) = (u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d]));
    let asked = |sequence: u16| sequence.wrapping_sub(first) < count;
    sent.iter()
        .filter(|(sequence, _)| asked(*sequence))
        .map(|(_, packet)| [&[0x80, 0xd6, 0, 1], &packet[..]].concat())
        .collect()
}

/// Read what the speaker says, so that its line does not fill.
async fn listen(mut events: TcpStream, mut line: Line) {
    let (mut wire, mut buffer) = (Vec::new(), [0; 4096]);
    while let Ok(length @ 1..) = events.read(&mut buffer).await {
        wire.extend(&buffer[..length]);
        if line.open(&mut wire).is_err() {
            wire.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_without_compression_has_its_frame_of_bits() {
        let frames: Vec<i16> = (0..FRAMES as i16 * 2).map(|n| n * 40 - 9000).collect();
        let out = alac(&frames);
        let bits: Vec<u8> = out
            .iter()
            .flat_map(|byte| (0..8).rev().map(move |n| byte >> n & 1))
            .collect();
        let head: String = bits[..23].iter().map(|b| b.to_string()).collect();
        assert_eq!(head, "00100000000000000000001");
        let read = |at: usize| {
            bits[at..at + 16]
                .iter()
                .fold(0u16, |n, b| n << 1 | u16::from(*b))
        };
        for (n, sample) in frames.iter().enumerate() {
            assert_eq!(read(23 + n * 16) as i16, *sample, "{n}");
        }
        let end = 23 + frames.len() * 16;
        assert_eq!(bits[end..end + 3], [1, 1, 1]);
        assert_eq!(out.len(), (end + 3).div_ceil(8));
    }

    #[test]
    fn only_the_missing_packets_go_out_again() {
        let sent: VecDeque<_> = [65534, 65535, 0, 1].map(|n| (n, vec![n as u8])).into();
        let ask = [0x80, 0xd5, 0, 1, 0xff, 0xff, 0, 2];
        let found = wanted(&ask, &sent);
        assert_eq!(found, [[0x80, 0xd6, 0, 1, 255], [0x80, 0xd6, 0, 1, 0]]);
        assert!(wanted(&ask[..6], &sent).is_empty());
    }

    #[test]
    fn a_frame_leaves_at_its_time_also_past_the_end_of_the_count() {
        let anchor = Anchor {
            frame: u32::MAX - 10,
            sent: 5,
        };
        assert_eq!(anchor.leaves(RATE.wrapping_sub(11)), 5 + SECOND);
    }

    #[test]
    fn decibels_become_a_share() {
        assert_eq!([-144.0, -30.0, -15.0, 0.0].map(share), [0.0, 0.0, 0.5, 1.0]);
    }
}
