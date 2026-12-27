# heya-audio

The sound of [Heya](https://heya.media), as one Rust crate. The [app](https://github.com/HeyaMedia/HeyaClient) and the [server](https://github.com/HeyaMedia/HeyaServer) share it, so a mix is the same in both.

Without any feature it is the mixing alone: no files, no sound card. It never has a model runtime or a user interface. Whoever uses the crate brings those along.

| Feature | Adds |
| --- | --- |
| `decode` | Reads files and web addresses with [Symphonia](https://github.com/pdeljanov/Symphonia) (MPL 2.0) |
| `device` | The whole player: two decks, their threads and the output of macOS, Windows or Linux. Includes `decode` |
| `he-aac` | HE-AAC with the FDK AAC library of Fraunhofer. **It has [a license of its own](https://android.googlesource.com/platform/external/aac/+/refs/heads/main/NOTICE)** that is not MIT, and it grants no patent rights. Off unless you ask for it |

| Module | What it does |
| --- | --- |
| `beats` | Finds the tempo, the beats and the bars at both ends of a song, to mix the next song in on them |
| `mix` | Decides where the next song begins on the beats of the present one, or says why it cannot |
| `blend` | Volume, bass and tempo of both songs while such a mix runs |
| `ramp` | Lets two songs meet where one gets quiet and the other gets loud, as MixRamp does |
| `callback` | Two decks, all changes of songs, the equalizer and the leveling: fills one buffer after the other |
| `engine` | The player around it |

## Play a song

```sh
cargo run --release --features device --example play -- song.flac next.flac
```

## Beats

`beats` needs the two networks of [Beat This!](https://github.com/CPJKU/beat_this) by JKU Linz, for example the ONNX files of [beat-this-rs](https://github.com/danigb/beat-this-rs). Both are under the MIT license. They are not in this repository. Implement the `Networks` trait with a runtime of your choice.

## Use it

The crate is not on crates.io. Name a fixed revision:

```toml
heya-audio = { git = "https://github.com/HeyaMedia/heya-audio", rev = "…" }
```

It is young, and its interface changes with Heya.

## Checks

```sh
cargo test --features device
cargo clippy --all-targets --features device -- -D warnings
```

Run `git config core.hooksPath .githooks` once. Then Git looks for secrets, private files and sound files before each commit and push. It needs [Gitleaks](https://github.com/gitleaks/gitleaks) 8.

## License

[MIT](LICENSE)
