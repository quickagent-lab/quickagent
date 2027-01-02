//! Independent Read-Only Observer Agent module.
//!
//! Separated from Blueprint Knowledge Graph: owns the read-only Observer prompt &
//! library filter (`prompt`), SQLite panoramic session X-ray (`dossier`), kernel
//! daemon / goal proxy / watchdog (`daemon`), and HTTP control plane (`routes`).

pub(crate) mod daemon;
pub(crate) mod dossier;
pub(crate) mod prompt;
pub(crate) mod routes;
#[cfg(test)]
mod tests;

pub(crate) use prompt::{
    OBSERVER_MAX_ROUNDS, OBSERVER_WRAP_UP_STEP, build_system_prompt, filter_libraries,
    is_observer_session, watched_task,
};
