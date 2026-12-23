//! Windows' own encoders for AAC and MP3, through Media Foundation.
//!
//! The library is looked up while the app runs and not linked. The editions of
//! Windows sold without media features do not have it, and an app linked to it
//! would not start there. Here it only means that nothing can be converted.

use std::path::Path;

use super::Convert;

/// Interleaved little-endian integers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pcm {
    pub rate: u32,
    pub channels: u32,
    pub bits: u32,
}

#[cfg(not(windows))]
pub use elsewhere::{can_make, Writer};
#[cfg(windows)]
pub use media_foundation::{can_make, Writer};

#[cfg(windows)]
mod media_foundation {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::OnceLock;

    use windows::core::{s, w, Error, Interface, Result, GUID, HRESULT, PCSTR, PCWSTR};
    use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL, HMODULE};
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::CoIncrementMTAUsage;
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };

    use super::{Convert, Path, Pcm};

    /// Where a function puts the interface it made.
    type Out = *mut *mut c_void;

    /// The functions used, with the signatures Windows' headers give them.
    struct Api {
        startup: unsafe extern "system" fn(u32, u32) -> HRESULT,
        media_type: unsafe extern "system" fn(Out) -> HRESULT,
        attributes: unsafe extern "system" fn(Out, u32) -> HRESULT,
        buffer: unsafe extern "system" fn(u32, Out) -> HRESULT,
        sample: unsafe extern "system" fn(Out) -> HRESULT,
        writer: unsafe extern "system" fn(PCWSTR, *mut c_void, *mut c_void, Out) -> HRESULT,
        types: unsafe extern "system" fn(*const GUID, u32, *mut c_void, Out) -> HRESULT,
    }

    impl Api {
        /// Media Foundation, started. It is not stopped again: it works on threads
        /// of its own, which may still be busy with a file that was given up.
        fn get() -> Result<&'static Self> {
            static API: OnceLock<Option<Api>> = OnceLock::new();
            API.get_or_init(|| Self::load().filter(|api| api.start().is_ok()))
                .as_ref()
                .ok_or_else(|| Error::from(E_NOTIMPL))
        }

        fn start(&self) -> Result<()> {
            // SAFETY: neither call has a condition. The first keeps COM's shared
            // apartment going, to which every thread belongs that has not chosen
            // one, so no thread has to be set up for this and put back.
            unsafe {
                CoIncrementMTAUsage()?;
                (self.startup)(MF_VERSION, MFSTARTUP_LITE).ok()
            }
        }

        fn load() -> Option<Self> {
            // SAFETY: each name is a static string, and only the system folder is
            // searched. The libraries are never let go, so the functions stay.
            let library =
                |name| unsafe { LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok();
            let platform = library(w!("mfplat.dll"))?;
            let writer = library(w!("mfreadwrite.dll"))?;
            let transcode = library(w!("mf.dll"))?;
            // SAFETY: `find` returns the address of the function of that name, and
            // each field has the type `mfapi.h`, `mfreadwrite.h` or `mfidl.h`
            // gives that function.
            unsafe {
                Some(Self {
                    startup: find(platform, s!("MFStartup"))?,
                    media_type: find(platform, s!("MFCreateMediaType"))?,
                    attributes: find(platform, s!("MFCreateAttributes"))?,
                    buffer: find(platform, s!("MFCreateMemoryBuffer"))?,
                    sample: find(platform, s!("MFCreateSample"))?,
                    writer: find(writer, s!("MFCreateSinkWriterFromURL"))?,
                    types: find(transcode, s!("MFTranscodeGetAudioOutputAvailableTypes"))?,
                })
            }
        }
    }

    /// The function called `name`, as an `F`.
    ///
    /// # Safety
    /// `F` must be a function pointer with the signature of that function.
    unsafe fn find<F>(library: HMODULE, name: PCSTR) -> Option<F> {
        const { assert!(size_of::<F>() == size_of::<usize>()) };
        // SAFETY: `library` is loaded and `name` is a static string.
        let found = unsafe { GetProcAddress(library, name) }?;
        // SAFETY: both are function pointers, of one size as asserted above, and
        // the caller answers for the signature.
        Some(unsafe { std::mem::transmute_copy(&found) })
    }

    /// The interface that `call` makes.
    fn made<T: Interface>(call: impl FnOnce(Out) -> HRESULT) -> Result<T> {
        let mut raw = std::ptr::null_mut();
        call(&mut raw).ok()?;
        if raw.is_null() {
            return Err(Error::from(E_FAIL));
        }
        // SAFETY: the call succeeded, so `raw` is an interface that is now ours.
        // Every caller names the type its function is documented to make.
        Ok(unsafe { T::from_raw(raw) })
    }

    impl Api {
        /// Every form in which `convert` can be written.
        fn types(&self, convert: Convert) -> Result<Vec<IMFMediaType>> {
            let kind = match convert {
                Convert::Alac => return Err(Error::from(E_NOTIMPL)),
                Convert::Aac => MFAudioFormat_AAC,
                Convert::Mp3 => MFAudioFormat_MP3,
            };
            let flags = MFT_ENUM_FLAG_ALL.0 as u32;
            // SAFETY: `kind` outlives the call, and no codec settings is allowed.
            let list: IMFCollection =
                made(|out| unsafe { (self.types)(&kind, flags, std::ptr::null_mut(), out) })?;
            // SAFETY: plain calls on a live interface, within its count.
            unsafe { (0..list.GetElementCount()?).map(|at| list.GetElement(at)?.cast()).collect() }
        }

        /// The form that fits `pcm`, at the bitrate wanted or the next below.
        fn output_type(&self, convert: Convert, pcm: Pcm) -> Result<IMFMediaType> {
            let kbps = |kind: &IMFMediaType| {
                number(kind, &MF_MT_AUDIO_AVG_BYTES_PER_SECOND).saturating_mul(8) / 1000
            };
            let fits = |kind: &IMFMediaType| {
                number(kind, &MF_MT_AUDIO_SAMPLES_PER_SECOND) == pcm.rate
                    && number(kind, &MF_MT_AUDIO_NUM_CHANNELS) == pcm.channels
                    // Fewer for one channel, for which they are plenty.
                    && (LEAST_KBPS * pcm.channels / 2..=convert.kbps().unwrap_or(0))
                        .contains(&kbps(kind))
                    // Bare AAC and not the kinds that carry headers of their own.
                    && number(kind, &MF_MT_AAC_PAYLOAD_TYPE) == 0
            };
            let types = self.types(convert)?.into_iter().filter(fits);
            types.max_by_key(kbps).ok_or_else(|| Error::from(MF_E_INVALIDMEDIATYPE))
        }

        fn input_type(&self, pcm: Pcm) -> Result<IMFMediaType> {
            // SAFETY: the function makes an `IMFMediaType`.
            let kind: IMFMediaType = made(|out| unsafe { (self.media_type)(out) })?;
            let frame = pcm.channels * pcm.bits / 8;
            // SAFETY: plain calls on a live interface; the GUIDs are static.
            unsafe {
                kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                kind.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
                kind.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, pcm.rate)?;
                kind.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, pcm.channels)?;
                kind.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, pcm.bits)?;
                kind.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, frame)?;
                kind.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, pcm.rate * frame)?;
                kind.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
            }
            Ok(kind)
        }
    }

    /// Below this, for two channels, Windows' AAC encoder cuts off what an adult
    /// can hear.
    const LEAST_KBPS: u32 = 192;

    fn number(kind: &IMFMediaType, key: &GUID) -> u32 {
        // SAFETY: a plain call on a live interface.
        unsafe { kind.GetUINT32(key) }.unwrap_or(0)
    }

    /// Whether there is an encoder for the most ordinary music.
    pub fn can_make(convert: Convert) -> bool {
        let cd = Pcm { rate: 44_100, channels: 2, bits: 16 };
        let found = Api::get().and_then(|api| api.output_type(convert, cd));
        if let Err(e) = &found {
            tracing::debug!(?convert, error = %e, "no encoder");
        }
        found.is_ok()
    }

    /// A file being encoded.
    pub struct Writer {
        api: &'static Api,
        writer: IMFSinkWriter,
        stream: u32,
        pcm: Pcm,
        /// Frames written.
        frames: u64,
    }

    impl Writer {
        pub fn create(path: &Path, convert: Convert, pcm: Pcm) -> Result<Self> {
            let api = Api::get()?;
            let container = match convert {
                Convert::Alac | Convert::Aac => MFTranscodeContainerType_MPEG4,
                Convert::Mp3 => MFTranscodeContainerType_MP3,
            };
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
            // SAFETY: the function makes an `IMFAttributes`.
            let settings: IMFAttributes = made(|out| unsafe { (api.attributes)(out, 2) })?;
            // SAFETY: plain calls on live interfaces. `wide` is NUL-terminated,
            // and it and `settings` outlive the call that is given them.
            let writer: IMFSinkWriter = unsafe {
                // The name of the file does not say what it will be.
                settings.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &container)?;
                settings.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
                let name = PCWSTR(wide.as_ptr());
                let none = std::ptr::null_mut();
                made(|out| (api.writer)(name, none, settings.as_raw(), out))?
            };
            let (output, input) = (api.output_type(convert, pcm)?, api.input_type(pcm)?);
            // SAFETY: plain calls on live interfaces.
            let stream = unsafe {
                let stream = writer.AddStream(&output)?;
                writer.SetInputMediaType(stream, &input, None)?;
                writer.BeginWriting()?;
                stream
            };
            Ok(Self { api, writer, stream, pcm, frames: 0 })
        }

        /// Encode whole frames.
        pub fn write(&mut self, bytes: &[u8]) -> Result<()> {
            if bytes.is_empty() {
                return Ok(());
            }
            let len = u32::try_from(bytes.len()).map_err(|_| Error::from(E_FAIL))?;
            let frames = u64::from(len / (self.pcm.channels * self.pcm.bits / 8));
            // In units of 100 ns.
            let time =
                |frame: u64| (u128::from(frame) * 10_000_000 / u128::from(self.pcm.rate)) as i64;
            let (from, to) = (time(self.frames), time(self.frames + frames));
            // SAFETY: the functions make the interfaces named.
            let (buffer, sample): (IMFMediaBuffer, IMFSample) = (
                made(|out| unsafe { (self.api.buffer)(len, out) })?,
                made(|out| unsafe { (self.api.sample)(out) })?,
            );
            // SAFETY: the buffer was made with room for `len` bytes, `Lock` gives
            // the address of the first, and it is not used after `Unlock`. The
            // rest are plain calls on live interfaces.
            unsafe {
                let mut room = std::ptr::null_mut();
                buffer.Lock(&mut room, None, None)?;
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), room, bytes.len());
                buffer.Unlock()?;
                buffer.SetCurrentLength(len)?;
                sample.AddBuffer(&buffer)?;
                sample.SetSampleTime(from)?;
                sample.SetSampleDuration(to - from)?;
                self.writer.WriteSample(self.stream, &sample)?;
            }
            self.frames += frames;
            Ok(())
        }

        /// Write what is left and close the file.
        pub fn finish(self) -> Result<()> {
            // SAFETY: a plain call on a live interface.
            unsafe { self.writer.Finalize() }
        }
    }
}

#[cfg(not(windows))]
mod elsewhere {
    use super::{Convert, Path, Pcm};

    pub fn can_make(_: Convert) -> bool {
        false
    }

    /// Never made.
    pub struct Writer;

    impl Writer {
        pub fn create(_: &Path, _: Convert, _: Pcm) -> Result<Self, String> {
            Err("there is no encoder on this system".into())
        }

        pub fn write(&mut self, _: &[u8]) -> Result<(), String> {
            Ok(())
        }

        pub fn finish(self) -> Result<(), String> {
            Ok(())
        }
    }
}
