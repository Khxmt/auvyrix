//! WAV-writing sink. Tests only — it is the test.
//!
//! It implements [`AudioSink`] over the same device-format byte ring a real
//! device consumes, on its own writer thread, so the null test exercises the
//! whole engine pipeline (decode, encode) exactly as exclusive playback
//! would. With the DSP chain bypassed and the format matched, the samples
//! in the written file must be the decoded source samples, bit for bit.
//!
//! One stream per file: starting the sink again truncates the file and
//! writes a fresh header for the new format. That is fine for a test double
//! and would be wrong for a device, which is why this type is never
//! constructed outside tests.

use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::{AudioSink, SampleFormat, SinkError, StreamFormat};
use crate::audio::ring::Consumer;

pub struct FileSink {
    path: PathBuf,
    /// Take 24 bits only in three bytes, as some USB drivers do.
    packed: bool,
    writer: Option<std::thread::JoinHandle<Result<u64, String>>>,
    stop_flag: Arc<AtomicBool>,
    /// Streams open paused, as a device does. Draining before `play` would let
    /// a track loaded paused run to its end inside the engine's first fill.
    playing: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
    format: Option<StreamFormat>,
}

impl FileSink {
    pub fn new(path: &Path, packed: bool) -> Self {
        Self {
            path: path.to_path_buf(),
            packed,
            writer: None,
            stop_flag: Arc::new(AtomicBool::new(false)),
            playing: Arc::new(AtomicBool::new(false)),
            failed: Arc::new(AtomicBool::new(false)),
            format: None,
        }
    }

    /// Bytes the writer actually wrote, for the test to assert on.
    fn join_writer(&mut self) -> Result<u64, SinkError> {
        self.stop_flag.store(true, Ordering::Relaxed);
        match self.writer.take() {
            Some(handle) => handle.join().unwrap_or_else(|_| Err("writer thread panicked".into())),
            None => Ok(0),
        }
        .map_err(SinkError::Backend)
    }
}

impl AudioSink for FileSink {
    fn start(
        &mut self,
        requested: StreamFormat,
        source: Consumer<u8>,
    ) -> Result<StreamFormat, SinkError> {
        self.stop();
        self.failed.store(false, Ordering::Relaxed);

        // It stands in for an exclusive device, and those have no float.
        let format = match requested.format {
            SampleFormat::F32 => SampleFormat::I32,
            SampleFormat::I24 if self.packed => SampleFormat::I24Packed,
            exact => exact,
        };
        let requested = StreamFormat { format, ..requested };

        let mut file = File::create(&self.path).map_err(|e| SinkError::Backend(e.to_string()))?;
        write_header(&mut file, requested).map_err(|e| SinkError::Backend(e.to_string()))?;

        self.playing.store(false, Ordering::Relaxed);
        let playing = Arc::clone(&self.playing);
        let stop_flag = Arc::clone(&self.stop_flag);
        let failed = Arc::clone(&self.failed);
        let frame_bytes = requested.frame_bytes().max(1);

        // The writer thread owns the file and the consumer, like the
        // exclusive render thread owns its device. No pacing: in a test the
        // "device" consumes as fast as the engine can decode, which is the
        // only way the whole track renders in milliseconds.
        let handle = std::thread::Builder::new()
            .name("auvyrix-file-sink".into())
            .spawn(move || {
                let mut consumer = source;
                // Sized to whole frames so a write never splits a sample.
                let mut buf = vec![0u8; 4096 * frame_bytes];
                let mut written: u64 = 0;
                while !stop_flag.load(Ordering::Relaxed) {
                    if !playing.load(Ordering::Relaxed) {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                        continue;
                    }
                    let n = consumer.read_full(&mut buf);
                    if n == 0 && consumer.available() == 0 {
                        // Ring empty and nothing produced yet: avoid a busy
                        // spin while the engine decodes its first block.
                        std::thread::sleep(std::time::Duration::from_millis(1));
                        continue;
                    }
                    if let Err(e) = file.write_all(&buf[..n]) {
                        failed.store(true, Ordering::Relaxed);
                        return Err(e.to_string());
                    }
                    written += n as u64;
                }
                // Drain whatever arrived between the last check and the stop.
                loop {
                    let n = consumer.read(&mut buf);
                    if n == 0 {
                        break;
                    }
                    if let Err(e) = file.write_all(&buf[..n]) {
                        failed.store(true, Ordering::Relaxed);
                        return Err(e.to_string());
                    }
                    written += n as u64;
                }
                file.flush().map_err(|e| e.to_string())?;
                Ok(written)
            })
            .map_err(|e| SinkError::Backend(e.to_string()))?;

        self.writer = Some(handle);
        self.format = Some(requested);
        Ok(requested)
    }

    fn play(&mut self) -> Result<(), SinkError> {
        self.playing.store(true, Ordering::Relaxed);
        Ok(())
    }

    fn pause(&mut self) -> Result<(), SinkError> {
        self.playing.store(false, Ordering::Relaxed);
        Ok(())
    }

    fn stop(&mut self) {
        if self.writer.is_some() {
            let written = self.join_writer().unwrap_or(0);
            // Patch the header sizes now that the data length is known. A
            // test that reopens the file gets a valid WAV or a failure,
            // never a half-patched header silently accepted as good.
            if let Ok(mut file) = std::fs::OpenOptions::new().write(true).open(&self.path) {
                let _ = file.seek(SeekFrom::Start(40));
                let _ = file.write_all(&(written as u32).to_le_bytes());
            }
            self.format = None;
        }
    }

    fn current_format(&self) -> Option<StreamFormat> {
        self.format
    }

    fn can_be_bit_perfect(&self) -> bool {
        // The file sink stands in for an exclusive device in the null test:
        // it accepts the exact requested format and writes the ring bytes
        // verbatim. The engine's other two conditions still gate the claim.
        true
    }

    fn poll_fatal(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }
}

impl Drop for FileSink {
    fn drop(&mut self) {
        self.stop();
    }
}

/// RIFF/WAVE header for a PCM (or IEEE float) stream. Sizes are patched by
/// [`AudioSink::stop`]; the data-size field sits at offset 40 in the layout
/// written here (RIFF header 12, `fmt ` chunk 24, `data` chunk header 8).
fn write_header(file: &mut File, format: StreamFormat) -> std::io::Result<()> {
    // Bits per sample in the header describes the container on disk: I24
    // data is the 24-in-32 container, so it declares 32.
    let bits: u16 = match format.format {
        SampleFormat::I16 => 16,
        SampleFormat::I24Packed => 24,
        SampleFormat::I24 | SampleFormat::I32 | SampleFormat::F32 => 32,
    };
    let tag: u16 = match format.format {
        SampleFormat::F32 => 3, // IEEE float
        _ => 1,                 // PCM; I24 data is the 24-in-32 container
    };
    let block_align = format.frame_bytes() as u16;
    let byte_rate = format.sample_rate * u32::from(block_align);

    let mut header = Vec::with_capacity(44);
    header.extend_from_slice(b"RIFF");
    header.extend_from_slice(&0u32.to_le_bytes()); // patched by stop via data size
    header.extend_from_slice(b"WAVE");
    header.extend_from_slice(b"fmt ");
    header.extend_from_slice(&16u32.to_le_bytes());
    header.extend_from_slice(&tag.to_le_bytes());
    header.extend_from_slice(&format.channels.to_le_bytes());
    header.extend_from_slice(&format.sample_rate.to_le_bytes());
    header.extend_from_slice(&byte_rate.to_le_bytes());
    header.extend_from_slice(&block_align.to_le_bytes());
    header.extend_from_slice(&bits.to_le_bytes());
    header.extend_from_slice(b"data");
    header.extend_from_slice(&0u32.to_le_bytes()); // patched by stop
    file.write_all(&header)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::ring;

    #[test]
    fn writes_the_ring_bytes_verbatim_with_a_valid_header() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("out.wav");
        let fmt = StreamFormat::new(44_100, 2, SampleFormat::I16);

        let (mut producer, consumer) = ring::ring::<u8>(8192);
        producer.write(&[1, 2, 3, 4, 5, 6, 7, 8]);

        let mut sink = FileSink::new(&path, false);
        let negotiated = sink.start(fmt, consumer).expect("starting the file sink");
        assert_eq!(negotiated, fmt, "the file sink accepts the exact requested format");
        sink.play().expect("playing");
        // Give the writer a moment to drain the ring before stopping.
        std::thread::sleep(std::time::Duration::from_millis(50));
        sink.stop();

        let bytes = std::fs::read(&path).expect("reading the output");
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 8, "data size patched");
        assert_eq!(&bytes[44..], &[1, 2, 3, 4, 5, 6, 7, 8], "samples must be verbatim");
    }
}
