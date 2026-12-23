//! Converting with the encoders this machine has. One without any, such as a
//! server without media features, has nothing to test here and says so.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::*;
use crate::audio::decoder::pattern_value;

static GO: AtomicBool = AtomicBool::new(false);

fn can(into: Convert) -> bool {
    let can = available().contains(&into);
    if !can {
        eprintln!("skipped: Windows has no encoder for {into:?} here");
    }
    can
}

/// Samples as the decoder gives them, at the top of 32 bits, as a WAV file.
fn wav(path: &Path, rate: u32, channels: u16, bits: u16, samples: &[i32]) {
    let data: Vec<u8> = samples
        .iter()
        .flat_map(|sample| sample.to_le_bytes()[4 - usize::from(bits) / 8..].to_vec())
        .collect();
    let frame = channels * bits / 8;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + data.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0");
    out.extend(channels.to_le_bytes());
    out.extend(rate.to_le_bytes());
    out.extend((rate * u32::from(frame)).to_le_bytes());
    out.extend(frame.to_le_bytes());
    out.extend(bits.to_le_bytes());
    out.extend(b"data");
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    std::fs::write(path, out).expect("writing the source");
}

/// Noise that uses every bit, then silence, then more: what an encoder finds
/// hardest and what it finds easiest.
fn noise(samples: usize, bits: u32) -> Vec<i32> {
    (0..samples)
        .map(|i| if i % 9000 < 2000 { 0 } else { (pattern_value(i, bits) as i32) << (32 - bits) })
        .collect()
}

/// Chords that are already sounding when the file starts, as in the middle of a
/// concert.
fn chords(frames: usize, rate: u32, channels: usize, bits: u32) -> Vec<i32> {
    let low = !0i32 << (32 - bits);
    (0..frames * channels)
        .map(|i| {
            let (at, channel) = ((i / channels) as f64 / f64::from(rate), (i % channels) as f64);
            let wave = |hz: f64| (std::f64::consts::TAU * hz * at + hz + channel).sin();
            let sum: f64 = [110.0, 277.0, 440.0, 1318.0, 3520.0].map(wave).iter().sum();
            (sum * 0.12 * 2_147_483_648.0) as i32 & low
        })
        .collect()
}

fn floats(decoder: &mut Decoder) -> Vec<f32> {
    let mut out = Vec::new();
    while let Some(block) = decoder.next_block().unwrap_or_else(|e| panic!("decoding: {e:?}")) {
        match block {
            DecodedBlock::Float(block) => out.extend_from_slice(block),
            DecodedBlock::Integer(block) => {
                out.extend(block.iter().map(|s| *s as f32 / 2_147_483_648.0))
            }
        }
    }
    out
}

/// How much louder the music is than what was added to it, in decibels.
fn fidelity(expected: &[f32], got: &[f32]) -> f64 {
    let power = |values: &mut dyn Iterator<Item = f32>| values.map(|v| f64::from(v).powi(2)).sum();
    let signal: f64 = power(&mut expected.iter().copied());
    let error: f64 = power(&mut expected.iter().zip(got).map(|(a, b)| a - b));
    10.0 * (signal / error.max(1e-12)).log10()
}

struct Desk {
    dir: tempfile::TempDir,
}

impl Desk {
    fn new() -> Self {
        // A folder name that would mean something else in an address.
        let dir = tempfile::Builder::new().prefix("100%20 #1 & Ünï ").tempdir().expect("temp dir");
        Self { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
}

#[test]
fn alac_holds_exactly_the_samples_of_its_source() {
    let desk = Desk::new();
    let (from, to) = (desk.path("source.wav"), desk.path("auvyrix-1.part"));
    // Lengths that end in a packet, on its edge, and before the first is full.
    for (rate, channels, bits, frames) in [
        (44_100, 2, 16, 100_003),
        (44_100, 1, 16, 5 * 4096),
        (48_000, 2, 24, 1_000),
        (96_000, 2, 24, 4_097),
        (192_000, 1, 24, 50_001),
        (48_000, 2, 32, 9_000),
        (22_050, 1, 16, 1),
    ] {
        let what = format!("{rate} Hz, {channels} channels, {bits} bits, {frames} frames");
        let samples = noise(frames * usize::from(channels), u32::from(bits));
        wav(&from, rate, channels, bits, &samples);
        let finish = convert(&from, &to, Convert::Alac, &GO).expect(&what);
        assert_eq!(finish, Finish::default(), "{what}");

        let mut made = Decoder::open(&to).expect(&what);
        let spec = made.spec().clone();
        assert_eq!(
            (spec.codec.as_str(), spec.sample_rate, spec.channels, spec.bit_depth),
            ("alac", rate, channels, u32::from(bits)),
            "{what}"
        );
        assert!((spec.duration - frames as f64 / f64::from(rate)).abs() < 1e-6, "{what}");
        let mut got = Vec::new();
        while let Some(block) = made.next_block().expect(&what) {
            let DecodedBlock::Integer(block) = block else { panic!("{what}: floats") };
            got.extend_from_slice(block);
        }
        assert_eq!(got.len(), samples.len(), "{what}");
        assert!(got == samples, "{what}: the samples differ");
    }
}

/// Silence, noise, the loudest wave there is, single clicks, a sine and the
/// lowest bits, in pieces of any length: a packet that has two of these is what
/// Windows' own encoder does not survive.
fn hostile(samples: usize, bits: u32, seed: usize) -> Vec<i32> {
    let dice = |at: usize| pattern_value(seed * 1000 + at, 32) as u32 as usize >> 8;
    let piece = 1 + dice(0) % 9000;
    let low = 32 - bits;
    let sample = |i: usize| match dice(1 + i / piece) % 7 {
        0 | 1 => 0,
        2 => (pattern_value(i, bits) as i32) << low,
        3 if i / 37 % 2 == 0 => i32::MIN,
        3 => i32::MAX >> low << low,
        4 if i % 997 == 0 => i32::MAX >> low << low,
        4 => 0,
        5 => (((i as f64 * 0.02).sin() * 2.1e9) as i32) >> low << low,
        _ => (pattern_value(i, 2) as i32) << low,
    };
    (0..samples).map(sample).collect()
}

#[test]
fn alac_survives_anything() {
    let desk = Desk::new();
    let (from, to) = (desk.path("source.wav"), desk.path("made.m4a"));
    for seed in 0..60 {
        let (channels, bits) = (1 + seed as u16 % 2, [16, 24, 32][seed / 2 % 3]);
        let samples = hostile(30_000 + 2 * seed, bits, seed);
        wav(&from, 44_100, channels, bits as u16, &samples);
        // Which compares the two.
        convert(&from, &to, Convert::Alac, &GO).unwrap_or_else(|e| panic!("{seed}: {e:?}"));
        let (made, plain) =
            (to.metadata().expect("made").len(), from.metadata().expect("wav").len());
        assert!(made < plain + 2_000, "{seed}: {made} bytes from {plain}");
    }
}

#[test]
fn an_m4a_plays_again_after_its_end() {
    let desk = Desk::new();
    let (from, to) = (desk.path("source.wav"), desk.path("made.m4a"));
    let samples = noise(2 * 60_000, 16);
    wav(&from, 44_100, 2, 16, &samples);
    convert(&from, &to, Convert::Alac, &GO).expect("converting");
    let mut made = Decoder::open(&to).expect("opening");
    let all = floats(&mut made);
    assert_eq!(all.len(), samples.len());
    for _ in 0..2 {
        assert_eq!(made.seek(0.0).expect("back to the start"), 0.0);
        assert!(floats(&mut made) == all);
    }
}

#[test]
fn alac_makes_music_smaller() {
    let desk = Desk::new();
    let (from, to) = (desk.path("source.wav"), desk.path("made.m4a"));
    wav(&from, 44_100, 2, 16, &chords(100_000, 44_100, 2, 16));
    convert(&from, &to, Convert::Alac, &GO).expect("converting");
    let share = to.metadata().expect("made").len() * 100 / from.metadata().expect("wav").len();
    assert!(share < 45, "{share} percent");
}

#[test]
fn a_lossy_file_starts_and_ends_where_its_source_does() {
    let desk = Desk::new();
    let (from, to) = (desk.path("source.wav"), desk.path("auvyrix-1.part"));
    for into in [Convert::Aac, Convert::Mp3] {
        if !can(into) {
            continue;
        }
        for (rate, made_rate, channels, bits, frames) in [
            (44_100, 44_100, 2, 16, 100_003),
            (48_000, 48_000, 1, 16, 48_000),
            (44_100, 44_100, 2, 24, 1_152 * 60),
            (96_000, 48_000, 2, 24, 200_000),
        ] {
            let what = format!("{into:?} from {rate} Hz, {channels} channels, {bits} bits");
            wav(&from, rate, channels, bits, &chords(frames, rate, channels.into(), bits.into()));
            let finish = convert(&from, &to, into, &GO).expect(&what);
            let made = desk.path(&format!("made.{}", into.extension()));
            std::fs::copy(&to, &made).expect("copying");
            if let Some(gapless) = &finish.gapless {
                crate::library::tags::write_gapless(&made, gapless).expect(&what);
            }

            // Chords have no frequency that the lower rate cannot hold, so they
            // can be written out at that rate to compare with.
            let frames = frames * made_rate as usize / rate as usize;
            let plain = desk.path("plain.wav");
            wav(&plain, made_rate, channels, 24, &chords(frames, made_rate, channels.into(), 24));
            let expected = floats(&mut Decoder::open(&plain).expect("the plain file"));

            let mut decoder = Decoder::open(&made).expect(&what);
            assert_eq!(decoder.spec().sample_rate, made_rate, "{what}");
            let seconds = frames as f64 / f64::from(made_rate);
            let declared = decoder.spec().duration;
            assert!((declared - seconds).abs() < 1e-6, "{what}: {declared} s for {seconds}");
            let got = floats(&mut decoder);
            assert_eq!(got.len(), expected.len(), "{what}");
            assert!(fidelity(&expected, &got) > 25.0, "{what}: {}", fidelity(&expected, &got));
            // The seams are where a song joins the next.
            let edge = 512 * usize::from(channels);
            let start = fidelity(&expected[..edge], &got[..edge]);
            let at = expected.len() - edge;
            let end = fidelity(&expected[at..], &got[at..]);
            assert!(start > 15.0 && end > 15.0, "{what}: {start:.1} dB, {end:.1} dB");

            // Seeking counts from the music and not from the silence before it.
            let reached = decoder.seek(seconds / 2.0).expect(&what);
            assert!((reached - seconds / 2.0).abs() < 0.1, "{what}: {reached}");
            let rest = floats(&mut decoder);
            let from = expected.len() - rest.len();
            let sought = from as f64 / f64::from(channels) / f64::from(made_rate);
            let off = (sought - reached).abs() * f64::from(made_rate);
            assert!(off < 0.5, "{what}: {off} frames from where it says it is");
            // An MP3 frame leans on the ones before it, which a jump skips.
            let steady = 4 * 1152 * usize::from(channels)..rest.len();
            let after = fidelity(&expected[from..][steady.clone()], &rest[steady]);
            assert!(after > 25.0, "{what}: {after:.1} dB after seeking");
        }
    }
}

#[test]
fn silence_can_be_converted() {
    let desk = Desk::new();
    let (from, to) = (desk.path("source.wav"), desk.path("auvyrix-1.part"));
    wav(&from, 44_100, 2, 16, &vec![0; 60_000]);
    for into in Convert::ALL.into_iter().filter(|into| can(*into)) {
        convert(&from, &to, into, &GO).unwrap_or_else(|e| panic!("{into:?}: {e:?}"));
    }
}

#[test]
fn what_cannot_be_converted_well_is_refused() {
    let desk = Desk::new();
    let (from, to) = (desk.path("source.wav"), desk.path("auvyrix-1.part"));
    let refused = |into| matches!(convert(&from, &to, into, &GO), Err(Unconverted::Failed(_)));
    wav(&from, 44_100, 4, 16, &noise(10_000, 16));
    assert!(Convert::ALL.into_iter().all(refused), "four channels");
    wav(&from, 32_000, 2, 16, &noise(10_000, 16));
    assert!(refused(Convert::Aac) && refused(Convert::Mp3), "32 kHz");
    wav(&from, 44_100, 2, 16, &[]);
    assert!(Convert::ALL.into_iter().all(refused), "nothing at all");
}

#[test]
fn a_cancelled_conversion_stops() {
    let desk = Desk::new();
    let from = desk.path("source.wav");
    wav(&from, 44_100, 2, 16, &noise(100_000, 16));
    for into in Convert::ALL.into_iter().filter(|into| can(*into)) {
        let ended = convert(&from, &desk.path("auvyrix-1.part"), into, &AtomicBool::new(true));
        assert!(matches!(ended, Err(Unconverted::Cancelled)), "{into:?}: {ended:?}");
    }
}

#[test]
fn a_file_that_differs_from_its_source_is_found_out() {
    let desk = Desk::new();
    let (a, b) = (desk.path("a.wav"), desk.path("b.wav"));
    let mut samples = noise(20_000, 16);
    wav(&a, 44_100, 2, 16, &samples);
    wav(&b, 44_100, 2, 16, &samples);
    check_same(&a, &b, &GO).expect("the same");
    wav(&b, 44_100, 2, 16, &samples[..19_998]);
    assert!(check_same(&a, &b, &GO).is_err(), "one frame short");
    samples[15_000] ^= 1 << 16;
    wav(&b, 44_100, 2, 16, &samples);
    assert!(check_same(&a, &b, &GO).is_err(), "one bit");
}

#[test]
fn a_packet_of_two_frames_is_written_bit_by_bit() {
    let samples = [0x7fff_0000, -0x8000_0000, 0x0001_0000, -0x0001_0000];
    let packet = alac::Encoder::new(2, 16).packet(&samples);
    // 001 0000 000000000000 1 00 1, 32 bits of length, four samples, 111.
    let mut bits = String::from("0010000000000000000") + "1001" + &format!("{:032b}", 2);
    bits += &format!("{:016b}{:016b}{:016b}{:016b}111", 0x7fff, 0x8000, 1, 0xffff);
    while bits.len() % 8 != 0 {
        bits.push('0');
    }
    let written: String = packet.iter().map(|byte| format!("{byte:08b}")).collect();
    assert_eq!(written, bits);
}
