//! Thin desktop facade over `qa_iced_kernel` and `qa_iced_state::kernel_db`.

#[cfg(test)]
mod tests;

pub(crate) mod app_update_hooks;
pub(crate) mod hub;
pub(crate) mod hub_drive;
pub(crate) mod hub_file_relay;
pub(crate) mod hub_longshot;
pub(crate) mod hub_remote;
pub(crate) mod hub_screenshot;
pub(crate) mod hub_share;
pub(crate) mod hub_voice;

pub use qa_iced_kernel::*;
pub use qa_iced_state::kernel_db::*;
