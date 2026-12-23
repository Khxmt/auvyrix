//! A bad HTTP server and a small FLAC writer, for tests. No test touches the
//! internet: what a network does wrong has to happen on purpose to be tested.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

use super::transfer::Options;

/// What the server does wrong. All off by default.
#[derive(Debug, Clone, Default)]
pub struct Faults {
    /// Send nothing at or past this byte, and keep the connection open.
    pub silent_from: Option<u64>,
    /// Close the connection on reaching each of these bytes, once each.
    pub drop_at: Vec<u64>,
    /// Answer every range with the whole file.
    pub ignore_range: bool,
    /// Answer with this status, and with `Retry-After` when given.
    pub refuse: Option<(u16, Option<u64>)>,
    /// Declare the file longer than it is by this much.
    pub overstate: u64,
}

struct Shared {
    body: Mutex<Vec<u8>>,
    /// Served instead of `body` for these targets.
    others: Mutex<HashMap<String, Vec<u8>>>,
    /// Served for targets with this in them, or a 404. The first that fits.
    fitting: Mutex<Vec<(String, Option<Vec<u8>>)>>,
    tag: Mutex<String>,
    faults: Mutex<Faults>,
    /// Target and first byte asked for, in order.
    requests: Mutex<Vec<(String, u64)>>,
    /// Bytes of body sent for each target.
    sent: Mutex<HashMap<String, u64>>,
    stop: AtomicBool,
}

pub struct BadServer {
    pub base: String,
    shared: Arc<Shared>,
}

impl BadServer {
    pub fn serving(body: Vec<u8>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("binding a local port");
        let base = format!("http://{}", listener.local_addr().expect("the bound address"));
        let shared = Arc::new(Shared {
            body: Mutex::new(body),
            others: Mutex::default(),
            fitting: Mutex::default(),
            tag: Mutex::new("\"one\"".into()),
            faults: Mutex::new(Faults::default()),
            requests: Mutex::new(Vec::new()),
            sent: Mutex::default(),
            stop: AtomicBool::new(false),
        });
        let accepting = Arc::clone(&shared);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if accepting.stop.load(Ordering::Relaxed) {
                    return;
                }
                let serving = Arc::clone(&accepting);
                std::thread::spawn(move || serving.converse(stream));
            }
        });
        Self { base, shared }
    }

    pub fn misbehave(&self, faults: Faults) {
        *self.shared.faults.lock() = faults;
    }

    /// Serve `body` at one address, such as `/metadata/x`.
    pub fn also(&self, target: &str, body: Vec<u8>) {
        self.shared.others.lock().insert(target.into(), body);
    }

    /// Serve `body` wherever `part` is in the target, or answer 404 there.
    pub fn on(&self, part: &str, body: Option<Vec<u8>>) {
        self.shared.fitting.lock().push((part.into(), body));
    }

    /// [`on`](Self::on), before whatever was said already.
    pub fn on_first(&self, part: &str, body: Option<Vec<u8>>) {
        self.shared.fitting.lock().insert(0, (part.into(), body));
    }

    /// Put another file at the same address.
    pub fn replace(&self, body: Vec<u8>, tag: &str) {
        *self.shared.body.lock() = body;
        *self.shared.tag.lock() = tag.into();
    }

    pub fn requests(&self) -> Vec<(String, u64)> {
        self.shared.requests.lock().clone()
    }

    /// How many bytes were sent of `target`, counting repeats.
    pub fn sent(&self, target: &str) -> u64 {
        self.shared.sent.lock().get(target).copied().unwrap_or(0)
    }
}

impl Drop for BadServer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        // Wakes the accept loop so that it sees the flag.
        let _ = TcpStream::connect(self.base.trim_start_matches("http://"));
    }
}

impl Shared {
    fn converse(&self, mut stream: TcpStream) {
        let Ok(reading) = stream.try_clone() else { return };
        let mut lines = BufReader::new(reading).lines();
        loop {
            let Some(Ok(first)) = lines.next() else { return };
            let target = first.split(' ').nth(1).unwrap_or_default().to_string();
            let mut range = None;
            while let Some(Ok(line)) = lines.next() {
                if line.is_empty() {
                    break;
                }
                if let Some(value) = line.strip_prefix("Range: bytes=") {
                    let (from, to) = value.split_once('-').expect("a closed range");
                    let last: u64 = to.parse().expect("the last byte");
                    range = Some((from.parse::<u64>().expect("the first byte"), last));
                }
            }
            self.requests.lock().push((target.clone(), range.map_or(0, |range| range.0)));
            if self.answer(&mut stream, &target, range).is_none() {
                return;
            }
        }
    }

    /// Answer one request. `None` ends the connection.
    fn answer(
        &self,
        stream: &mut TcpStream,
        target: &str,
        range: Option<(u64, u64)>,
    ) -> Option<()> {
        let faults = self.faults.lock().clone();
        if let Some((status, wait)) = faults.refuse {
            let wait = wait.map(|w| format!("Retry-After: {w}\r\n")).unwrap_or_default();
            let head = format!("HTTP/1.1 {status} No\r\n{wait}Content-Length: 0\r\n\r\n");
            return stream.write_all(head.as_bytes()).ok();
        }
        let fitting = self.fitting.lock().iter().find(|(part, _)| target.contains(part)).cloned();
        if matches!(fitting, Some((_, None))) {
            return stream.write_all(b"HTTP/1.1 404 No\r\nContent-Length: 0\r\n\r\n").ok();
        }
        let other = self.others.lock().get(target).cloned();
        let other = fitting.and_then(|(_, body)| body).or(other);
        let body = other.unwrap_or_else(|| self.body.lock().clone());
        let tag = self.tag.lock().clone();
        let total = body.len() as u64 + faults.overstate;
        let range = range.filter(|_| !faults.ignore_range);
        let (from, end) = range.map_or((0, total), |(from, last)| (from, total.min(last + 1)));
        let size = end.saturating_sub(from);
        let head = match range {
            Some(_) => format!(
                "HTTP/1.1 206 Part\r\nContent-Range: bytes {from}-{}/{total}\r\n",
                end.saturating_sub(1)
            ),
            None => "HTTP/1.1 200 OK\r\n".to_string(),
        };
        let head = format!("{head}ETag: {tag}\r\nContent-Length: {size}\r\n\r\n");
        stream.write_all(head.as_bytes()).ok()?;

        let mut at = from;
        while at < end {
            if self.stop.load(Ordering::Relaxed) {
                return None;
            }
            let faults = self.faults.lock().clone();
            if faults.silent_from.is_some_and(|wall| at >= wall) {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            let wall = faults.silent_from.unwrap_or(u64::MAX);
            let drop_at = faults.drop_at.iter().copied().filter(|d| *d >= at).min();
            let until = end.min(at + 16 * 1024).min(wall).min(drop_at.unwrap_or(u64::MAX));
            let piece = body.get(at as usize..(until as usize).min(body.len()))?;
            stream.write_all(piece).ok()?;
            *self.sent.lock().entry(target.into()).or_default() += piece.len() as u64;
            at = until;
            if drop_at == Some(at) || piece.is_empty() {
                self.faults.lock().drop_at.retain(|d| *d != at);
                return None;
            }
        }
        Some(())
    }
}

/// Transfer options for a test: plain HTTP, and patience in milliseconds.
pub fn quick() -> Options {
    Options {
        connect_timeout: Duration::from_secs(2),
        read_timeout: Duration::from_millis(300),
        first_retry: Duration::from_millis(20),
        give_up: Duration::from_millis(700),
        https_only: false,
        first_chunk: 16 * 1024,
        max_chunk: 256 * 1024,
        ahead: 1024 * 1024,
    }
}

/// A 16-bit stereo 44.1 kHz FLAC holding `samples` uncompressed, and with no
/// seek table, so that seeking has to search the file.
pub fn flac(samples: &[i16]) -> Vec<u8> {
    const BLOCK: usize = 4096;
    let frames = samples.len() / 2;
    let mut out = b"fLaC".to_vec();
    out.extend([0x80, 0, 0, 34]);
    out.extend((BLOCK as u16).to_be_bytes());
    out.extend((BLOCK as u16).to_be_bytes());
    out.extend([0; 6]);
    // 20 bits of rate, 3 of channels less one, 5 of depth less one, 36 of
    // length, then an MD5 of zeros for "not given".
    let packed: u64 = (44_100 << 44) | (1 << 41) | (15 << 36) | frames as u64;
    out.extend(packed.to_be_bytes());
    out.extend([0; 16]);

    for (number, block) in samples.chunks(BLOCK * 2).enumerate() {
        let start = out.len();
        let count = block.len() / 2;
        // Sync, fixed blocking; 16-bit block size at the end; 44.1 kHz;
        // independent stereo; 16 bits.
        out.extend([0xFF, 0xF8, 0x79, 0x18]);
        let mut utf8 = [0; 4];
        let number = char::from_u32(number as u32).expect("a short fixture");
        out.extend(number.encode_utf8(&mut utf8).as_bytes());
        out.extend(((count - 1) as u16).to_be_bytes());
        out.push(crc(&out[start..], 8, 0x07) as u8);
        for channel in 0..2 {
            out.push(0x02);
            for frame in block.chunks(2) {
                out.extend(frame[channel].to_be_bytes());
            }
        }
        let check = crc(&out[start..], 16, 0x8005) as u16;
        out.extend(check.to_be_bytes());
    }
    out
}

fn crc(bytes: &[u8], bits: u32, polynomial: u32) -> u32 {
    let mut crc = 0u32;
    for byte in bytes {
        crc ^= u32::from(*byte) << (bits - 8);
        for _ in 0..8 {
            let carry = crc >> (bits - 1) & 1;
            crc = (crc << 1) & ((1 << bits) - 1);
            if carry == 1 {
                crc ^= polynomial;
            }
        }
    }
    crc
}
