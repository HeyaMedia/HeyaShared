//! `tone <clock> <speaker>...`: a quiet tone with a tick each second, on all of
//! these speakers together. After five seconds it stops, waits and goes on.
use heya_airplay::{Clock, FRAMES, RATE, Sender, Song, Speaker};
use std::{net::SocketAddr, time::Duration};

fn frames(from: u32) -> Vec<i16> {
    let mut out = Vec::with_capacity(FRAMES * 2);
    for n in from..from + FRAMES as u32 {
        let time = f64::from(n) / f64::from(RATE);
        // The tick is ten milliseconds long and louder.
        let loud = if n % RATE < RATE / 100 { 0.8 } else { 0.1 };
        let value = (time * 440.0 * std::f64::consts::TAU).sin() * loud;
        out.extend([(value * 32767.0) as i16; 2]);
    }
    out
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let helper: SocketAddr = args.next().expect("the clock's address").parse()?;
    let speakers: Vec<SocketAddr> = args.map(|a| a.parse()).collect::<Result<_, _>>()?;
    let ips: Vec<_> = speakers.iter().map(|s| s.ip()).collect();
    let clock = Clock::ask(helper, &ips).await?;
    let mut senders = Vec::new();
    for address in speakers {
        let sender = Sender::connect(Speaker { address }, clock, "Heya").await?;
        let remote = sender.remote();
        println!("{address} is at {:?}", remote.loudness().await);
        remote.volume(1.0).await?;
        tokio::spawn(async move { println!("{address}: {}", remote.keep(helper).await) });
        println!("{address} is ready");
        senders.push(sender);
    }
    // The speakers need a moment to agree with the clock.
    tokio::time::sleep(Duration::from_secs(3)).await;
    for round in 0..2 {
        let clock = Clock::ask(helper, &ips).await?;
        let start = clock.now() + 200_000_000;
        for sender in &mut senders {
            sender.set_clock(clock);
            let remote = sender.remote();
            remote
                .song(&Song {
                    title: format!("Round {round}"),
                    artist: "The Paper Boats".into(),
                    album: "Evening Tide".into(),
                })
                .await?;
            remote
                .progress(Duration::ZERO, Duration::from_secs(5))
                .await?;
            sender.begin(start);
        }
        for n in 0..5 * RATE / FRAMES as u32 {
            let part = frames(n * FRAMES as u32);
            for sender in &mut senders {
                sender.send(&part).await?;
            }
        }
        tokio::time::sleep(senders[0].left()).await;
        for sender in &mut senders {
            sender.flush().await?;
        }
        println!("round {round} is heard");
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    for sender in senders {
        sender.close().await?;
    }
    Ok(())
}
