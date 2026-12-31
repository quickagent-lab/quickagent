// Copyright (c) 2026 hahaliangchen (QuickAgent)
// SPDX-License-Identifier: Apache-2.0
// Original repository: https://github.com/quickagent-lab/quickagent

use super::Program;
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

pub(super) const SOURCE: &str = include_str!("prelude.js");
pub(super) fn hash() -> String {
    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| format!("{:x}", Sha256::digest(SOURCE.as_bytes())))
        .clone()
}
pub(super) fn program() -> &'static Program {
    static PROGRAM: OnceLock<Program> = OnceLock::new();
    PROGRAM.get_or_init(|| super::compiler::compile_prelude().expect("valid internal prelude"))
}
