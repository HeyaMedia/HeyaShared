//! Some MP3 files are a WAV file with a name tag in front. FFmpeg 8 sees the WAV
//! behind the tag, then reads from the start of the file and gives up. It gets
//! only what comes after the tag. The file stays as it is.
use std::ffi::OsString;
use std::path::Path;

use super::{Error, MediaInput, Random};

/// A file without the tag in front.
#[derive(Clone)]
pub struct Behind {
    pub(super) whole: MediaInput,
    pub(super) address: OsString,
}

pub(super) async fn input(path: &Path, whole: MediaInput) -> MediaInput {
    let named = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp3"));
    if !named {
        return whole;
    }
    // A file that cannot be read says so to the program that opens it.
    match start(&whole).await {
        Ok(Some(start)) => behind(whole, start),
        _ => whole,
    }
}

fn behind(whole: MediaInput, start: u64) -> MediaInput {
    let mut address = OsString::from(format!("subfile,,start,{start},end,0,,:"));
    address.push(&whole);
    MediaInput::Behind(Box::new(Behind { whole, address }))
}

/// Where the WAV file begins.
async fn start(input: &MediaInput) -> Result<Option<u64>, Error> {
    let file: Random = input.random().await?;
    let head = file.read(0, 10).await?;
    if head.len() < 10 || !head.starts_with(b"ID3") || head[6..].iter().any(|b| *b > 127) {
        return Ok(None);
    }
    let size = head[6..].iter().fold(0, |n, b| n * 128 + u64::from(*b));
    let start = 10 + size + if head[5] & 0x10 != 0 { 10 } else { 0 };
    let wave = file.read(start, 12).await?;
    Ok((wave.starts_with(b"RIFF") && wave.ends_with(b"WAVE")).then_some(start))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn address(name: &str, bytes: &[u8]) -> (String, String) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        let input = input(&path, MediaInput::Path(path.clone())).await;
        let shown = input.as_ref().to_string_lossy().into_owned();
        (
            shown.replace(path.to_str().unwrap(), "FILE"),
            input.protocols().into(),
        )
    }

    #[tokio::test]
    async fn only_a_wav_behind_a_name_tag_is_read_from_there() {
        let tag = [b"ID3\x03\0\0\0\0\x01\x02".as_slice(), &[0; 130]].concat();
        let wav = [&tag, b"RIFF\x24\0\0\0WAVEfmt ".as_slice()].concat();
        let (shown, protocols) = address("a.MP3", &wav).await;
        assert_eq!(shown, "subfile,,start,140,end,0,,:FILE");
        assert_eq!(protocols, "file,subfile");
        let song = [&tag, b"\xff\xfb\x90\x64and more music".as_slice()].concat();
        for (name, bytes) in [("a.wav", &wav), ("a.mp3", &song), ("b.mp3", &tag)] {
            assert_eq!(address(name, bytes).await, ("FILE".into(), "file".into()));
        }
        assert_eq!(address("c.mp3", b"ID3").await.0, "FILE");
    }
}
