# heya-match

Programs that organise music can use `match_folder` to identify an album, its edition and the recording of each song.
The caller supplies all the data. The crate reads no files and makes no requests.

## Contract

Call `match_folder(&folder, &candidates)` once per album.
Use a distinct catalog ID for each record, edition and recording.
The catalog ID can identify a shop record without a MusicBrainz ID.

| Input | What to supply |
| --- | --- |
| `Folder` | Album title, album artist, year, folder name, album IDs and files in the order you want the answers |
| `File` | Song title, artists, album artist, disc and track numbers, duration in milliseconds, IDs and tags |
| `Tags` | Album title, barcode, catalog number, label, release country, date and medium from one file |
| `Candidate` | A release group or a single release, with its title, credits, year, type and editions |
| `Edition` | A release ID, title, release details and the tracks in order |
| `Track` | A recording ID if known, title, aliases, duration, disc, position, version note and provider IDs |
| `Recording` | A current match, a lookup result or another version, with credits, album titles and notes |
| `Fingerprint` | A recording, its score and its release groups, if the caller compared audio |

Use `is_group` for a release group. For a single release, give its own edition the same ID as the candidate.
Set `Track::store` for a shop track. This distinguishes a shop copy when a list also contains the catalog track.
Set `pending` when the caller still needs to fetch a candidate or list.

Use `Ids` for provider IDs. The keys `apple` and `deezer` refer to the object that holds them.
On a folder, `musicbrainz` names a release group and `musicbrainz_release` names an edition.
On a file, `musicbrainz` names a recording. Album tags use `musicbrainz_releasegroup`, `musicbrainz_release`, `apple_album` and `deezer_album`.
Use `File::isrc` for the International Standard Recording Code (ISRC). Use the key `isrc` on tracks and recordings.

### Data that arrives in stages

Use `heya_match::rules` when a lookup returns titles before the caller can read the track lists.
Pass `TitleEvidence::Provisional` to `title_pick` to identify a unique title, year and credit at this stage.
This option permits a pick when lengths and lists are missing or a record is pending.
The caller must still check the record before it accepts the match.
The default `match_folder` behavior keeps those cases in review.

Use `Coverage` to compare each list as it arrives.
A release group can cover all the files across several editions.
Only the songs on one edition count toward a win by track list.

## Defaults

Use `None` for an unknown duration or position. Positions start at one.
An absent disc number means disc one when the rules compare positions.
The folder name can supply a missing album title. Include the parent name when the folder names a disc.
A folder can contain only part of an album. Supply the files you have and the complete catalog lists.

## Failure modes

The result gives the rule version, album answer, edition choice and one answer per file in input order.
Each answer has an outcome and reason codes. The first code identifies the decision.
Use `heya_match::ALL_REASONS` to test that your program has an explanation for every reason code.
The list contains each code once in alphabetical order. Edition fit values are separate.
The edition reports its fit, the number of matching files and whether the two leading editions tied.

| Example | Outcome |
| --- | --- |
| Only one shop release has the song in a partial album | `Match(id)` with `album_tracks` |
| Two releases fit all the files equally well | `Review` with `album_not_unique` |
| No file has a duration and the album has no track list | `Review` with `missing_lengths_and_list` |
| A record is pending | `Review` with `incomplete_list`. Supply the record and try again. |
| No candidate fits the album name or credit | `Nothing` with `no_candidate_fits` |

An album match does not require every song to match. An edition can remain `unjudged` if its tracks have no durations.
Since rule version 2, an album ID or barcode needs at least one song with a matching title or ISRC and a compatible duration.
If more than half the files clearly disagree, the album goes to review. A file without a duration casts no vote.
Only songs on the tagged edition can support its release ID. A choice made by hand stays in place.
A missing list or missing durations leave an existing match in place and send a new one to review.
For a barcode lookup, each file must still have its own song on the release.
Call `rules::supports_identifier` to check a single track list as it arrives.

## Source

The [folder cases](tests/folder.rs) show how to supply records and check the answers.
The [version rules](src/versions.rs) define the words and duration limits.
Run `cargo test -p heya-match` from the workspace root.
