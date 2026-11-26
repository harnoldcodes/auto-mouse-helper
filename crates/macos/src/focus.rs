//! The keyboard's Focus serial port (the connection Bazecor uses). All I/O runs on one
//! thread, one command at a time: write the command, read until the reply's closing "."
//! line. Commands are queued without waiting on the caller; replies to queries come back on
//! the I/O thread.

use std::ffi::{c_char, CStr, CString};
use std::path::Path;
use std::ptr;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::callback::guarded;
use crate::cf;
use crate::iokit::*;
use crate::log::log;

/// The Focus port's state (defined in helper-core, so the keyboard model can use it too).
pub use helper_core::FocusStatus;

type Job = Box<dyn FnOnce(&mut Port) + Send>;

/// The keyboard's Focus serial port, driven from its own I/O thread. Every method only
/// queues work and returns (except [`Focus::wait_for_pending`]); the queue runs in order.
pub struct Focus {
    jobs: Sender<Job>,
    status: Arc<Mutex<FocusStatus>>,
}

impl Focus {
    /// Starts the I/O thread. `on_status` runs on that thread whenever the status changes
    /// (the port opens, closes or pauses); forward it to the main thread from there.
    pub fn new(on_status: Box<dyn Fn(FocusStatus) + Send>) -> Focus {
        let status = Arc::new(Mutex::new(FocusStatus::NotFound));
        let (jobs, rx) = mpsc::channel::<Job>();
        let mut port = Port {
            fd: -1,
            paused: false,
            last_search: None,
            vendor_id: 0x35ef,
            product_ids: vec![0x0010, 0x0012],
            current_path: String::new(),
            buf: vec![0; 65536],
            status: status.clone(),
            on_status,
        };
        thread::Builder::new()
            .name("focus".into())
            .spawn(move || {
                // As high as the main thread, as the Swift app's GCD queue was (it ran at the
                // QoS of the main thread that queued the work): a layer switch goes out as soon
                // as it's queued, on a performance core, instead of waiting at default QoS.
                // SAFETY: sets this thread's own QoS class; no pointers involved.
                unsafe {
                    libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
                }
                for job in rx {
                    guarded("focus", (), || job(&mut port));
                }
            })
            .expect("can't start the Focus thread");
        Focus { jobs, status }
    }

    fn run(&self, job: impl FnOnce(&mut Port) + Send + 'static) {
        // Fails only if the thread has gone, and then there's nothing to do.
        let _ = self.jobs.send(Box::new(job));
    }

    /// Which keyboard to look for. Changing it closes the port and searches again.
    pub fn configure(&self, vendor_id: u32, product_ids: Vec<u32>) {
        self.run(move |p| {
            let changed = vendor_id != p.vendor_id || product_ids != p.product_ids;
            p.vendor_id = vendor_id;
            p.product_ids = product_ids;
            if changed {
                p.close("keyboard settings changed");
                p.last_search = None;
            }
        });
    }

    /// Lets go of the port (another app needs it), or takes it back. `reason` goes in the
    /// log line about closing.
    pub fn set_paused(&self, paused: bool, reason: &str) {
        let reason = reason.to_string();
        self.run(move |p| {
            if paused == p.paused {
                return;
            }
            p.paused = paused;
            if paused {
                p.close(&reason);
            } else {
                p.last_search = None;
                p.open();
            }
            p.publish();
        });
    }

    /// At most once a second: look for the keyboard if the port isn't open, and notice when
    /// it has been unplugged if it is (nothing else would until the next command fails).
    pub fn search_if_needed(&self) {
        self.run(|p| {
            if p.last_search.is_some_and(|t| t.elapsed() <= Duration::from_secs(1)) {
                return;
            }
            if p.fd >= 0 {
                p.last_search = Some(Instant::now());
                if !Path::new(&p.current_path).exists() {
                    p.close("unplugged");
                }
            } else if !p.paused {
                p.open();
            }
        });
    }

    /// Blocks until every command queued so far has been answered (on quit, so the last
    /// layer switch reaches the keyboard).
    pub fn wait_for_pending(&self) {
        let (tx, rx) = mpsc::channel::<()>();
        self.run(move |_| {
            let _ = tx.send(());
        });
        let _ = rx.recv();
    }

    /// Sends a command without waiting for the reply (1 second timeout). With a detailed
    /// log, logs how long it waited in the queue and for the keyboard's reply.
    pub fn send(&self, cmd: &str) {
        let cmd = cmd.to_string();
        let queued = Instant::now();
        self.run(move |p| {
            let started = Instant::now();
            let r = p.transact(&cmd, 1.0);
            helper_core::log::vlog(|| {
                format!(
                    "focus: '{}' {} after {:.1} ms in the queue, {:.1} ms on the wire",
                    prefix40(&cmd),
                    if r.is_some() { "answered" } else { "not answered" },
                    (started - queued).as_secs_f64() * 1000.0,
                    started.elapsed().as_secs_f64() * 1000.0
                )
            });
        });
    }

    /// Sends a command; `done` gets the reply (None: no port, or no reply in time). `done`
    /// runs on the I/O thread.
    pub fn query(&self, cmd: &str, timeout_secs: f64, done: Box<dyn FnOnce(Option<String>) + Send>) {
        let cmd = cmd.to_string();
        self.run(move |p| {
            let r = p.transact(&cmd, timeout_secs);
            done(r);
        });
    }

    /// The last status published (what `on_status` was last called with).
    pub fn status(&self) -> FocusStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or(FocusStatus::NotFound)
    }
}

/// The callout device (/dev/cu.*) of the serial interface whose USB device has these IDs.
/// Only looks in the I/O Registry; nothing is opened.
pub fn find_port(vendor_id: u32, product_ids: &[u32]) -> Option<String> {
    // SAFETY: a NUL-terminated class name; returns a +1 dictionary (or null).
    let matching = unsafe { IOServiceMatching(c"IOSerialBSDClient".as_ptr()) };
    if matching.is_null() {
        return None;
    }
    let mut iter: IoObject = 0;
    // SAFETY: the call consumes the dictionary reference; `iter` receives a +1 iterator.
    if unsafe { IOServiceGetMatchingServices(MAIN_PORT_DEFAULT, matching, &mut iter) } != KERN_SUCCESS {
        return None;
    }
    let iter = Object(iter);
    let vid_key = cf::string("idVendor");
    let pid_key = cf::string("idProduct");
    let path_key = cf::string("IOCalloutDevice");
    let plane = SERVICE_PLANE.as_ptr() as *const c_char;
    while let Some(svc) = next(&iter) {
        let search = |key: &cf::Owned| {
            // SAFETY: valid entry, plane and key; the result is a +1 reference or null.
            let r = unsafe {
                IORegistryEntrySearchCFProperty(svc.0, plane, key.get(), ptr::null(), ITERATE_PARENTS_RECURSIVELY)
            };
            // SAFETY: Create rule; the owned value is a valid CF object.
            unsafe { cf::Owned::from_create(r) }.and_then(|o| unsafe { cf::to_i64(o.get()) })
        };
        let (Some(vid), Some(pid)) = (search(&vid_key), search(&pid_key)) else {
            continue;
        };
        if vid != vendor_id as i64 || !product_ids.iter().any(|&p| p as i64 == pid) {
            continue;
        }
        // SAFETY: valid entry and key; Create rule.
        let r = unsafe { IORegistryEntryCreateCFProperty(svc.0, path_key.get(), ptr::null(), 0) };
        // SAFETY: Create rule; the owned value is a valid CF object.
        if let Some(path) = unsafe { cf::Owned::from_create(r) }.and_then(|o| unsafe { cf::to_string(o.get()) }) {
            return Some(path);
        }
    }
    None
}

/// The I/O thread's state.
struct Port {
    fd: i32,
    paused: bool,
    /// None: never (search at the next chance).
    last_search: Option<Instant>,
    vendor_id: u32,
    product_ids: Vec<u32>,
    current_path: String,
    buf: Vec<u8>,
    status: Arc<Mutex<FocusStatus>>,
    on_status: Box<dyn Fn(FocusStatus) + Send>,
}

fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

fn strerror(e: i32) -> String {
    // SAFETY: strerror returns a pointer to a NUL-terminated message for any errno.
    unsafe { CStr::from_ptr(libc::strerror(e)) }
        .to_string_lossy()
        .into_owned()
}

/// The first 40 characters of a command, for log lines.
fn prefix40(cmd: &str) -> String {
    cmd.chars().take(40).collect()
}

impl Port {
    fn publish(&self) {
        let s = if self.paused {
            FocusStatus::Paused
        } else if self.fd >= 0 {
            FocusStatus::Open(self.current_path.clone())
        } else {
            FocusStatus::NotFound
        };
        {
            let Ok(mut current) = self.status.lock() else { return };
            if *current == s {
                return;
            }
            *current = s.clone();
        }
        (self.on_status)(s);
    }

    fn open(&mut self) {
        if self.fd >= 0 || self.paused {
            return;
        }
        self.last_search = Some(Instant::now());
        let Some(path) = find_port(self.vendor_id, &self.product_ids) else {
            return;
        };
        let Ok(c_path) = CString::new(path.clone()) else { return };
        // SAFETY: a NUL-terminated path; plain open(2).
        let f = unsafe { libc::open(c_path.as_ptr(), libc::O_RDWR | libc::O_NOCTTY | libc::O_NONBLOCK) };
        if f < 0 {
            log(&format!("focus: can't open {path}: {}", strerror(errno())));
            return;
        }
        // SAFETY: f is an open terminal device; termios is plain data filled by tcgetattr.
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            libc::tcgetattr(f, &mut t);
            libc::cfmakeraw(&mut t);
            t.c_cflag |= libc::CLOCAL | libc::CREAD;
            libc::cfsetspeed(&mut t, libc::B115200);
            libc::tcsetattr(f, libc::TCSANOW, &t);
        }
        self.fd = f;
        self.current_path = path;
        log(&format!("focus: opened {}", self.current_path));
        self.publish();
    }

    fn close(&mut self, reason: &str) {
        if self.fd < 0 {
            return;
        }
        // SAFETY: fd is a descriptor this Port opened.
        unsafe { libc::close(self.fd) };
        self.fd = -1;
        log(&format!("focus: closed ({reason})"));
        self.publish();
    }

    fn transact(&mut self, cmd: &str, timeout_secs: f64) -> Option<String> {
        if self.fd < 0 {
            self.open();
        }
        if self.fd < 0 {
            return None;
        }
        self.drain();
        let bytes = format!("{cmd}\n").into_bytes();
        let mut sent = 0;
        let deadline = Instant::now() + Duration::from_secs_f64(timeout_secs.max(0.0));
        while sent < bytes.len() {
            let rest = &bytes[sent..];
            // SAFETY: fd is open; the pointer and length describe `rest`.
            let n = unsafe { libc::write(self.fd, rest.as_ptr() as *const _, rest.len()) };
            if n > 0 {
                sent += n as usize;
                continue;
            }
            if n < 0 {
                let e = errno();
                if e != libc::EAGAIN {
                    self.close(&format!("write error: {}", strerror(e)));
                    return None;
                }
            }
            if Instant::now() > deadline {
                log(&format!("focus: '{}' timed out writing", prefix40(cmd)));
                return None;
            }
            self.poll(libc::POLLOUT);
        }
        let mut out = Vec::new();
        while Instant::now() < deadline {
            if self.poll(libc::POLLIN) > 0 {
                // SAFETY: fd is open; the pointer and length describe self.buf.
                let n = unsafe { libc::read(self.fd, self.buf.as_mut_ptr() as *mut _, self.buf.len()) };
                if n > 0 {
                    out.extend_from_slice(&self.buf[..n as usize]);
                } else if n == 0 || errno() != libc::EAGAIN {
                    self.close("read error");
                    return None;
                }
            }
            if out.len() >= 3 {
                let tail = &out[out.len().saturating_sub(5)..];
                if tail == b"\r\n.\r\n" || out == b".\r\n" {
                    let s = String::from_utf8_lossy(&out);
                    let s = s.trim();
                    return Some(s.strip_suffix('.').unwrap_or(s).trim().to_string());
                }
            }
        }
        log(&format!("focus: no reply to '{}'", prefix40(cmd)));
        None
    }

    /// Waits up to 50 ms for the port to be ready; returns poll(2)'s result.
    fn poll(&self, events: i16) -> i32 {
        let mut p = libc::pollfd {
            fd: self.fd,
            events,
            revents: 0,
        };
        // SAFETY: one valid pollfd.
        unsafe { libc::poll(&mut p, 1, 50) }
    }

    /// Throws away anything left over from an earlier command.
    fn drain(&mut self) {
        let mut buf = [0u8; 4096];
        // SAFETY: fd is open (non-blocking); the pointer and length describe `buf`.
        while unsafe { libc::read(self.fd, buf.as_mut_ptr() as *mut _, buf.len()) } > 0 {}
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        if self.fd >= 0 {
            // SAFETY: fd is a descriptor this Port opened.
            unsafe { libc::close(self.fd) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::fd::FromRawFd;

    /// What the tests log goes to a file of their own, not the app's log.
    fn quiet_log() {
        helper_core::log::set_log_path(std::env::temp_dir().join("dygma-auto-mouse-helper-tests.log"));
    }

    /// A Port on one end of a pseudo-terminal, and a File on the other end that plays the
    /// keyboard.
    fn pty_port() -> (Port, std::fs::File) {
        quiet_log();
        let (mut main, mut sub) = (0, 0);
        // SAFETY: out pointers to two ints; no name, termios or window size.
        let r = unsafe { libc::openpty(&mut main, &mut sub, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()) };
        assert_eq!(r, 0, "openpty");
        // SAFETY: sub is an open terminal; raw and non-blocking, as open() sets up the real port.
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            libc::tcgetattr(sub, &mut t);
            libc::cfmakeraw(&mut t);
            libc::tcsetattr(sub, libc::TCSANOW, &t);
            libc::fcntl(sub, libc::F_SETFL, libc::O_NONBLOCK);
        }
        let port = Port {
            fd: sub,
            paused: false,
            last_search: Some(Instant::now()),
            vendor_id: 0,
            product_ids: vec![],
            current_path: "pty".into(),
            buf: vec![0; 65536],
            status: Arc::new(Mutex::new(FocusStatus::NotFound)),
            on_status: Box::new(|_| {}),
        };
        // SAFETY: main is an open descriptor this File now owns.
        (port, unsafe { std::fs::File::from_raw_fd(main) })
    }

    /// Answers each command line with `reply`. Hands the File back rather than closing it:
    /// closing the main end discards what the other end hasn't read yet.
    fn keyboard(
        mut f: std::fs::File,
        reply: &'static [u8],
        commands: usize,
    ) -> thread::JoinHandle<(Vec<String>, std::fs::File)> {
        thread::spawn(move || {
            let mut seen = Vec::new();
            let mut line = Vec::new();
            let mut b = [0u8; 1];
            while seen.len() < commands && f.read(&mut b).unwrap_or(0) == 1 {
                if b[0] == b'\n' {
                    seen.push(String::from_utf8_lossy(&line).into_owned());
                    line.clear();
                    f.write_all(reply).unwrap();
                } else {
                    line.push(b[0]);
                }
            }
            (seen, f)
        })
    }

    #[test]
    fn transact_reads_until_the_closing_dot() {
        let (mut port, kb) = pty_port();
        let k = keyboard(kb, b"0 1 2\r\n3 4\r\n.\r\n", 1);
        assert_eq!(port.transact("keymap.custom", 2.0).as_deref(), Some("0 1 2\r\n3 4"));
        assert_eq!(k.join().unwrap().0, vec!["keymap.custom"]);
    }

    #[test]
    fn transact_takes_a_bare_dot_as_an_empty_reply() {
        let (mut port, kb) = pty_port();
        let k = keyboard(kb, b".\r\n", 1);
        assert_eq!(port.transact("layer.moveTo 8", 2.0).as_deref(), Some(""));
        k.join().unwrap();
    }

    #[test]
    fn transact_drops_leftovers_and_times_out() {
        let (mut port, mut kb) = pty_port();
        // Left over from an earlier command: drained before the next one.
        kb.write_all(b"stale\r\n.\r\n").unwrap();
        thread::sleep(Duration::from_millis(50));
        let t = Instant::now();
        assert_eq!(port.transact("version", 0.3), None);
        assert!(t.elapsed() >= Duration::from_millis(300));
        let mut got = [0u8; 64];
        let n = kb.read(&mut got).unwrap();
        assert_eq!(&got[..n], b"version\n");
    }

    /// The queue, statuses and replies, with IDs no keyboard has (so no port is opened).
    #[test]
    fn focus_queue_without_a_keyboard() {
        quiet_log();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = seen.clone();
        let focus = Focus::new(Box::new(move |st| s.lock().unwrap().push(st)));
        focus.configure(0xfffe, vec![0xfffe]);
        focus.search_if_needed();
        let (tx, rx) = mpsc::channel();
        focus.query("version", 0.2, Box::new(move |r| tx.send(r).unwrap()));
        focus.set_paused(true, "test");
        focus.send("layer.moveTo 0");
        focus.wait_for_pending();
        assert_eq!(rx.try_recv().unwrap(), None);
        assert_eq!(focus.status(), FocusStatus::Paused);
        focus.set_paused(false, "test");
        focus.wait_for_pending();
        assert_eq!(focus.status(), FocusStatus::NotFound);
        assert_eq!(*seen.lock().unwrap(), vec![FocusStatus::Paused, FocusStatus::NotFound]);
    }
}
