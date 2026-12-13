//! global.rs — `Global<T>`: a variable the whole kernel can see and change
//!
//! C lets any function change a global variable whenever it likes. Rust is
//! stricter: a plain `static` can't change at all, and a `static mut` may only be
//! touched inside `unsafe`, because in general two threads (or an interrupt) could
//! use it at the same moment, and that is a "data race": undefined behaviour.
//!
//! Heniek is simpler than "in general":
//!   - it runs on ONE core (cpu/boot.rs parks all the others), and
//!   - the kernel is never interrupted: interrupts stay masked while the kernel
//!     runs, and only a user program can be interrupted (kernel/idle.rs).
//! So two pieces of kernel code never run at the same time, and a global can't be
//! raced. `Global<T>` writes that argument down once, here, instead of an
//! `unsafe` at every use.
//!
//! How to use it:
//!
//! ```text
//! static COUNTER: Global<u32> = Global::new(0);
//! COUNTER.set(COUNTER.get() + 1);         // small Copy values: get and set
//! SCREEN.with(|screen| screen.column = 0); // bigger ones: borrow inside a closure
//! ```
//!
//! The one rule left for us: don't call `with` on a global from inside another
//! `with` on the SAME global (that would be two `&mut` to one value). The code
//! that could do that (a panic while drawing on the screen) guards against it
//! with a separate flag (drivers/screen.rs, `BUSY`).
//!
//! Read next: lib/mmio.rs.

use core::cell::UnsafeCell;

/// A value shared by the whole (single-core, never-interrupted) kernel.
pub struct Global<T>(UnsafeCell<T>);

// SAFETY: see the file comment. One core, and no interrupts in the kernel, so
// no two accesses ever overlap. ("Sync" is Rust's word for "may be shared
// between threads"; a `static` must be Sync.)
unsafe impl<T> Sync for Global<T> {}

impl<T> Global<T> {
    /// A global with this starting value. `const`, so it can initialize a `static`.
    pub const fn new(value: T) -> Self {
        Global(UnsafeCell::new(value))
    }

    /// Run `f` with the value borrowed mutably, and return what `f` returns.
    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        // SAFETY: nothing else uses the value while `f` runs (file comment).
        f(unsafe { &mut *self.0.get() })
    }

    /// The value's address, for the rare place that needs a raw pointer (the
    /// GPU's mailbox message, the page tables' own addresses).
    pub fn as_ptr(&self) -> *mut T {
        self.0.get()
    }
}

impl<T: Copy> Global<T> {
    /// A copy of the value.
    pub fn get(&self) -> T {
        // SAFETY: as in `with`.
        unsafe { *self.0.get() }
    }

    /// Replace the value.
    pub fn set(&self, value: T) {
        // SAFETY: as in `with`.
        unsafe { *self.0.get() = value }
    }
}
