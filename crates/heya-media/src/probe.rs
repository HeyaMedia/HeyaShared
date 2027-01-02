//! What FFmpeg and the tags say about a media file.
use std::{future::Future, path::Path, process::Stdio, time::Duration};

use anyhow::{Context, Result};
use serde_json::{Value, json};
use tokio::{io::AsyncReadExt, process::Command};

pub use music::{LimitedFile, MAX_LYRICS, embedded_lyrics};
mod music;

use heya_files::{File, MediaInput};

/// The containers that FFmpeg may open.
pub const FORMATS: &str =
    "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi,asf,mpegts,mpeg,ogg,mp3,flac,wav,aac,aiff";
const BASE_TAGS: &str = "title,artist,album_artist,album,date,disc,track,musicbrainz_artistid,musicbrainz_albumartistid,musicbrainz_albumid,musicbrainz_releasegroupid,musicbrainz_trackid";
const BOOK_TAGS: &str = "author,narrator,publisher,edition,isbn,isbn10,isbn13,asin,openlibrary,openlibrary_work,language,description,synopsis,";
const STREAM_FIELDS: &str = "index,codec_type,codec_name,codec_tag_string,profile,level,width,height,field_order,sample_aspect_ratio,display_aspect_ratio,pix_fmt,color_range,color_space,color_transfer,color_primaries,bits_per_raw_sample,bits_per_sample,channels,channel_layout,sample_rate,sample_fmt,avg_frame_rate,r_frame_rate,bit_rate,duration";
const FIELDS: &str = concat!(
    "format=format_name,format_long_name,duration,start_time,bit_rate:",
    "chapter=id,start_time,end_time:chapter_tags=title:",
    "stream_side_data=side_data_type,rotation,dv_profile,dv_level:",
    "stream_disposition=default,forced,attached_pic"
);

fn fields(audio: bool) -> String {
    let (extra, gapless_tag, padding_field) = if audio {
        (music::EXTRA, "iTunSMPB,", ",initial_padding")
    } else {
        ("", "", "")
    };
    let books = if audio { BOOK_TAGS } else { "" };
    format!(
        "{FIELDS}:stream={STREAM_FIELDS}{padding_field}:format_tags={books}{gapless_tag}{extra}{BASE_TAGS}:stream_tags=language,{gapless_tag}{extra}{BASE_TAGS}"
    )
}

/// How programs such as FFmpeg are started. A server gives way to people here.
pub trait Tools: Sync {
    fn command(&self, program: &str) -> Command {
        Command::new(program)
    }

    /// Wait until a program may run that takes `limit` at the most. What comes
    /// back is held until it ends.
    fn turn(&self, limit: Duration) -> impl Future<Output: Send> + Send {
        let _ = limit;
        async {}
    }

    /// Run the inspection with a time limit. A caller that pauses children can
    /// count only running time. `work` owns the wait and returns on the same
    /// poll that reaps the child. Never keep its process ID after that poll.
    fn supervise<F: Future + Send>(
        &self,
        _pid: Option<u32>,
        budget: Duration,
        work: F,
    ) -> impl Future<Output = Result<F::Output, tokio::time::error::Elapsed>> + Send {
        tokio::time::timeout(budget, work)
    }
}

/// Start each program at once.
pub struct AtOnce;

impl Tools for AtOnce {}

/// The time for a short look at a file.
pub const SHORT: Duration = Duration::from_secs(15);

/// What a program writes, up to `limit` bytes. `None` when it fails or writes
/// more.
pub async fn output(
    tools: &impl Tools,
    mut command: Command,
    limit: u64,
    budget: Duration,
) -> Result<Option<Vec<u8>>> {
    let _turn = tools.turn(budget).await;
    let mut child = command
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .context("start media inspector")?;
    let mut stdout = child
        .stdout
        .take()
        .context("missing inspector output")?
        .take(limit + 1);
    let inspect = tools.supervise(child.id(), unwatched(budget), async {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).await?;
        if bytes.len() as u64 > limit {
            return Ok(None);
        }
        let status = child.wait().await?;
        // So ends what stands in front of a program that it cannot start. That
        // says nothing about the file.
        anyhow::ensure!(
            !matches!(status.code(), Some(126 | 127)),
            "start media inspector"
        );
        Ok(status.success().then_some(bytes))
    });
    inspect.await.context("media inspection timed out")?
}

/// FFmpeg was told to stop, as a restart or shutdown does. Nothing is wrong
/// with the source.
#[derive(Debug)]
pub struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("media tool was stopped")
    }
}

impl std::error::Error for Stopped {}

/// The program ran to its end and could not do its work. These are the last
/// lines that it wrote.
#[derive(Debug)]
pub struct Refused(String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// Where a standstill watch guards the reading, the tool has no limit of its own.
fn unwatched(budget: Duration) -> Duration {
    if heya_files::standstill::watched() {
        Duration::from_secs(7 * 24 * 3600)
    } else {
        budget
    }
}

/// Like [`output`], for work whose failure has to be explained.
/// The error carries the last lines FFmpeg wrote, which can name the source.
pub async fn output_or_reason(
    tools: &impl Tools,
    mut command: Command,
    limit: u64,
    budget: Duration,
) -> Result<Vec<u8>> {
    let _turn = tools.turn(budget).await;
    let mut child = command
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("start media tool")?;
    let mut stdout = child
        .stdout
        .take()
        .context("missing media output")?
        .take(limit + 1);
    let mut stderr = child.stderr.take().context("missing media log")?;
    let budget = unwatched(budget);
    let inspect = tools.supervise(child.id(), budget, async {
        let mut bytes = Vec::new();
        let mut log = Vec::new();
        let output = async {
            stdout.read_to_end(&mut bytes).await?;
            anyhow::ensure!(bytes.len() as u64 <= limit, "media output is too large");
            Ok(())
        };
        let errors = async {
            let mut part = [0; 1024];
            loop {
                let n = stderr.read(&mut part).await?;
                if n == 0 {
                    return Ok(());
                }
                log.extend_from_slice(&part[..n]);
                log.drain(..log.len().saturating_sub(2048));
            }
        };
        tokio::try_join!(output, errors)?;
        let status = child.wait().await?;
        if !status.success() {
            // After a signal FFmpeg exits with 255, or with no code, and
            // reports no error.
            if log.is_empty() && matches!(status.code(), None | Some(255)) {
                return Err(Stopped.into());
            }
            let log = String::from_utf8_lossy(&log);
            let mut lines: Vec<_> = log.lines().rev().take(3).collect();
            lines.reverse();
            let why = format!("media tool {status}: {}", lines.join(" | "));
            // The system ended it, or there is no such program.
            if matches!(status.code(), None | Some(126 | 127)) {
                anyhow::bail!(why);
            }
            return Err(Refused(why).into());
        }
        Ok(bytes)
    });
    inspect
        .await
        .with_context(|| format!("media tool timed out after {} s", budget.as_secs()))?
}

/// Decode a short sample of the first real video and audio streams. Cover
/// images are not video. This does not certify the rest of the file.
pub async fn verify(tools: &impl Tools, input: &MediaInput) -> Result<bool> {
    let mut command = tools.command("ffmpeg");
    command
        .args([
            "-nostdin",
            "-v",
            "error",
            "-xerror",
            "-abort_on",
            "empty_output",
            "-protocol_whitelist",
            input.protocols(),
            "-format_whitelist",
            FORMATS,
            "-threads",
            "2",
            "-i",
        ])
        .arg(input)
        .args([
            "-map", "0:V:0?", "-map", "0:a:0?", "-t", "0.25", "-f", "null", "-",
        ]);
    let decoded = output(tools, command, 1024, SHORT).await;
    input.reached()?;
    Ok(decoded.context("run ffmpeg from PATH")?.is_some())
}

/// Whether a file of this name can hold its video in many blocks, as MP4 does.
fn blocks(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        ["mp4", "m4v", "mov", "m4a", "m4b"]
            .iter()
            .any(|known| e.eq_ignore_ascii_case(known))
    })
}

/// FFprobe goes to every block of an MP4, which can be more than a thousand.
/// Over a network that takes longer than `budget`. The second question stops at
/// the index. It comes second because it can miss the length of a file that has
/// no index for the whole.
async fn patient(
    tools: &impl Tools,
    ask: impl Fn(bool) -> Command,
    blocks: bool,
    budget: Duration,
) -> Result<Option<Vec<u8>>> {
    match output(tools, ask(false), 4 << 20, budget).await {
        Err(why) if blocks && why.is::<tokio::time::error::Elapsed>() => {
            output(tools, ask(true), 4 << 20, budget).await
        }
        other => other,
    }
}

/// Why a file cannot be read, by what FFprobe wrote about it.
fn fault(said: &str) -> &'static str {
    let cut = [
        "moov atom not found",
        "File ended prematurely",
        "EBML header",
    ];
    match cut.iter().any(|sign| said.contains(sign)) {
        true => "incomplete_media",
        false => "invalid_media",
    }
}

/// Streams, chapters and tags, or an `error`. The names are those of FFprobe.
/// The errors are `empty_file`, `incomplete_media`, `invalid_media` and
/// `no_media_stream`. A program that is missing or was stopped says nothing
/// about the file, so that is an `Err`.
pub async fn read(tools: &impl Tools, file: &File) -> Result<Value> {
    if file.size() < 16 {
        let error = match file.size() {
            0 => "empty_file",
            _ => "invalid_media",
        };
        return Ok(json!({"error":error}));
    }
    let audio = file
        .target()
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| crate::files::audio_extension(&ext.to_ascii_lowercase()));
    let input = file.input().await?;
    let ask = |quick: bool| {
        let mut command = tools.command("ffprobe");
        command.args(["-v", "error", "-protocol_whitelist", input.protocols()]);
        if quick {
            command.args(["-fflags", "+ignidx"]);
        }
        command
            .args(["-format_whitelist", FORMATS, "-show_entries"])
            .arg(fields(audio))
            .args(["-of", "json", "-i"])
            .arg(&input);
        command
    };
    // A missing program is `NotFound` too. Keep it apart from a missing file,
    // which reads as a source that changed.
    let output = patient(tools, ask, blocks(file.target()), SHORT).await;
    input.reached()?;
    let missing = |error| anyhow::anyhow!("run ffprobe from PATH: {error}");
    let output = match output.map_err(missing)? {
        Some(output) => output,
        // Ask once more before the file is called broken, now for the reason.
        None => {
            let again = output_or_reason(tools, ask(false), 4 << 20, SHORT).await;
            input.reached()?;
            match again {
                Ok(output) => output,
                Err(why) => match why.downcast_ref::<Refused>() {
                    Some(refused) => return Ok(json!({"error":fault(&refused.0)})),
                    None => return Err(missing(why)),
                },
            }
        }
    };
    let Ok::<Value, _>(mut value) = serde_json::from_slice(&output) else {
        return Ok(json!({"error":"invalid_media"}));
    };
    if !value["streams"].as_array().is_some_and(|streams| {
        streams.iter().any(|s| {
            s["codec_type"] == "audio"
                || (s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1)
        })
    }) {
        return Ok(json!({"error":"no_media_stream"}));
    }
    if let Some(fields) = value.as_object_mut() {
        fields.retain(|name, _| matches!(name.as_str(), "format" | "streams" | "chapters"));
    }
    if audio {
        // Keep only edition-level fields before music normalization drops unfamiliar tags.
        let mut book = serde_json::Map::new();
        if let Some(tags) = value["format"]["tags"].as_object() {
            for (name, value) in tags {
                let key = name.to_ascii_lowercase();
                if BOOK_TAGS
                    .split_terminator(',')
                    .any(|allowed| allowed == key)
                    && let Some(text) = value
                        .as_str()
                        .filter(|s| !s.trim().is_empty() && !s.contains('\0'))
                {
                    if matches!(key.as_str(), "synopsis" | "description") {
                        if text.len() <= 16_384
                            && (key == "description" || !book.contains_key("description"))
                        {
                            book.insert("description".into(), json!(text));
                        }
                    } else if text.len() <= 256 {
                        book.insert(key, json!(text));
                    }
                }
            }
        }
        if !book.is_empty() {
            value["book"] = Value::Object(book);
        }
        music::inspect(file, &mut value).await;
    }
    Ok(value)
}

/// The codec tags that mark Dolby Vision, also in a file that carries none of
/// its data. A query names them with this.
#[macro_export]
macro_rules! dolby_vision_tags {
    () => {
        "('dvh1','dvhe','dva1','dvav')"
    };
}
pub fn dolby_vision_tag(tag: &str) -> bool {
    matches!(tag, "dvh1" | "dvhe" | "dva1" | "dvav")
}

/// The Dolby Vision profile of a video stream, or None for any other picture.
/// A stream that only its codec tag marks has profile 0.
pub fn dolby_vision(stream: &Value) -> Option<u64> {
    stream["side_data_list"]
        .as_array()
        .and_then(|list| list.iter().find_map(|side| side["dv_profile"].as_u64()))
        .or_else(|| stream["dv_profile"].as_u64())
        .or_else(|| {
            stream["codec_tag_string"]
                .as_str()
                .is_some_and(dolby_vision_tag)
                .then_some(0)
        })
}

#[cfg(test)]
mod dolby_vision_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn data_or_a_codec_tag_marks_dolby_vision() {
        let data = json!({"side_data_list": [{"dv_profile": 8}]});
        assert_eq!(dolby_vision(&data), Some(8));
        assert_eq!(dolby_vision(&json!({"dv_profile": 5})), Some(5));
        for tag in ["dvh1", "dvhe", "dva1", "dvav"] {
            assert_eq!(dolby_vision(&json!({"codec_tag_string": tag})), Some(0));
            assert!(dolby_vision_tags!().contains(&format!("'{tag}'")));
        }
        assert_eq!(dolby_vision(&json!({"codec_tag_string": "hvc1"})), None);
    }
}

#[cfg(all(test, unix))]
mod run_tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = AtOnce.command("sh");
        command.args(["-c", script]);
        command
    }

    #[tokio::test]
    async fn a_file_of_many_blocks_is_asked_again_without_them() {
        let ask = |quick| shell(if quick { "printf quick" } else { "sleep 20" });
        let budget = Duration::from_millis(200);
        let read = patient(&AtOnce, ask, true, budget).await.unwrap();
        assert_eq!(read.unwrap(), b"quick");
        assert!(patient(&AtOnce, ask, false, budget).await.is_err());
        assert!(blocks(Path::new("a/One.MP4")) && !blocks(Path::new("a/One.mkv")));
    }

    #[tokio::test]
    async fn a_program_has_a_limit_for_its_output_and_its_time() {
        let run = |script, limit, budget| output(&AtOnce, shell(script), limit, budget);
        assert_eq!(
            run("printf hello", 5, SHORT).await.unwrap().unwrap(),
            b"hello"
        );
        assert!(run("printf hello", 4, SHORT).await.unwrap().is_none());
        assert!(run("exit 1", 4, SHORT).await.unwrap().is_none());
        let missing = crate::low::command("heya-has-no-such-program");
        assert!(output(&AtOnce, missing, 4, SHORT).await.is_err());
        let soon = Duration::from_millis(100);
        assert!(run("exec sleep 20", 4, soon).await.is_err());
    }

    #[tokio::test]
    async fn a_failure_says_why() {
        let run = |script| output_or_reason(&AtOnce, shell(script), 5, SHORT);
        assert_eq!(run("printf hello").await.unwrap(), b"hello");
        let error = run("echo no such codec >&2; exit 1").await.unwrap_err();
        assert!(error.to_string().contains("no such codec"));
        assert!(run("exit 255").await.unwrap_err().is::<Stopped>());
        assert!(run("exit 1").await.unwrap_err().is::<Refused>());
        for not_the_file in ["echo lost >&2; exit 127", "echo lost >&2; kill -9 $$"] {
            let error = run(not_the_file).await.unwrap_err();
            assert!(!error.is::<Refused>(), "{not_the_file}");
        }
    }

    /// Starts a shell instead of FFprobe. It writes down each time.
    struct Instead(&'static str, std::path::PathBuf);

    impl Tools for Instead {
        fn command(&self, _: &str) -> Command {
            shell(&format!(
                "echo >> '{}'; n=$(wc -l < '{}'); {}",
                self.1.display(),
                self.1.display(),
                self.0
            ))
        }
    }

    #[tokio::test]
    async fn a_file_is_broken_only_when_the_program_says_so_twice() {
        let folder = tempfile::tempdir().unwrap();
        let base = folder.path().canonicalize().unwrap();
        let ask = async |script, bytes: usize| {
            let (file, times) = (base.join("quay.mkv"), base.join("times"));
            std::fs::write(&file, vec![1; bytes]).unwrap();
            let _ = std::fs::remove_file(&times);
            let file = heya_files::Volume::open_path(&file).await.unwrap();
            read(&Instead(script, times), &file).await
        };
        let good = r#"echo '{"streams":[{"codec_type":"video"}]}'"#;
        assert!(ask(good, 99).await.unwrap().get("error").is_none());
        // It works the second time.
        let second = r#"[ $n -eq 1 ] && exit 1; echo '{"streams":[{"codec_type":"video"}]}'"#;
        assert!(ask(second, 99).await.unwrap().get("error").is_none());
        for (script, bytes, error) in [
            (
                "echo moov atom not found >&2; exit 1",
                99,
                "incomplete_media",
            ),
            ("echo Invalid data found >&2; exit 1", 99, "invalid_media"),
            (good, 0, "empty_file"),
            (good, 9, "invalid_media"),
            ("echo '{\"streams\":[]}'", 99, "no_media_stream"),
        ] {
            assert_eq!(ask(script, bytes).await.unwrap()["error"], error);
        }
        // The system ended it, or there is no such program.
        for script in ["kill -9 $$", "exit 127"] {
            assert!(ask(script, 99).await.is_err(), "{script}");
        }
    }

    #[tokio::test]
    #[ignore = "needs FFmpeg"]
    async fn a_song_is_read_and_a_text_is_not() {
        let folder = tempfile::tempdir().unwrap();
        let song = folder.path().join("song.flac");
        let mut command = AtOnce.command("ffmpeg");
        command
            .args(["-v", "error", "-f", "lavfi", "-i", "sine=duration=2"])
            .args(["-metadata", "title=Loud", "-metadata", "artist=Ada Lane"])
            .arg(&song);
        output_or_reason(&AtOnce, command, 100, SHORT)
            .await
            .unwrap();
        std::fs::write(
            folder.path().join("text.mkv"),
            "This is no song.\n".repeat(9),
        )
        .unwrap();
        let open = async |name| {
            heya_files::Volume::open_path(&folder.path().join(name))
                .await
                .unwrap()
        };
        let found = read(&AtOnce, &open("song.flac").await).await.unwrap();
        assert_eq!(found["streams"][0]["codec_name"], "flac");
        assert!(found["music"].to_string().contains("Ada Lane"));
        let song = open("song.flac").await;
        assert!(verify(&AtOnce, &song.input().await.unwrap()).await.unwrap());
        let text = read(&AtOnce, &open("text.mkv").await).await.unwrap();
        assert_eq!(text["error"], "incomplete_media");
    }
}
