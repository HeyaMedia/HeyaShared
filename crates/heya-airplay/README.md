# heya-airplay

Sends sound to speakers that take AirPlay 2. It is written from public standards (SRP, HKDF, RTP, PTP and ALAC) and from what a receiver answers.

- **Pairing** without a code, as most speakers in a home allow it. A speaker that asks for a code or a password is refused with an error.
- **Sound** as ALAC, 44.1 kHz, 16 bits, two channels. Each packet is encrypted and kept for four seconds, so that a speaker can ask for a lost one again.
- **Several speakers together**: all of them follow one clock, and `begin` gives them the same start.
- Volume, title, artist, album, picture and position for speakers that show them.

## The clock

A speaker plays each sample at a stated time of a shared clock. That clock (PTP) needs the UDP ports 319 and 320 in the home network. The program `heya-clock` holds them and does nothing else, so a server in a container of its own needs neither. Without it a server has no AirPlay, and everything else works.

| Variable | Default | Meaning |
| --- | --- | --- |
| `HEYA_CLOCK_LISTEN` | `0.0.0.0:3073` | Where servers ask for the time (UDP) |
| `HEYA_CLOCK_ADDRESS` | where servers ask | The address at which speakers see this computer |

## Try it

The example plays a quiet tone with a tick each second. Point it only at speakers of your own.

```sh
cargo run -p heya-airplay --bin heya-clock
cargo run -p heya-airplay --example tone -- 127.0.0.1:3073 192.0.2.10:7000
```

It was tried with two receivers of Shairport Sync 5 that write to a file: no packet lost, and the ticks exactly one second apart. It has not played on a bought speaker yet.

The feature `testing` has a stand-in for a speaker with its clock. It runs on this computer and keeps what it would have played.
