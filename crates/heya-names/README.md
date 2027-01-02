# heya-names

Read the title, year, episode numbers, picture, sound, languages and release group from a name. The caller supplies the text and any catalogue information. The crate opens no files and needs no network or database.

```rust
use heya_names::{Kind, Source, read};

let release = read("The.Quiet.Harbour.2021.1080p.WEB-DL-QUAY", Kind::Film);
assert_eq!(release.title, "The Quiet Harbour");
assert_eq!(release.year, Some(2021));
assert_eq!(release.source, Some(Source::Web));
```

Choose `Kind::Film`, `Kind::Series` or `Kind::Anime` to tell `read` how to interpret the numbers. `Release` keeps season and episode numbers separate from absolute numbers and air dates. Missing details stay empty.

For music, pass the possible artist names and album titles to `album(name, artists, titles)`. The returned `Album` describes what matched, what the name says about the audio and which words remain unexplained.

Use `fold` or `loose` to compare titles and `languages_beside` to look for languages outside a known title. For a known series, `place::means` checks title aliases and `place::place` matches a release against a slice of `Episode` values. Check `Placed::doubt` before acting on the returned indices. A missing match returns `None`.

For files already in a library, use `library::identify(kind, path, sidecars, probe, song)`. `library::Kind` distinguishes movies, TV, anime, music, books and audiobooks. Supply the path and any decoded hints you have. The result pairs an optional `library::Entry` with an optional explanation. For episodes alone, `library::episode(path, anime)` also returns numbers that `identify` leaves out because they are not clear. `Entry::from_start` marks a number that can count from the start of the season or of the series. Compare it with the known episodes before you use it. Keep `library::REVISION` with your results: when it is higher, try the names again that gave nothing. `library::season` tells which season a folder holds, such as `S01`, `Season 1` or `2. Staffel`. In such a folder a file can be only its number, such as `E06.mkv`, and the folder above names the series. `library::edition` reads movie edition labels and `library::credit::pieces` splits artist credits while preserving their separators.

Run `cargo test -p heya-names` from the workspace. The tests use invented release names.
