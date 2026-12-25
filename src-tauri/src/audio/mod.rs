//! Audio engine.
//!
//! See `docs/architecture.md` for the threading model. The short version: the
//! engine thread decodes and processes, the output callback only copies, and
//! [`ring`] is the only thing between them.

#[cfg(test)]
pub mod alloc_audit;
pub mod decoder;
pub mod dither;
pub mod dsp;
pub mod engine;
pub mod meter;
pub mod output;
pub mod resample;
pub mod ring;
pub mod scope;
