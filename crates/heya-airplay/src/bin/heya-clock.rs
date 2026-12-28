//! The clock for AirPlay speakers, for a computer in the home network. A Heya
//! server that is not in it asks here.
use std::net::{Ipv4Addr, SocketAddr};

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let set = |name| std::env::var(name).ok().filter(|value| !value.is_empty());
    let ask: SocketAddr = set("HEYA_CLOCK_LISTEN")
        .unwrap_or_else(|| "0.0.0.0:3073".into())
        .parse()?;
    // Where the speakers see this computer. By default where servers ask.
    let address: Option<Ipv4Addr> = set("HEYA_CLOCK_ADDRESS").map(|a| a.parse()).transpose()?;
    eprintln!("clock for speakers on UDP 319 and 320, for servers on {ask}");
    tokio::select! {
        done = heya_airplay::clock::serve(ask, address) => done,
        _ = tokio::signal::ctrl_c() => Ok(()),
    }
}
