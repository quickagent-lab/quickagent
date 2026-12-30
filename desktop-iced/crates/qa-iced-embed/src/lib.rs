//! `iced-embed-v1` — Zero-window embedded native Iced plugin protocol for QuickAgent.
//!
//! - Host side (`host::EmbedHost`): spawns any plugin binary supporting `--embed-stdio`,
//!   forwards pointer/keyboard/IME/resize/theme events over `stdin` (NDJSON), and receives
//!   binary `QAEM` RGBA frames + JSON control packets over `stdout`.
//! - Plugin side (`runtime::run_embedded`, behind `feature = "plugin-runtime"`): drives any
//!   standard Iced 0.14 app offscreen via `iced::advanced::renderer::Headless` (`wgpu` with
//!   automatic `tiny-skia` CPU fallback) so plugins render seamlessly inside QuickAgent's
//!   workspace canvas while inheriting QuickAgent's right-side AI chat panel.

pub mod host;
pub mod protocol;
#[cfg(feature = "plugin-runtime")]
pub mod runtime;

pub use host::{EmbedHost, EmbedHostStatus};
pub use protocol::{
    EMBED_PROTOCOL_V1, EmbeddedCursor, EmbeddedFrame, HostEvent, PluginControl,
};
