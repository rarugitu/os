//! lib/mod.rs — small helpers shared by the kernel, the shell and the EFI loader
//!
//! The kernel includes all of them through this file; the shell and the EFI
//! loader pick the single files they need (user/main.rs, efi/loader.rs). Each
//! file is compiled into every program that uses it: there is no shared library.
//!
//! Read next: lib/global.rs.

pub mod font;
pub mod global;
pub mod mmio;
