# Contribute to HeyaShared

This guide is for everybody who wants to change one of these crates. It explains where the crates are used, how to test a change and how to send it.

## How the parts fit together

![Heya Client talks to Heya Server over HTTP and WebSocket, and other apps do so over HTTP. The server keeps its data in PostgreSQL and a data directory, reads your media and asks Heya Metadata, which asks sources such as TMDB and MusicBrainz. The client and the server are built with the crates of HeyaShared.](docs/images/parts.svg)

The server uses all seven crates. The client uses `heya-audio`. Each of them names one fixed revision of this repository, so a change here reaches nobody until they move to it.

## Set up

You need stable Rust with `rustfmt` and Clippy. On Linux, `heya-audio` with its player also needs `libasound2-dev`. The tests of `heya-audio` and `heya-media` need FFmpeg.

1. Fork and clone the repository.
2. Run `cargo test -p heya-names`, with the name of your crate.
3. Run `git config core.hooksPath .githooks`. Git then looks for secrets, private files and sound files before each commit. It needs [Gitleaks 8](https://github.com/gitleaks/gitleaks).

To see your change inside the server or the client, [point it at your copy](README.md#use-a-crate).

## Test

| What you changed | Command |
| --- | --- |
| One crate | `cargo test -p heya-names`, with its name |
| The player | `cargo test -p heya-audio --features device` |
| SMB shares | `scripts/test-share`. It needs Docker. |
| Before you send it | `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` |

- Keep a crate free of databases, settings and user interfaces. Its user brings those.
- Put a heavy dependency behind a feature that is off by default.
- Say in the pull request when an interface changes, and who must follow.
- For `heya-names`, add the name that was read wrong as a test, with an invented title.

## Before you write code

- **A small correction** needs no question. Open a pull request.
- **A new feature, or a change that people see,** needs an [issue](https://github.com/HeyaMedia/HeyaShared/issues) first. Say what you want to do and wait for an answer. That protects you from work that nobody can take.
- **A first task:** Look for an issue that says so, or ask for one in an issue.

## What a good change looks like

- It does one thing, and its description says what is different for a person.
- It has a test that fails without it, when it changes behavior.
- It uses a function or component that exists, before it adds another one.
- It changes the guide that describes the behavior, in the same pull request.
- It holds only invented names, titles, hosts and media. Never add a file from your own library.

Tools that use AI are welcome. You answer for the result: read every line, run it, and be able to explain it.

## Send it

1. Fork the repository and make a branch.
2. Make the change, and run the checks above.
3. Open a pull request against `main`. Name the checks that you ran, and what you did not check.

Pull requests start no workflow on GitHub, so nobody sees a green or red mark. A maintainer runs the tests before the merge.
Your change then has the [MIT license](LICENSE), as all the code here.

## Report a security problem

Open an issue that says only that you found one, without details. A maintainer answers how to send them.

## Be kind

People of every experience write here. Talk about the change, not about the person.
