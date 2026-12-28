//! Some FLAC rips carry an ID3v1 footer. Present only the encoded stream
//! to the frame parser so the footer cannot invalidate the final frame.
//! Some MP3 songs lie in a WAV file, often with a name tag in front of it.
//! Symphonia knows no MP3 in WAV, so present only the song.
//! Do this for local files and HTTP ranges, without changing either source.

use super::filler;
use std::io::{self, Read, Seek, SeekFrom};
use symphonia::core::io::{MediaSource, MediaSourceStream};

const FOOTER: u64 = 128;

/// The stream, and where the song lies in it when an MP4 file says so.
pub(super) fn stream<T: MediaSource + 'static>(
    mut source: T,
) -> Result<(MediaSourceStream<'static>, Option<filler::Song>), String> {
    let len = source.byte_len().unwrap_or(0);
    // Symphonia caches the length at probe time. Keep that length stable
    // through all subsequent reads and seeks, including seeks from EOF.
    let tagged = if len > FOOTER && has_flac_header(&mut source, len).unwrap_or(false) {
        let mut marker = [0; 3];
        source
            .seek(SeekFrom::Start(len - FOOTER))
            .and_then(|_| source.read_exact(&mut marker))
            .map_err(|_| "Cannot read FLAC trailer")?;
        marker == *b"TAG"
    } else {
        false
    };
    source.rewind().map_err(|_| "Cannot rewind audio source")?;
    let song = filler::read(&mut source);
    let wrapped = mp3_in_wav(&mut source, len).unwrap_or(None);
    source
        .seek(SeekFrom::Start(wrapped.map_or(0, |(start, _)| start)))
        .map_err(|_| "Cannot rewind audio source")?;
    let input: Box<dyn MediaSource> = if let Some((start, end)) = wrapped {
        Box::new(Part {
            source,
            start,
            len: end - start,
            pos: 0,
        })
    } else if tagged {
        Box::new(Part {
            source,
            start: 0,
            len: len - FOOTER,
            pos: 0,
        })
    } else {
        Box::new(source)
    };
    Ok((MediaSourceStream::new(input, Default::default()), song))
}

/// The first bytes behind a name tag, and where they lie.
fn behind_tag<const N: usize>(
    input: &mut impl MediaSource,
    len: u64,
) -> io::Result<Option<([u8; N], u64)>> {
    let mut head = [0; 10];
    input.rewind()?;
    input.read_exact(&mut head)?;
    let mut offset = 0;
    if head.starts_with(b"ID3") && head[6..].iter().all(|b| *b < 128) {
        let size = head[6..].iter().fold(0u64, |n, b| n * 128 + u64::from(*b));
        offset = 10 + size + if head[5] & 0x10 != 0 { 10 } else { 0 };
    }
    if offset + N as u64 > len {
        return Ok(None);
    }
    let mut found = [0; N];
    input.seek(SeekFrom::Start(offset))?;
    input.read_exact(&mut found)?;
    Ok(Some((found, offset)))
}

fn has_flac_header(input: &mut impl MediaSource, len: u64) -> io::Result<bool> {
    Ok(behind_tag::<4>(input, len)?.is_some_and(|(head, _)| head == *b"fLaC"))
}

/// Where the MP3 song of a WAV file lies.
fn mp3_in_wav(input: &mut impl MediaSource, len: u64) -> io::Result<Option<(u64, u64)>> {
    const MP3: [u8; 2] = 0x55u16.to_le_bytes();
    let Some((head, offset)) = behind_tag::<12>(input, len)? else {
        return Ok(None);
    };
    if !head.starts_with(b"RIFF") || !head.ends_with(b"WAVE") {
        return Ok(None);
    }
    let (mut at, mut mp3) = (offset + 12, false);
    // The song follows after a few short parts.
    for _ in 0..16 {
        if at + 10 > len {
            break;
        }
        let mut part = [0; 10];
        input.seek(SeekFrom::Start(at))?;
        input.read_exact(&mut part)?;
        let size = u64::from(u32::from_le_bytes([part[4], part[5], part[6], part[7]]));
        match &part[..4] {
            b"fmt " => mp3 = part[8..] == MP3,
            b"data" => {
                let end = (at + 8).saturating_add(size).min(len);
                return Ok(mp3.then_some((at + 8, end)));
            }
            _ => {}
        }
        at += 8 + size + size % 2;
    }
    Ok(None)
}

/// A part of a source, which looks like a whole one.
struct Part<T> {
    source: T,
    start: u64,
    len: u64,
    pos: u64,
}

impl<T: MediaSource> Read for Part<T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.pos >= self.len {
            return Ok(0);
        }
        let take = (buf.len() as u64).min(self.len.saturating_sub(self.pos)) as usize;
        let n = self.source.read(&mut buf[..take])?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl<T: MediaSource> Seek for Part<T> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let next = match from {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
        };
        let next = next.ok_or(io::ErrorKind::InvalidInput)?;
        self.source.seek(SeekFrom::Start(self.start + next))?;
        self.pos = next;
        Ok(next)
    }
}

impl<T: MediaSource> MediaSource for Part<T> {
    fn is_seekable(&self) -> bool {
        self.source.is_seekable()
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.len)
    }
}
