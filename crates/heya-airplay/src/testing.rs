//! A speaker and a clock on this computer that make no sound. The speaker keeps
//! what it would have played, and when.
use crate::{
    clock::{self, Speakers},
    pair::{self, Line, cipher},
    rtsp::PLIST,
    sound::{FRAMES, RATE, Song},
};
use anyhow::{Context, Result, bail};
use chacha20poly1305::aead::{Aead, Payload};
use plist::{Dictionary, Value};
use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex, MutexGuard},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::Notify,
};

const HERE: (Ipv4Addr, u16) = (Ipv4Addr::LOCALHOST, 0);

#[derive(Default)]
pub struct Heard {
    /// The time at which each packet is heard, and its samples: left and right.
    packets: Vec<(i64, Vec<i16>)>,
    /// This frame is heard at this time.
    mark: Option<(u32, i64)>,
    /// Packets that came before the first mark.
    early: Vec<(u32, Vec<i16>)>,
    /// In decibels.
    pub volume: f32,
    pub connections: usize,
    /// Whether somebody is connected.
    pub open: bool,
    /// What its screen shows.
    pub song: Song,
    /// The kind of the picture, and its bytes.
    pub picture: Option<(String, Vec<u8>)>,
    /// The first frame of the song and the one after its last.
    progress: Option<(u32, u32)>,
}

impl Heard {
    fn time(&self, frame: u32) -> Option<i64> {
        let (known, at) = self.mark?;
        let apart = i64::from(frame.wrapping_sub(known) as i32);
        Some(at + apart * 1_000_000_000 / i64::from(RATE))
    }

    fn take(&mut self, frame: u32, samples: Vec<i16>) {
        match self.time(frame) {
            Some(at) => self.packets.push((at, samples)),
            None => self.early.push((frame, samples)),
        }
    }

    /// The second of the song that is heard now, as its screen shows it, and
    /// how many it has.
    pub fn place(&self) -> Option<(f64, f64)> {
        let (start, end) = self.progress?;
        let since = (clock::now() - self.time(start)?) as f64 / 1e9;
        let length = f64::from(end.wrapping_sub(start)) / f64::from(RATE);
        Some((since, length))
    }

    fn show(&mut self, kind: &str, body: &[u8]) -> Result<()> {
        if kind.starts_with("image/") {
            self.picture = Some((kind.to_owned(), body.to_vec()));
        } else if kind == "application/x-dmap-tagged" {
            // A list, and in it the names.
            let mut rest = body.get(8..).context("no list")?;
            while let Some((head, more)) = rest.split_at_checked(8) {
                let length = u32::from_be_bytes(head[4..].try_into()?) as usize;
                let (value, after) = more.split_at_checked(length).context("cut off")?;
                let value = String::from_utf8(value.to_vec())?;
                match &head[..4] {
                    b"minm" => self.song.title = value,
                    b"asar" => self.song.artist = value,
                    b"asal" => self.song.album = value,
                    _ => {}
                }
                rest = after;
            }
        } else {
            let text = String::from_utf8_lossy(body);
            if let Some(level) = text.trim().strip_prefix("volume: ") {
                self.volume = level.parse()?;
            } else if let Some(at) = text.trim().strip_prefix("progress: ") {
                let at: Vec<u32> = at.split('/').filter_map(|n| n.parse().ok()).collect();
                let &[start, _, end] = &at[..] else {
                    bail!("no progress: {text}");
                };
                self.progress = Some((start, end));
            }
        }
        Ok(())
    }

    /// What was heard up to now, in stretches without a gap.
    pub fn stretches(&self) -> Vec<Vec<i16>> {
        let packet = FRAMES as i64 * 1_000_000_000 / i64::from(RATE);
        let (now, mut end) = (clock::now(), None);
        let mut out: Vec<Vec<i16>> = Vec::new();
        for (at, samples) in self.packets.iter().filter(|(at, _)| *at <= now) {
            if end.is_none_or(|end: i64| (at - end).abs() > packet / 4) {
                out.push(Vec::new());
            }
            out.last_mut().expect("one").extend(samples);
            end = Some(at + packet);
        }
        out
    }
}

pub struct StandIn {
    pub speaker: SocketAddr,
    pub clock: SocketAddr,
    heard: Arc<Mutex<Heard>>,
    taken: Arc<Notify>,
}

impl StandIn {
    pub async fn start() -> Result<Self> {
        let (asked, door) = (UdpSocket::bind(HERE).await?, TcpListener::bind(HERE).await?);
        let (clock, speaker) = (asked.local_addr()?, door.local_addr()?);
        tokio::spawn(
            async move { clock::answer(&asked, &[2; 8], &Speakers::default(), None).await },
        );
        let heard = Arc::new(Mutex::new(Heard::default()));
        let (own, taken) = (heard.clone(), Arc::new(Notify::new()));
        let end = taken.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = door.accept().await {
                let (own, end) = (own.clone(), end.clone());
                tokio::spawn(async move {
                    {
                        let mut heard = own.lock().unwrap();
                        heard.connections += 1;
                        heard.open = true;
                    }
                    tokio::select! {
                        _ = serve(stream, &own) => {}
                        () = end.notified() => {}
                    }
                    own.lock().unwrap().open = false;
                });
            }
        });
        Ok(Self {
            speaker,
            clock,
            heard,
            taken,
        })
    }

    /// Somebody else plays there now.
    pub fn hang_up(&self) {
        self.taken.notify_waiters();
    }

    pub fn heard(&self) -> MutexGuard<'_, Heard> {
        self.heard.lock().unwrap()
    }
}

fn dictionary(items: Vec<(&str, Value)>) -> Result<Vec<u8>> {
    let items: Dictionary = items.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
    let mut out = Vec::new();
    Value::Dictionary(items).to_writer_binary(&mut out)?;
    Ok(out)
}

/// One request from the front of `data`: its first line, its headers and its body.
fn request(data: &mut Vec<u8>) -> Option<(String, String, Vec<u8>)> {
    let end = data.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&data[..end]).into_owned();
    let length = head
        .lines()
        .find_map(|l| l.strip_prefix("Content-Length: "));
    let length: usize = length.and_then(|n| n.parse().ok()).unwrap_or(0);
    if data.len() < end + 4 + length {
        return None;
    }
    let body = data[end + 4..end + 4 + length].to_vec();
    data.drain(..end + 4 + length);
    let (first, rest) = head.split_once("\r\n")?;
    Some((first.to_owned(), rest.to_owned(), body))
}

async fn serve(mut stream: TcpStream, heard: &Arc<Mutex<Heard>>) -> Result<()> {
    let salt = [7; 16];
    let secret = rand::random();
    let mut key = None;
    let mut lines: Option<(Line, Line)> = None;
    let (mut wire, mut ready) = (Vec::new(), Vec::new());
    let mut listening = Vec::new();
    // Held open for as long as the connection, as a speaker does.
    let events = TcpListener::bind(HERE).await?;
    loop {
        let Some((first, head, body)) = request(&mut ready) else {
            let mut buffer = [0; 8192];
            let length = stream.read(&mut buffer).await?;
            if length == 0 {
                return Ok(());
            }
            match &mut lines {
                Some((read, _)) => {
                    wire.extend(&buffer[..length]);
                    ready.extend(read.open(&mut wire)?);
                }
                None => ready.extend(&buffer[..length]),
            }
            continue;
        };
        let words: Vec<&str> = first.split(' ').collect();
        let mut paired = false;
        let answer = match (words[0], words[1]) {
            ("GET", "/info") => dictionary(vec![
                ("initialVolume", (-24.0).into()),
                ("features", 0x1_C340_445F_8A00_u64.into()),
            ])?,
            ("POST", "/pair-setup") => {
                let items = pair::unpack(&body)?;
                match pair::piece(&items, pair::KEY) {
                    // The public key does not depend on ours.
                    None => {
                        let (public, _) = pair::speaker(&salt, secret, &[2]);
                        pair::pack(&[
                            (pair::STATE, &[2]),
                            (pair::SALT, &salt),
                            (pair::KEY, &public),
                        ])
                    }
                    Some(ours) => {
                        let (_, own) = pair::speaker(&salt, secret, ours);
                        let proof = pair::piece(&items, pair::PROOF).context("no proof")?;
                        let answer = pair::answer(ours, proof, &own);
                        key = Some(own);
                        paired = true;
                        pair::pack(&[(pair::STATE, &[4]), (pair::PROOF, &answer)])
                    }
                }
            }
            ("SETUP", _) => {
                let asked = Value::from_reader(std::io::Cursor::new(&body))?;
                let asked = asked.into_dictionary().context("no list")?;
                let streams = asked.get("streams").and_then(Value::as_array);
                match streams.and_then(|all| all.first()?.as_dictionary()) {
                    None => dictionary(vec![("eventPort", events.local_addr()?.port().into())])?,
                    Some(own) => {
                        let shared = own.get("shk").and_then(Value::as_data);
                        let shared: [u8; 32] = shared.context("no key")?.try_into()?;
                        let (sound, marks) =
                            (UdpSocket::bind(HERE).await?, UdpSocket::bind(HERE).await?);
                        let ports: Vec<(&str, Value)> = vec![
                            ("type", 96.into()),
                            ("dataPort", sound.local_addr()?.port().into()),
                            ("controlPort", marks.local_addr()?.port().into()),
                        ];
                        let task = listen(sound, marks, shared, heard.clone());
                        listening.push(Listening(tokio::spawn(task)));
                        let ports = ports.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
                        dictionary(vec![(
                            "streams",
                            Value::Array(vec![Value::Dictionary(ports)]),
                        )])?
                    }
                }
            }
            ("SET_PARAMETER", _) => {
                let kind = head.lines().find_map(|l| l.strip_prefix("Content-Type: "));
                heard
                    .lock()
                    .unwrap()
                    .show(kind.unwrap_or_default(), &body)?;
                Vec::new()
            }
            ("FLUSH", _) => {
                let mut heard = heard.lock().unwrap();
                let now = clock::now();
                heard.packets.retain(|(at, _)| *at <= now);
                (heard.mark, heard.early) = (None, Vec::new());
                Vec::new()
            }
            _ => Vec::new(),
        };
        let count = head
            .lines()
            .find(|l| l.starts_with("CSeq"))
            .unwrap_or("CSeq: 0");
        let length = answer.len();
        let mut out = format!(
            "RTSP/1.0 200 OK\r\n{count}\r\nContent-Type: {PLIST}\r\nContent-Length: {length}\r\n\r\n"
        )
        .into_bytes();
        out.extend(answer);
        if let Some((_, write)) = &mut lines {
            out = write.close(&out)?;
        }
        stream.write_all(&out).await?;
        if let Some(key) = key.as_ref().filter(|_| paired) {
            // What it reads is what we write.
            let line = |way| Line::new(key, "Control-Salt", way);
            lines = Some((
                line("Control-Write-Encryption-Key"),
                line("Control-Read-Encryption-Key"),
            ));
        }
        if words[0] == "TEARDOWN" {
            return Ok(());
        }
    }
}

struct Listening(tokio::task::JoinHandle<Result<()>>);

impl Drop for Listening {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn listen(
    sound: UdpSocket,
    marks: UdpSocket,
    key: [u8; 32],
    heard: Arc<Mutex<Heard>>,
) -> Result<()> {
    let cipher = cipher(&key);
    let (mut packet, mut mark) = ([0; 4096], [0; 512]);
    loop {
        tokio::select! {
            length = sound.recv(&mut packet) => {
                let packet = &packet[..length?];
                let (sealed, tail) = packet[12..].split_last_chunk::<8>().context("short")?;
                let mut nonce = [0; 12];
                nonce[4..].copy_from_slice(tail);
                let sealed = Payload { msg: sealed, aad: &packet[4..12] };
                let open = cipher.decrypt(&nonce.into(), sealed).ok().context("sealed")?;
                let frame = u32::from_be_bytes(packet[4..8].try_into()?);
                heard.lock().unwrap().take(frame, samples(&open));
            }
            length = marks.recv(&mut mark) => {
                let mark = &mark[..length?];
                if mark.len() < 28 || mark[1] != 0xd7 {
                    continue;
                }
                let frame = u32::from_be_bytes(mark[4..8].try_into()?);
                let at = i64::from_be_bytes(mark[8..16].try_into()?);
                let mut heard = heard.lock().unwrap();
                // A speaker adds a quarter of a second.
                heard.mark = Some((frame, at + 250_000_000));
                for (frame, samples) in std::mem::take(&mut heard.early) {
                    heard.take(frame, samples);
                }
            }
        }
    }
}

/// ALAC without compression: the samples begin after 23 bits.
fn samples(packet: &[u8]) -> Vec<i16> {
    let byte = |at: usize| u16::from(packet[at]) << 8 | u16::from(packet[at + 1]);
    let one = |n: usize| {
        let at = 2 + n * 2;
        (byte(at) << 7 | u16::from(packet[at + 2]) >> 1) as i16
    };
    (0..FRAMES * 2).map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Clock, Sender, Song, Speaker};
    use std::time::Duration;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_speaker_hears_what_was_sent_up_to_a_pause() {
        let there = StandIn::start().await.unwrap();
        let clock = Clock::ask(there.clock, &[there.speaker.ip()])
            .await
            .unwrap();
        let speaker = Speaker {
            address: there.speaker,
        };
        let mut sender = Sender::connect(speaker, clock, "Heya").await.unwrap();
        let remote = sender.remote();
        assert!((remote.loudness().await.unwrap() - 0.2).abs() < 0.001);
        remote.volume(0.5).await.unwrap();
        assert_eq!(there.heard().volume, -15.0);
        let song = Song {
            title: "Tide".into(),
            artist: "Sine".into(),
            album: "Waves".into(),
        };
        remote.song(&song).await.unwrap();
        remote.picture("image/jpeg", &[0xff; 9000]).await.unwrap();
        {
            let heard = there.heard();
            assert_eq!(heard.song, song);
            let (kind, bytes) = heard.picture.as_ref().unwrap();
            assert_eq!((kind.as_str(), bytes.len()), ("image/jpeg", 9000));
        }
        let mut next = 0i16;
        let mut packet = || {
            let from = next;
            next = next.wrapping_add(FRAMES as i16);
            let frames = (0..FRAMES as i16).map(move |n| from.wrapping_add(n));
            frames.flat_map(|n| [n, !n]).collect::<Vec<_>>()
        };
        for _ in 0..350 {
            sender.send(&packet()).await.unwrap();
        }
        let left = sender.left();
        assert!(left > Duration::from_millis(1750) && left < Duration::from_millis(2250));
        // The next frame is a minute into the song.
        let minute = Duration::from_secs(60);
        remote.progress(minute, minute * 3).await.unwrap();
        let (at, length) = there.heard().place().unwrap();
        let wanted = 60.0 - sender.left().as_secs_f64();
        assert!((at - wanted).abs() < 0.1, "{at} {wanted}");
        assert!((length - 180.0).abs() < 0.001);
        sender.flush().await.unwrap();
        let heard = there.heard().stretches();
        assert_eq!(heard.len(), 1);
        let frames = heard[0].len() / 2;
        // Not a word more than what was heard when it stopped.
        assert!(frames < 350 * FRAMES - RATE as usize, "{frames}");
        assert!(frames > 300, "{frames}");
        let right = heard[0].chunks(2).enumerate();
        assert!(right.into_iter().all(|(n, s)| s == [n as i16, !(n as i16)]));
        sender.close().await.unwrap();
        let heard = there.heard();
        assert_eq!((heard.connections, heard.open), (1, false));
    }
}
