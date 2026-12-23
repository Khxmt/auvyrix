//! Writing the MP4 files of our own encoder, and correcting those of Windows'.
//!
//! Such a file is its packets (`mdat`) followed by a tree of boxes that
//! describes them (`moov`). What follows the packets can change without anything
//! that points at one having to move.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Most of a `moov` that is read. Ten hours of AAC come to 6 MB.
const MAX_TREE: u64 = 64 * 1024 * 1024;

fn wrong(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("the encoder's MP4 file {what}"))
}

/// One box of the tree.
#[derive(Debug, Clone, PartialEq)]
struct Atom {
    kind: [u8; 4],
    body: Body,
}

#[derive(Debug, Clone, PartialEq)]
enum Body {
    Bytes(Vec<u8>),
    Atoms(Vec<Atom>),
}

/// The boxes that hold the ones we change.
const PARENTS: [&[u8; 4]; 5] = [b"moov", b"trak", b"mdia", b"minf", b"stbl"];

impl Atom {
    fn new(kind: &[u8; 4], bytes: Vec<u8>) -> Self {
        Self { kind: *kind, body: Body::Bytes(bytes) }
    }

    fn of(kind: &[u8; 4], atoms: Vec<Atom>) -> Self {
        Self { kind: *kind, body: Body::Atoms(atoms) }
    }

    fn parse_all(mut bytes: &[u8]) -> io::Result<Vec<Self>> {
        let mut atoms = Vec::new();
        while !bytes.is_empty() {
            let size = number(bytes, 0, 4)? as usize;
            let kind = bytes.get(4..8).and_then(|kind| kind.try_into().ok());
            let (Some(kind), Some(body)) = (kind, bytes.get(8..size)) else {
                return Err(wrong("has a box of the wrong size"));
            };
            let body = if PARENTS.contains(&&kind) {
                Body::Atoms(Self::parse_all(body)?)
            } else {
                Body::Bytes(body.to_vec())
            };
            atoms.push(Self { kind, body });
            bytes = &bytes[size..];
        }
        Ok(atoms)
    }

    fn write(&self, out: &mut Vec<u8>) {
        let start = out.len();
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&self.kind);
        match &self.body {
            Body::Bytes(bytes) => out.extend_from_slice(bytes),
            Body::Atoms(atoms) => atoms.iter().for_each(|atom| atom.write(out)),
        }
        // A tree that was read within `MAX_TREE` has grown by a few bytes.
        let size = (out.len() - start) as u32;
        out[start..start + 4].copy_from_slice(&size.to_be_bytes());
    }

    fn atoms(&mut self) -> io::Result<&mut Vec<Atom>> {
        match &mut self.body {
            Body::Atoms(atoms) => Ok(atoms),
            Body::Bytes(_) => Err(wrong("has no boxes where they belong")),
        }
    }

    fn child(&mut self, kind: &[u8; 4]) -> io::Result<&mut Atom> {
        let found = self.atoms()?.iter_mut().find(|atom| atom.kind == *kind);
        found.ok_or_else(|| wrong(&format!("has no '{}'", kind.escape_ascii())))
    }

    /// The bytes of the box at `path`.
    fn bytes(&mut self, path: &[&[u8; 4]]) -> io::Result<&mut Vec<u8>> {
        let mut at = self;
        for kind in path {
            at = at.child(kind)?;
        }
        match &mut at.body {
            Body::Bytes(bytes) => Ok(bytes),
            Body::Atoms(_) => Err(wrong("has boxes where they do not belong")),
        }
    }
}

/// A big-endian number of `width` bytes.
fn number(bytes: &[u8], at: usize, width: usize) -> io::Result<u64> {
    let bytes = bytes.get(at..at + width).ok_or_else(|| wrong("ends too soon"))?;
    Ok(bytes.iter().fold(0, |value, byte| value << 8 | u64::from(*byte)))
}

fn set(bytes: &mut [u8], at: usize, width: usize, value: u64) -> io::Result<()> {
    if width < 8 && value >> (8 * width) != 0 {
        return Err(wrong("is too long"));
    }
    let room = bytes.get_mut(at..at + width).ok_or_else(|| wrong("ends too soon"))?;
    room.copy_from_slice(&value.to_be_bytes()[8 - width..]);
    Ok(())
}

/// Where a box keeps its duration, and how wide it is. `before` is what comes
/// between the two dates and it.
fn duration_at(bytes: &[u8], before: usize) -> io::Result<(usize, usize)> {
    Ok(if number(bytes, 0, 1)? == 0 { (12 + before, 4) } else { (20 + before, 8) })
}

/// An open file, its packets found and its tree read.
struct Mp4 {
    file: File,
    /// Where the size of `mdat` is, and how wide it is.
    size_at: (u64, usize),
    mdat: u64,
    mdat_end: u64,
    moov: Atom,
}

impl Mp4 {
    fn open(path: &Path) -> io::Result<Self> {
        let mut file = File::options().read(true).write(true).open(path)?;
        let end = file.metadata()?.len();
        let (mut at, mut mdat) = (0, None);
        while at < end {
            let mut head = [0; 16];
            file.seek(SeekFrom::Start(at))?;
            let have = (end - at).min(16) as usize;
            file.read_exact(&mut head[..have])?;
            let (size, size_at) = match number(&head, 0, 4)? {
                1 => (number(&head, 8, 8)?, (at + 8, 8)),
                size => (size, (at, 4)),
            };
            if size < 8 || size > end - at {
                return Err(wrong("has a box of the wrong size"));
            }
            match &head[4..8] {
                b"mdat" => mdat = Some((size_at, at, at + size)),
                b"moov" => {
                    let Some((size_at, start, mdat_end)) = mdat.filter(|_| size <= MAX_TREE) else {
                        return Err(wrong("does not have its packets first"));
                    };
                    if mdat_end != at || at + size != end {
                        return Err(wrong("has something beside its packets"));
                    }
                    let mut tree = vec![0; size as usize];
                    file.seek(SeekFrom::Start(at))?;
                    file.read_exact(&mut tree)?;
                    let moov = Atom::parse_all(&tree)?.pop().ok_or_else(|| wrong("is empty"))?;
                    return Ok(Self { file, size_at, mdat: start, mdat_end, moov });
                }
                _ => {}
            }
            at += size;
        }
        Err(wrong("has no description"))
    }

    /// Write the tree back after the packets.
    fn close(mut self) -> io::Result<()> {
        let mut tree = Vec::new();
        self.moov.write(&mut tree);
        let (at, width) = self.size_at;
        let mut size = [0; 8];
        set(&mut size, 8 - width, width, self.mdat_end - self.mdat)?;
        self.file.seek(SeekFrom::Start(at))?;
        self.file.write_all(&size[8 - width..])?;
        self.file.seek(SeekFrom::Start(self.mdat_end))?;
        self.file.write_all(&tree)?;
        self.file.set_len(self.mdat_end + tree.len() as u64)
    }

    /// Say that the track plays for `frames`. Returns that in the unit of the
    /// whole file, which need not be frames.
    fn set_played(&mut self, frames: u64) -> io::Result<u64> {
        let header = self.moov.bytes(&[b"trak", b"mdia", b"mdhd"])?;
        let (at, _) = duration_at(header, 4)?;
        let rate = number(header, at - 4, 4)?.max(1);
        let movie = self.moov.bytes(&[b"mvhd"])?;
        let (at, width) = duration_at(movie, 4)?;
        let unit = number(movie, at - 4, 4)?;
        let played = (u128::from(frames) * u128::from(unit) / u128::from(rate)) as u64;
        set(movie, at, width, played)?;
        let track = self.moov.bytes(&[b"trak", b"tkhd"])?;
        let (at, width) = duration_at(track, 8)?;
        set(track, at, width, played)?;
        Ok(played)
    }
}

/// Say that only `frames` after the first `before` are to be played, which is an
/// edit list with one entry. Returns how many frames there are in all.
pub fn mark_music(path: &Path, before: u64, frames: u64) -> io::Result<u64> {
    let mut mp4 = Mp4::open(path)?;
    // The header counts in units of 100 ns and can be a frame off. The table of
    // packets is what players add up.
    let table = mp4.moov.bytes(&[b"trak", b"mdia", b"minf", b"stbl", b"stts"])?;
    let mut total = 0;
    for run in 0..number(table, 4, 4)? as usize {
        total += number(table, 8 + 8 * run, 4)? * number(table, 12 + 8 * run, 4)?;
    }
    let media = mp4.moov.bytes(&[b"trak", b"mdia", b"mdhd"])?;
    let (at, width) = duration_at(media, 4)?;
    set(media, at, width, total)?;
    let played = mp4.set_played(frames)?;

    let mut entry = vec![0; 20];
    set(&mut entry, 4, 4, 1)?; // entries
    set(&mut entry, 8, 4, played)?;
    set(&mut entry, 12, 4, before)?;
    set(&mut entry, 16, 4, 0x0001_0000)?; // at normal speed
    let track = mp4.moov.child(b"trak")?.atoms()?;
    let at = track.iter().position(|atom| atom.kind == *b"mdia").unwrap_or(track.len());
    track.insert(at, Atom::of(b"edts", vec![Atom::new(b"elst", entry)]));
    mp4.close()?;
    Ok(total)
}

// --- a new file ----------------------------------------------------------------

/// What comes before the packets: the kind of file, and the head of the box they
/// are in, whose size is not known yet.
pub fn before_packets() -> Vec<u8> {
    let mut out = Vec::new();
    Atom::new(b"ftyp", b"M4A \0\0\0\0M4A mp42isom".to_vec()).write(&mut out);
    out.extend(b"\0\0\0\0mdat");
    out
}

/// Where in the file the size of the box with the packets goes.
pub const PACKETS_SIZE_AT: u64 = 28;

/// Packets that are found through one entry of the table of positions. A second
/// of music or so, which is what a player reads at a time.
const CHUNK: usize = 10;

/// A track of ALAC packets that follow each other from [`PACKETS_SIZE_AT`] on.
pub struct Track<'a> {
    pub rate: u32,
    pub channels: u16,
    pub bits: u16,
    /// What the decoder is given first.
    pub config: Vec<u8>,
    pub frames: u64,
    /// Frames in every packet but the last.
    pub packet: u32,
    pub sizes: &'a [u32],
}

/// The size of the box with the packets, and all that comes after it.
pub fn after_packets(track: &Track) -> io::Result<(u32, Vec<u8>)> {
    let narrow = |value: u64| u32::try_from(value).map_err(|_| wrong("is too long"));
    let first = PACKETS_SIZE_AT + 8;
    let packets: u64 = track.sizes.iter().map(|size| u64::from(*size)).sum();
    narrow(first + packets)?;
    let frames = narrow(track.frames)?;
    let count = track.sizes.len() as u32;

    // Boxes are mostly rows of numbers, of 32 bits when nothing else is said.
    let row = |numbers: &[u32]| -> Vec<u8> {
        numbers.iter().flat_map(|number| number.to_be_bytes()).collect()
    };
    // Turned and scaled by nothing.
    let upright = [0x1_0000, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x4000_0000];

    let mut movie = vec![0, 0, 0, track.rate, frames, 0x1_0000, 0x0100_0000, 0, 0];
    movie.extend(upright);
    movie.extend([0, 0, 0, 0, 0, 0, 2]);
    // Shown, and part of the film.
    let mut header = vec![3, 0, 0, 1, 0, frames, 0, 0, 0, 0x0100_0000];
    header.extend(upright);
    header.extend([0, 0]);
    let mut handler = row(&[0, 0]);
    handler.extend(b"soun");
    handler.extend([0; 13]);

    // The format, with a rate too high for its 16 bits left to the config.
    let mut format = row(&[0, 1, 0, 0]);
    format.extend(track.channels.to_be_bytes());
    format.extend(track.bits.to_be_bytes());
    format.extend([0; 4]);
    let rate = if track.rate <= 0xffff { track.rate << 16 } else { 0 };
    format.extend(rate.to_be_bytes());
    let mut config = vec![0; 4];
    config.extend(&track.config);
    Atom::new(b"alac", config).write(&mut format);
    let mut formats = row(&[0, 1]);
    Atom::new(b"alac", format).write(&mut formats);

    let last = frames - (count.saturating_sub(1)) * track.packet;
    let times = match count {
        0 => vec![0, 0],
        1 => vec![0, 1, 1, last],
        _ if last == track.packet => vec![0, 1, count, last],
        _ => vec![0, 2, count - 1, track.packet, 1, last],
    };
    let (chunks, over) = (count / CHUNK as u32, count % CHUNK as u32);
    let mut runs = Vec::new();
    if chunks > 0 {
        runs.extend([1, CHUNK as u32, 1]);
    }
    if over > 0 {
        runs.extend([chunks + 1, over, 1]);
    }
    let mut within = vec![0, runs.len() as u32 / 3];
    within.extend(runs);
    let mut sizes = vec![0, 0, count];
    sizes.extend(track.sizes);
    let mut positions = vec![0, count.div_ceil(CHUNK as u32)];
    let mut at = first as u32;
    for chunk in track.sizes.chunks(CHUNK) {
        positions.push(at);
        at += chunk.iter().sum::<u32>();
    }

    let mut here = row(&[0, 1]);
    // The packets are in this very file.
    Atom::new(b"url ", row(&[1])).write(&mut here);
    let table = vec![
        Atom::new(b"stsd", formats),
        Atom::new(b"stts", row(&times)),
        Atom::new(b"stsc", row(&within)),
        Atom::new(b"stsz", row(&sizes)),
        Atom::new(b"stco", row(&positions)),
    ];
    let info = vec![
        Atom::new(b"smhd", row(&[0, 0])),
        Atom::of(b"dinf", vec![Atom::new(b"dref", here)]),
        Atom::of(b"stbl", table),
    ];
    let media = vec![
        // No language: 0x55c4 is `und`.
        Atom::new(b"mdhd", row(&[0, 0, 0, track.rate, frames, 0x55c4_0000])),
        Atom::new(b"hdlr", handler),
        Atom::of(b"minf", info),
    ];
    let tree = Atom::of(
        b"moov",
        vec![
            Atom::new(b"mvhd", row(&movie)),
            Atom::of(b"trak", vec![Atom::new(b"tkhd", row(&header)), Atom::of(b"mdia", media)]),
        ],
    );
    let mut out = Vec::new();
    tree.write(&mut out);
    Ok((narrow(packets + 8)?, out))
}
