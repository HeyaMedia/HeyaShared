# heya-audio

The sound of [Heya](https://heya.media), as one Rust crate. The [app](https://github.com/HeyaMedia/HeyaClient) and the [server](https://github.com/HeyaMedia/HeyaServer) share it, so a mix is the same in both.

It has no sound card, no model runtime and no user interface. Whoever uses the crate brings those along.

| Module | What it does |
| --- | --- |
| `beats` | Finds the tempo, the beats and the bars at both ends of a song, to mix the next song in on them |
| `mix` | Decides where the next song begins on the beats of the present one, or says why it cannot |
| `blend` | Volume, bass and tempo of both songs while such a mix runs |
| `change` | How one song follows another, and why, as plain values |

More of the app's audio engine will move here: the mixer, the equalizer and the leveling of loudness.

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
cargo test
cargo clippy --all-targets
```

Run `git config core.hooksPath .githooks` once. Then Git looks for secrets, private files and sound files before each commit and push. It needs [Gitleaks](https://github.com/gitleaks/gitleaks) 8.

## License

[MIT](LICENSE)
