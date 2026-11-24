//! Running code on the main thread, where all of the app's state lives: from another thread
//! (the keyboard's serial port, the settings file watcher), a little later (after the event
//! that asked for it has been handled), and on a timer. Built on GCD's main queue and
//! CFRunLoop timers, which run under AppKit's event loop as they do in the Swift app.

use std::cell::RefCell;
use std::ffi::c_void;
use std::time::Duration;

#[allow(non_camel_case_types)]
type dispatch_queue_t = *mut c_void;
#[allow(non_camel_case_types)]
type dispatch_time_t = u64;

#[repr(C)]
struct CFRunLoopTimerContext {
    version: isize,
    info: *mut c_void,
    retain: *const c_void,
    release: *const c_void,
    copy_description: *const c_void,
}

extern "C" {
    static _dispatch_main_q: c_void;
    fn dispatch_async_f(queue: dispatch_queue_t, context: *mut c_void, work: extern "C" fn(*mut c_void));
    fn dispatch_after_f(
        when: dispatch_time_t,
        queue: dispatch_queue_t,
        context: *mut c_void,
        work: extern "C" fn(*mut c_void),
    );
    fn dispatch_time(when: dispatch_time_t, delta: i64) -> dispatch_time_t;
    fn pthread_main_np() -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFRunLoopCommonModes: *const c_void;
    fn CFRunLoopGetMain() -> *mut c_void;
    fn CFAbsoluteTimeGetCurrent() -> f64;
    fn CFRunLoopTimerCreate(
        allocator: *const c_void,
        fire_date: f64,
        interval: f64,
        flags: u64,
        order: isize,
        callout: extern "C" fn(*mut c_void, *mut c_void),
        context: *mut CFRunLoopTimerContext,
    ) -> *mut c_void;
    fn CFRunLoopAddTimer(rl: *mut c_void, timer: *mut c_void, mode: *const c_void);
    fn CFRunLoopTimerInvalidate(timer: *mut c_void);
    fn CFRelease(cf: *const c_void);
}

fn main_queue() -> dispatch_queue_t {
    // SAFETY: _dispatch_main_q is the main queue object libdispatch exports for this purpose.
    unsafe { &_dispatch_main_q as *const c_void as dispatch_queue_t }
}

pub fn is_main_thread() -> bool {
    // SAFETY: plain query with no arguments.
    unsafe { pthread_main_np() != 0 }
}

type Job = Box<dyn FnOnce()>;

extern "C" fn run_job(ctx: *mut c_void) {
    // SAFETY: ctx is the Box<Job> leaked by `enqueue`, run exactly once.
    let job = unsafe { Box::from_raw(ctx as *mut Job) };
    // A panic must not unwind into libdispatch.
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
        helper_core::log::log("internal error: a main-thread task panicked");
    }
}

fn enqueue(job: Job, delay: Option<Duration>) {
    let ctx = Box::into_raw(Box::new(job)) as *mut c_void;
    // SAFETY: the main queue lives for the whole process; run_job frees ctx.
    unsafe {
        match delay {
            None => dispatch_async_f(main_queue(), ctx, run_job),
            Some(d) => {
                let when = dispatch_time(
                    0, /* DISPATCH_TIME_NOW */
                    d.as_nanos().min(i64::MAX as u128) as i64,
                );
                dispatch_after_f(when, main_queue(), ctx, run_job)
            }
        }
    }
}

/// Runs `f` on the main thread, soon. Callable from any thread.
pub fn run_on_main(f: impl FnOnce() + Send + 'static) {
    enqueue(Box::new(f), None);
}

/// Runs `f` on the main thread after the current event has been handled. Main thread only,
/// so `f` may hold main-thread-only values.
pub fn defer(f: impl FnOnce() + 'static) {
    assert!(is_main_thread(), "mainq::defer off the main thread");
    enqueue(Box::new(f), None);
}

/// Runs `f` on the main thread after `delay`. Main thread only.
pub fn after(delay: Duration, f: impl FnOnce() + 'static) {
    assert!(is_main_thread(), "mainq::after off the main thread");
    enqueue(Box::new(f), Some(delay));
}

/// A repeating timer on the main run loop, in the common modes, so it keeps firing while a
/// menu is open or a window is being resized. Stops when dropped.
pub struct Timer {
    timer: *mut c_void,
    info: *mut RefCell<Box<dyn FnMut()>>,
}

extern "C" fn fire(_timer: *mut c_void, info: *mut c_void) {
    // SAFETY: info is the boxed callback owned by the Timer, which invalidates the timer
    // before freeing it.
    let cb = unsafe { &*(info as *const RefCell<Box<dyn FnMut()>>) };
    // A timer can't fire inside its own callback; skip rather than panic if it somehow does.
    if let Ok(mut f) = cb.try_borrow_mut() {
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(&mut *f)).is_err() {
            helper_core::log::log("internal error: a timer callback panicked");
        }
    }
}

impl Timer {
    pub fn repeating(interval: Duration, f: impl FnMut() + 'static) -> Timer {
        assert!(is_main_thread(), "mainq::Timer off the main thread");
        let info = Box::into_raw(Box::new(RefCell::new(Box::new(f) as Box<dyn FnMut()>)));
        let mut ctx = CFRunLoopTimerContext {
            version: 0,
            info: info as *mut c_void,
            retain: std::ptr::null(),
            release: std::ptr::null(),
            copy_description: std::ptr::null(),
        };
        let secs = interval.as_secs_f64();
        // SAFETY: standard CFRunLoopTimer creation; the context is copied by CF, and `info`
        // stays valid until Drop invalidates the timer.
        let timer = unsafe {
            let t = CFRunLoopTimerCreate(
                std::ptr::null(),
                CFAbsoluteTimeGetCurrent() + secs,
                secs,
                0,
                0,
                fire,
                &mut ctx,
            );
            CFRunLoopAddTimer(CFRunLoopGetMain(), t, kCFRunLoopCommonModes);
            t
        };
        Timer { timer, info }
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        // SAFETY: invalidating first means `fire` can't run again. If the timer is being
        // dropped from inside its own callback, the callback is still running, so the box is
        // freed after the current event instead.
        unsafe {
            CFRunLoopTimerInvalidate(self.timer);
            CFRelease(self.timer);
            let info = self.info;
            if (*info).try_borrow_mut().is_ok() {
                drop(Box::from_raw(info));
            } else {
                let addr = info as usize;
                defer(move || drop(Box::from_raw(addr as *mut RefCell<Box<dyn FnMut()>>)));
            }
        }
    }
}
