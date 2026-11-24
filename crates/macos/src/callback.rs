//! Shared plumbing for callbacks that C code calls: panics stop here (unwinding into C is
//! undefined behaviour), and a few checks about threads.

use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};

use crate::log::log;

/// Runs `f`, returning `fallback` if it panics. The panic message has already gone to
/// stderr through the panic hook; the log says which callback it was.
pub(crate) fn guarded<R>(what: &str, fallback: R, f: impl FnOnce() -> R) -> R {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(_) => {
            log(&format!("{what}: a callback panicked; carrying on"));
            fallback
        }
    }
}

/// Whether this is the process's main thread.
pub(crate) fn is_main_thread() -> bool {
    // SAFETY: no arguments, no side effects.
    unsafe { libc::pthread_main_np() != 0 }
}

/// Panics unless called on the main thread (the types that use it deliver callbacks
/// through the main run loop and keep main-thread-only state).
pub(crate) fn assert_main_thread(what: &str) {
    assert!(is_main_thread(), "{what} must be used on the main thread");
}

extern "C" {
    static _dispatch_main_q: u8;
    fn dispatch_async_f(queue: *const c_void, context: *mut c_void, work: extern "C" fn(*mut c_void));
}

/// Runs `f` on the main thread, later (through the main dispatch queue, which the main run
/// loop drains). Safe to call from any thread.
pub fn on_main_thread(f: impl FnOnce() + Send + 'static) {
    let boxed: Box<Box<dyn FnOnce() + Send>> = Box::new(Box::new(f));
    extern "C" fn run(ctx: *mut c_void) {
        // SAFETY: ctx is the Box leaked below, handed over exactly once.
        let f = unsafe { Box::from_raw(ctx as *mut Box<dyn FnOnce() + Send>) };
        guarded("main-thread task", (), *f);
    }
    // SAFETY: _dispatch_main_q is libdispatch's main queue object (what dispatch_get_main_queue
    // returns); the context is a leaked box that `run` takes back.
    unsafe {
        dispatch_async_f(
            &_dispatch_main_q as *const u8 as *const c_void,
            Box::into_raw(boxed) as *mut c_void,
            run,
        )
    };
}
