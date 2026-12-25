//! The volume control of a Windows audio endpoint.
//!
//! Bit-perfect mode sends every sample as it left the file, so the level has
//! to be set somewhere else. This is the somewhere else: the same control the
//! Windows volume keys turn, which on hardware that has one acts after the
//! samples have been handed over.
//!
//! **Only a hardware control is ever returned.** Where the hardware has none,
//! Windows scales the samples in its mixer instead, which exclusive mode
//! bypasses: turning that control would do nothing at all, and the music would
//! play at full level whatever the slider said.
//!
//! Lives on the engine thread, like the sink. Nothing here is called from the
//! output callback.

use wasapi::{DeviceEnumerator, Direction};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::ENDPOINT_HARDWARE_SUPPORT_VOLUME;
use windows::Win32::System::Com::CLSCTX_ALL;

use super::{shifted_db, DeviceLevel};

pub struct EndpointVolume {
    control: IAudioEndpointVolume,
    id: String,
}

impl EndpointVolume {
    /// The hardware volume of endpoint `id`, or of the system default.
    pub fn open(id: Option<&str>) -> Option<Self> {
        super::exclusive::ensure_com();
        let enumerator = DeviceEnumerator::new().ok()?;
        let device = match id {
            Some(id) => enumerator.get_device(id).ok()?,
            None => enumerator.get_default_device(Direction::Render).ok()?,
        };
        let id = device.get_id().ok()?;
        // SAFETY: a live IMMDevice on the thread that made it, and no
        // activation parameters, which this interface does not take.
        let control: IAudioEndpointVolume =
            unsafe { device.as_immdevice().Activate(CLSCTX_ALL, None) }.ok()?;
        // SAFETY: plain getter on the interface just activated.
        let support = unsafe { control.QueryHardwareSupport() }.ok()?;
        if support & ENDPOINT_HARDWARE_SUPPORT_VOLUME == 0 {
            tracing::info!("the output device has no volume control of its own");
            return None;
        }
        Some(Self { control, id })
    }

    fn set_muted(&self, muted: bool) {
        // SAFETY: a null event context is documented as "none".
        if let Err(e) = unsafe { self.control.SetMute(muted, std::ptr::null()) } {
            tracing::warn!(error = %e, "could not change the device's mute");
        }
    }
}

impl DeviceLevel for EndpointVolume {
    fn id(&self) -> &str {
        &self.id
    }

    fn level(&self) -> Option<f32> {
        // SAFETY: plain getters. They fail once the device is gone.
        let (muted, level) =
            unsafe { (self.control.GetMute().ok()?, self.control.GetMasterVolumeLevelScalar()) };
        Some(if muted.as_bool() { 0.0 } else { level.ok()? })
    }

    fn set_level(&mut self, level: f32) {
        // The lowest step is quiet rather than silent on many devices.
        if level <= 0.0 {
            self.set_muted(true);
            return;
        }
        // The level first: unmuting first would sound at the old one.
        // SAFETY: the range is enforced here, and a null context means none.
        let set = unsafe {
            self.control.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null())
        };
        match set {
            Ok(()) => self.set_muted(false),
            Err(e) => tracing::warn!(error = %e, "could not change the device's volume"),
        }
    }

    fn shift_db(&mut self, by: f32) {
        let (mut min, mut max, mut step) = (0.0, 0.0, 0.0);
        // SAFETY: the pointers are to locals that outlive the calls, and the
        // level written is inside the range just read.
        let shifted = unsafe {
            self.control
                .GetVolumeRange(&raw mut min, &raw mut max, &raw mut step)
                .and_then(|()| self.control.GetMasterVolumeLevel())
                .and_then(|now| {
                    let level = shifted_db(now, by, min, max);
                    self.control.SetMasterVolumeLevel(level, std::ptr::null())
                })
        };
        if let Err(e) = shifted {
            tracing::warn!(error = %e, "could not move the device's volume");
        }
    }
}
