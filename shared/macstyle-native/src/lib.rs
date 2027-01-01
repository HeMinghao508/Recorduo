//! MacStyle UI Native for Windows. The host supplies a Direct3D surface and
//! dispatches actions identified by the hit list returned from each frame.
//! Control identifiers are opaque. Business rules and localization belong to the host.
pub mod access;
pub mod drawer;
pub mod extras;
pub mod ink;
mod kit;
pub mod layout;
pub mod modal;
pub mod palette;
pub mod picture;
pub mod popup;
pub mod range;
pub mod scroll;
pub use access::{Kind, Label};
pub use ink::Ink;
pub use kit::*;
pub use layout::R;
pub use macstyle_skia as skia;
pub use scroll::Wheel;
pub use serde_json::Value;

#[cfg(feature = "window")]
pub mod window;
