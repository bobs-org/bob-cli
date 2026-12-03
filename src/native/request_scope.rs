//! Thread-local request-scope depth for capture-batch caches.
//!
//! Capture's `RequestScope` guard owns this counter. Resolver, Tasks
//! settings, and theme catalog caches may serve or store a shared value
//! only while the depth is greater than zero.

use std::cell::Cell;

thread_local! {
    static DEPTH: Cell<usize> = const { Cell::new(0) };
}

pub(crate) fn is_active() -> bool {
    DEPTH.with(|depth| depth.get() > 0)
}

pub(crate) fn enter() -> usize {
    DEPTH.with(|depth| {
        let next = depth.get().saturating_add(1);
        depth.set(next);
        next
    })
}

pub(crate) fn exit() -> usize {
    DEPTH.with(|depth| {
        let next = depth.get().saturating_sub(1);
        depth.set(next);
        next
    })
}
