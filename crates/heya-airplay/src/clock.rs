//! The clock that speakers follow: the part of IEEE 1588 (PTP) that one
//! master needs. A server asks for it with one small message, which names the
//! speakers. The answer says who the clock is and what time it has.
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::net::UdpSocket;

const EVENT: u16 = 319;
const GENERAL: u16 = 320;
/// A speaker is forgotten when nobody has named it for this long.
const FORGET: Duration = Duration::from_secs(30);
const MOST: usize = 32;
const ASK: &[u8; 8] = b"heyaclk1";
const TICK: Duration = Duration::from_millis(125);

/// Nanoseconds since 1970 by the clock of this computer.
pub fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |at| at.as_nanos() as i64)
}

/// A clock that speakers follow.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    pub identity: [u8; 8],
    /// Where the speakers find it.
    pub address: IpAddr,
    /// What to add to the time of this computer.
    pub ahead: i64,
}

impl Clock {
    pub fn now(&self) -> i64 {
        now() + self.ahead
    }

    /// Ask the clock at `helper` to serve these speakers. Ask again every ten
    /// seconds for as long as they play.
    pub async fn ask(helper: SocketAddr, speakers: &[IpAddr]) -> Result<Self> {
        let mut ask = ASK.to_vec();
        for speaker in speakers.iter().take(MOST) {
            if let IpAddr::V4(ip) = speaker.to_canonical() {
                ask.extend(ip.octets());
            }
        }
        let any = if helper.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        };
        let socket = UdpSocket::bind(any).await?;
        socket.connect(helper).await?;
        let mut best: Option<(i64, Self)> = None;
        // The quickest of a few answers tells the time best.
        for _ in 0..5 {
            let sent = now();
            socket.send(&ask).await?;
            let mut answer = [0; 64];
            let wait = tokio::time::timeout(Duration::from_millis(400), socket.recv(&mut answer));
            let Ok(Ok(28)) = wait.await else { continue };
            let back = now();
            if &answer[..8] != ASK {
                continue;
            }
            let time = i64::from_be_bytes(answer[16..24].try_into()?);
            let own = Ipv4Addr::from(<[u8; 4]>::try_from(&answer[24..28])?);
            let clock = Self {
                identity: answer[8..16].try_into()?,
                address: if own.is_unspecified() {
                    helper.ip()
                } else {
                    own.into()
                },
                ahead: time - (sent + (back - sent) / 2),
            };
            if best.is_none_or(|(took, _)| back - sent < took) {
                best = Some((back - sent, clock));
            }
        }
        let (_, clock) = best.context("the clock for speakers does not answer")?;
        Ok(clock)
    }
}

/// One header of 34 bytes. `0x1` in the first half byte says 802.1AS.
fn head(kind: u8, length: u16, flags: u16, identity: &[u8; 8], sequence: u16) -> Vec<u8> {
    let (control, interval) = match kind {
        0 => (0, -3i8),
        8 => (2, -3),
        9 => (3, 0),
        _ => (5, 0),
    };
    let mut out = vec![0x10 | kind, 2];
    out.extend(length.to_be_bytes());
    out.extend([0, 0]);
    out.extend(flags.to_be_bytes());
    out.extend([0; 12]);
    out.extend(identity);
    out.extend(0x8005u16.to_be_bytes());
    out.extend(sequence.to_be_bytes());
    out.extend([control, interval as u8]);
    out
}

/// Seconds in 48 bits, then nanoseconds.
fn stamp(out: &mut Vec<u8>, at: i64) {
    let (seconds, rest) = (at / 1_000_000_000, at % 1_000_000_000);
    out.extend(&(seconds as u64).to_be_bytes()[2..]);
    out.extend((rest as u32).to_be_bytes());
}

fn announce(identity: &[u8; 8], sequence: u16) -> Vec<u8> {
    let mut out = head(11, 64, 0x0008, identity, sequence);
    stamp(&mut out, 0);
    out.extend(37u16.to_be_bytes());
    // Before the priority that speakers give themselves, 248.
    out.extend([0, 128, 248, 0xfe]);
    out.extend(0x436au16.to_be_bytes());
    out.push(248);
    out.extend(identity);
    out.extend([0, 0, 0xa0]);
    out
}

fn sync(identity: &[u8; 8], sequence: u16) -> Vec<u8> {
    let mut out = head(0, 44, 0x0208, identity, sequence);
    out.extend([0; 10]);
    out
}

/// When the sync before it left, and that the clock runs evenly (802.1AS).
fn follow_up(identity: &[u8; 8], sequence: u16, at: i64) -> Vec<u8> {
    let mut out = head(8, 76, 0x0008, identity, sequence);
    stamp(&mut out, at);
    out.extend([0, 3, 0, 28, 0x00, 0x80, 0xc2, 0, 0, 1]);
    out.extend([0; 22]);
    out
}

/// The answer to a speaker that measures the way to us.
fn delay_answer(identity: &[u8; 8], request: &[u8], at: i64) -> Option<Vec<u8>> {
    if request.len() < 44 || request[0] & 0xf != 1 {
        return None;
    }
    let sequence = u16::from_be_bytes([request[30], request[31]]);
    let mut out = head(9, 54, 0x0008, identity, sequence);
    stamp(&mut out, at);
    out.extend(&request[20..30]);
    Some(out)
}

/// The speakers to serve, and when each was named last.
#[derive(Default)]
pub(crate) struct Speakers(Mutex<HashMap<Ipv4Addr, Instant>>);

impl Speakers {
    fn name(&self, list: &[u8]) {
        let mut all = self.0.lock().unwrap();
        for ip in list.as_chunks::<4>().0 {
            let ip = Ipv4Addr::from(*ip);
            // Only at home: nobody gets packets from us that did not ask.
            let home = ip.is_private() || ip.is_link_local();
            if home && (all.len() < MOST || all.contains_key(&ip)) {
                all.insert(ip, Instant::now());
            }
        }
    }

    fn now(&self) -> Vec<Ipv4Addr> {
        let mut all = self.0.lock().unwrap();
        all.retain(|_, at| at.elapsed() < FORGET);
        all.keys().copied().collect()
    }

    fn has(&self, ip: IpAddr) -> bool {
        let all = self.0.lock().unwrap();
        matches!(ip.to_canonical(), IpAddr::V4(ip) if all.contains_key(&ip))
    }
}

/// Be the clock until something fails. `ask` is where servers ask for it, and
/// `address` where speakers see this computer, when that is not the same.
pub async fn serve(ask: SocketAddr, address: Option<Ipv4Addr>) -> Result<()> {
    let own = |port| SocketAddr::from((Ipv4Addr::UNSPECIFIED, port));
    let event = UdpSocket::bind(own(EVENT)).await.context("UDP port 319")?;
    let general = UdpSocket::bind(own(GENERAL))
        .await
        .context("UDP port 320")?;
    let asked = UdpSocket::bind(ask).await.context("the port for servers")?;
    ensure!(
        asked.local_addr()?.port() != EVENT,
        "319 is for the speakers"
    );
    let mut identity: [u8; 8] = rand::random();
    // Made by us, and for one receiver, as in a MAC address.
    identity[0] = identity[0] & 0xfc | 2;
    identity[3..5].copy_from_slice(&[0xff, 0xfe]);
    let speakers = Arc::new(Speakers::default());
    tokio::try_join!(
        beat(&event, &general, &identity, &speakers),
        measure(&event, &general, &identity, &speakers),
        // Speakers may also speak here. Nothing of it matters to a master.
        async {
            let mut buffer = [0; 512];
            loop {
                let _ = general.recv_from(&mut buffer).await;
            }
            #[allow(unreachable_code)]
            Ok(())
        },
        answer(&asked, &identity, &speakers, address),
    )?;
    Ok(())
}

async fn beat(
    event: &UdpSocket,
    general: &UdpSocket,
    identity: &[u8; 8],
    speakers: &Speakers,
) -> Result<()> {
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut count = 0u32;
    loop {
        tick.tick().await;
        for ip in speakers.now() {
            // A speaker that has gone must not end the clock for others.
            if count.is_multiple_of(8) {
                let hello = announce(identity, (count / 8) as u16);
                let _ = general.send_to(&hello, (ip, GENERAL)).await;
            }
            let sent = event
                .send_to(&sync(identity, count as u16), (ip, EVENT))
                .await;
            let at = now();
            if sent.is_ok() {
                let follow = follow_up(identity, count as u16, at);
                let _ = general.send_to(&follow, (ip, GENERAL)).await;
            }
        }
        count = count.wrapping_add(1);
    }
}

async fn measure(
    event: &UdpSocket,
    general: &UdpSocket,
    identity: &[u8; 8],
    speakers: &Speakers,
) -> Result<()> {
    let mut buffer = [0; 512];
    loop {
        let Ok((length, from)) = event.recv_from(&mut buffer).await else {
            continue;
        };
        let at = now();
        if speakers.has(from.ip())
            && let Some(answer) = delay_answer(identity, &buffer[..length], at)
        {
            let _ = general.send_to(&answer, (from.ip(), GENERAL)).await;
        }
    }
}

pub(crate) async fn answer(
    asked: &UdpSocket,
    identity: &[u8; 8],
    speakers: &Speakers,
    address: Option<Ipv4Addr>,
) -> Result<()> {
    let mut buffer = [0; 512];
    loop {
        let Ok((length, from)) = asked.recv_from(&mut buffer).await else {
            continue;
        };
        let Some(list) = buffer[..length].strip_prefix(ASK) else {
            continue;
        };
        speakers.name(list);
        let mut out = ASK.to_vec();
        out.extend(identity);
        out.extend(now().to_be_bytes());
        out.extend(address.unwrap_or(Ipv4Addr::UNSPECIFIED).octets());
        let _ = asked.send_to(&out, from).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_have_the_length_that_they_state() {
        let id = [2, 0, 0, 0xff, 0xfe, 1, 2, 3];
        let at = 1_798_000_000_123_456_789;
        let mut request = head(1, 44, 0, &[9; 8], 7);
        request.extend([0; 10]);
        let answer = delay_answer(&id, &request, at).unwrap();
        for message in [
            announce(&id, 1),
            sync(&id, 2),
            follow_up(&id, 2, at),
            answer.clone(),
        ] {
            let stated = u16::from_be_bytes([message[2], message[3]]);
            assert_eq!(message.len(), stated as usize, "{}", message[0] & 0xf);
        }
        // It goes back to the one that asked, with its number.
        assert_eq!(answer[30..32], [0, 7]);
        assert_eq!(answer[44..52], [9; 8]);
        assert_eq!(answer[40..44], 123_456_789u32.to_be_bytes());
        assert!(delay_answer(&id, &sync(&id, 1), at).is_none());
    }

    #[test]
    fn only_speakers_at_home_are_served() {
        let speakers = Speakers::default();
        speakers.name(&[192, 168, 1, 9, 8, 8, 8, 8, 1]);
        assert_eq!(speakers.now(), [Ipv4Addr::new(192, 168, 1, 9)]);
        assert!(!speakers.has("8.8.8.8".parse().unwrap()));
    }
}
