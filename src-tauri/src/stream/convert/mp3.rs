//! The header an MP3 needs to be played without a gap.
//!
//! An MP3 cannot say where its music starts. The habit players share is a first
//! frame of silence with an `Info` block hidden in it: the number of frames, a
//! table to seek with, and after that the block LAME introduced, with the
//! silence that the encoder added at either end. Windows writes an iTunes
//! comment that says the same and that few players read.

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Frames of audio in one MP3 frame, for the rates we write.
const FRAME: u64 = 1152;

/// Frames of silence that every MP3 decoder starts with.
const DECODER_DELAY: u32 = 529;

fn wrong(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("the encoder's MP3 file {what}"))
}

/// What the first four bytes of a frame say.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Header {
    bytes: [u8; 4],
    size: usize,
    mono: bool,
}

impl Header {
    /// MPEG-1 layer III, which is all that is made here.
    fn parse(bytes: [u8; 4]) -> Option<Self> {
        const KBPS: [usize; 16] =
            [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0];
        const RATES: [usize; 4] = [44_100, 48_000, 32_000, 0];
        if bytes[0] != 0xff || bytes[1] & 0xfe != 0xfa {
            return None;
        }
        let kbps = KBPS[usize::from(bytes[2] >> 4)];
        let rate = RATES[usize::from(bytes[2] >> 2 & 3)];
        if kbps == 0 || rate == 0 {
            return None;
        }
        let padding = usize::from(bytes[2] >> 1 & 1);
        Some(Self { bytes, size: 144_000 * kbps / rate + padding, mono: bytes[3] >> 6 == 3 })
    }
}

/// Replace what is before the first frame of `path` with a header that says
/// that `frames` are music, after `delay` of silence.
pub fn add_header(path: &Path, delay: u32, frames: u64) -> io::Result<()> {
    let mut from = BufReader::new(File::open(path)?);
    let mut tag = [0; 10];
    from.read_exact(&mut tag)?;
    let start = if tag.starts_with(b"ID3") {
        10 + tag[6..].iter().fold(0, |size, byte| size << 7 | u64::from(byte & 0x7f))
    } else {
        0
    };
    from.seek(SeekFrom::Start(start))?;

    // As many frames as the music needs. A decoder adds a delay of its own to
    // the encoder's, and players expect the silence after to make up for it.
    let needed = (u64::from(delay + DECODER_DELAY) + frames).div_ceil(FRAME);
    let (mut first, mut count, mut size) = (None, 0u64, 0u64);
    while count < needed {
        let mut bytes = [0; 4];
        match from.read_exact(&mut bytes) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e),
        }
        let Some(header) = Header::parse(bytes) else { break };
        first.get_or_insert(header);
        count += 1;
        size += header.size as u64;
        from.seek_relative(header.size as i64 - 4)?;
    }
    let first = first.ok_or_else(|| wrong("has no frames"))?;
    if count < needed {
        return Err(wrong("ends before the music does"));
    }
    let after = needed * FRAME - u64::from(delay) - frames;
    let info = info_frame(first, count, size, delay, after as u32)?;

    let made = path.with_extension("info");
    let result = (|| {
        let mut to = BufWriter::new(File::create(&made)?);
        to.write_all(&info)?;
        from.seek(SeekFrom::Start(start))?;
        io::copy(&mut from.by_ref().take(size), &mut to)?;
        to.into_inner().map_err(io::IntoInnerError::into_error)?;
        Ok(())
    })();
    drop(from);
    let result = result.and_then(|()| fs::rename(&made, path));
    if result.is_err() {
        let _ = fs::remove_file(&made);
    }
    result
}

fn info_frame(like: Header, count: u64, size: u64, delay: u32, after: u32) -> io::Result<Vec<u8>> {
    let narrow = |value: u64| u32::try_from(value).map_err(|_| wrong("is too long"));
    // As the frames of music, without a checksum and without padding.
    let mut bytes = like.bytes;
    bytes[1] |= 1;
    bytes[2] &= !2;
    let header = Header::parse(bytes).ok_or_else(|| wrong("has a strange frame"))?;
    let size = size + header.size as u64;

    let mut out = Vec::with_capacity(header.size);
    out.extend(bytes);
    out.resize(4 + if header.mono { 17 } else { 32 }, 0);
    out.extend(b"Info");
    out.extend(0xfu32.to_be_bytes()); // all four of what follows
    out.extend(narrow(count)?.to_be_bytes());
    out.extend(narrow(size)?.to_be_bytes());
    // The bitrate does not change, so a tenth of the way is a tenth of the bytes.
    out.extend((0..100u32).map(|percent| (percent * 256 / 100) as u8));
    out.extend(0u32.to_be_bytes()); // quality, best

    // Whose block this is. Players only look for the silence after one of the
    // names they know, and it is LAME's format, though not LAME's work.
    out.extend(b"LAME tag ");
    out.extend([1, 0]); // constant bitrate, no lowpass given
    out.extend([0; 8]); // no peak, no gains
    out.extend([0, 0xff]); // flags, and a bitrate of 255 or more
    out.extend(&(delay << 12 | after).to_be_bytes()[1..]);
    out.extend([0; 4]);
    out.extend(narrow(size)?.to_be_bytes());
    out.extend([0; 2]); // no checksum of the music
    let sum = crc16(&out);
    out.extend(sum.to_be_bytes());
    out.resize(header.size, 0);
    Ok(out)
}

fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |sum, byte| {
        (0..8)
            .fold(sum ^ u16::from(*byte), |sum, _| sum >> 1 ^ if sum & 1 == 1 { 0xa001 } else { 0 })
    })
}
