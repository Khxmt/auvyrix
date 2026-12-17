//! Operating-system integration.
//!
//! Everything here talks to Windows on the main thread about the window itself
//! — never about audio. The audio path's OS work lives in `audio::output`.

pub mod effects;
pub mod picker;
pub mod tray;
pub mod window;
