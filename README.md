# HeyaShared

The Rust crates that the parts of [Heya](https://heya.media) share, such as the [app](https://github.com/HeyaMedia/HeyaClient) and the [server](https://github.com/HeyaMedia/HeyaServer). What two of them need is written once, here.

| Crate | What it does |
| --- | --- |
| [`heya-airplay`](crates/heya-airplay/README.md) | Sends sound to AirPlay 2 speakers, with an exact clock |
| [`heya-audio`](crates/heya-audio/README.md) | Beats, mixing, equalizer, loudness and a whole player |
| [`heya-files`](crates/heya-files/README.md) | Folders with media files, on this computer or in an SMB share |
| [`heya-keys`](crates/heya-keys/README.md) | Seals saved passwords and tokens with a key in a private file |
| [`heya-match`](crates/heya-match/README.md) | Matches a folder of songs to an album, edition and recordings |
| [`heya-media`](crates/heya-media/README.md) | What media files, their tags and the files beside them say |
| [`heya-names`](crates/heya-names/README.md) | Reads release names and matches episodes against a catalogue |
| [`heya-scan`](crates/heya-scan/README.md) | Rules for a scan: the same file, the same folder, and too much gone at once |
| [`heya-watch`](crates/heya-watch/README.md) | Which files changed below some folders, once it is quiet |

## Use a crate

The crates are not on crates.io. Name a fixed revision, and only the features that you need. Cargo builds only the crate that you name:

```toml
heya-audio = { git = "https://github.com/HeyaMedia/HeyaShared", rev = "…" }
```

They are young, and their interfaces change with Heya.

To change a crate and its user together, point the user at your copy. Do not commit these lines:

```toml
[patch."https://github.com/HeyaMedia/HeyaShared"]
heya-audio = { path = "../shared/crates/heya-audio" }
```

Push here first. Then move the revision in the repositories that use the crate.

## Add a crate

Put it in `crates/`, with a README of its own and a line in the table above. Keep heavy dependencies behind features that are off by default. This repository is public: no private names, addresses or titles, also not in tests.

## Checks

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

`heya-audio` needs `-p heya-audio --features device` for all of its tests.

Run `git config core.hooksPath .githooks` once. Then Git looks for secrets, private files and sound files before each commit and push. It needs [Gitleaks](https://github.com/gitleaks/gitleaks) 8.

## Help

[Contribute](CONTRIBUTING.md) explains how to test a change and send it. Report problems in the [issues of Heya](https://github.com/HeyaMedia/Heya/issues), and ask in the [discussions](https://github.com/HeyaMedia/Heya/discussions).

## License

[MIT](LICENSE). `vendor/smb2` is a changed copy of [smb2](https://github.com/vdavid/smb2) under its own MIT or Apache 2.0 license.
