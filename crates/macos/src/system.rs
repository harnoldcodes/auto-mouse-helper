//! Process-level macOS services: permissions, starting at login, other running apps,
//! notifications between copies of the app, bundle info, opening files and URLs, and how
//! the app shows itself.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{msg_send, MainThreadMarker};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace,
    NSWorkspaceDidLaunchApplicationNotification, NSWorkspaceDidTerminateApplicationNotification,
    NSWorkspaceOpenConfiguration,
};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSArray, NSBundle, NSDistributedNotificationCenter, NSError,
    NSNotification, NSNotificationCenter, NSNotificationName, NSOperationQueue, NSString, NSURL,
};
use objc2_service_management::{SMAppService, SMAppServiceStatus};

use crate::callback::{assert_main_thread, guarded, on_main_thread};
use crate::cf::{self, kCFBooleanTrue, CFTypeRef};
use crate::log::log;

// MARK: permissions

/// System Settings' Input Monitoring list.
pub const INPUT_MONITORING_SETTINGS_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent";
/// System Settings' Accessibility list.
pub const ACCESSIBILITY_SETTINGS_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    static kAXTrustedCheckOptionPrompt: CFTypeRef;
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: CFTypeRef) -> bool;
}

/// Whether this process has Accessibility (needed for the event tap).
pub fn accessibility_trusted() -> bool {
    // SAFETY: no arguments.
    unsafe { AXIsProcessTrusted() }
}

/// Asks macOS to list the app under Accessibility and show its prompt. Returns whether it
/// is already trusted.
pub fn request_accessibility() -> bool {
    // SAFETY: the key and value are CF constants, retained by the dictionary for the call.
    unsafe {
        let key = cf::Owned::from_create(cf::CFRetain(kAXTrustedCheckOptionPrompt)).expect("AX prompt key");
        let value = cf::Owned::from_create(cf::CFRetain(kCFBooleanTrue)).expect("kCFBooleanTrue");
        let options = cf::dictionary(&[(&key, &value)]);
        AXIsProcessTrustedWithOptions(options.get())
    }
}

// MARK: login item

/// SMAppService's status for the app itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginItemStatus {
    /// Not a login item.
    NotRegistered,
    /// A login item: macOS opens the app at login.
    Enabled,
    /// Registered, waiting for the user in System Settings > General > Login Items.
    RequiresApproval,
    /// macOS can't find the app's service (it isn't in a bundle, for one).
    NotFound,
}

impl LoginItemStatus {
    /// Lower-case words for log lines ("requires approval").
    pub fn name(self) -> &'static str {
        match self {
            LoginItemStatus::NotRegistered => "not registered",
            LoginItemStatus::Enabled => "enabled",
            LoginItemStatus::RequiresApproval => "requires approval",
            LoginItemStatus::NotFound => "not found",
        }
    }
}

fn main_app_service() -> Retained<SMAppService> {
    // SAFETY: a class method with no arguments.
    unsafe { SMAppService::mainAppService() }
}

/// The app's login item status (SMAppService.mainApp).
pub fn login_item_status() -> LoginItemStatus {
    // SAFETY: plain getter.
    let s = unsafe { main_app_service().status() };
    match s {
        SMAppServiceStatus::Enabled => LoginItemStatus::Enabled,
        SMAppServiceStatus::RequiresApproval => LoginItemStatus::RequiresApproval,
        SMAppServiceStatus::NotFound => LoginItemStatus::NotFound,
        _ => LoginItemStatus::NotRegistered,
    }
}

/// Adds the app to the login items. Err is macOS's reason (it may refuse an app without an
/// Apple developer signature).
pub fn login_item_register() -> Result<(), String> {
    // SAFETY: plain method call; the error comes back as a Retained NSError.
    unsafe { main_app_service().registerAndReturnError() }.map_err(|e| describe(&e))
}

/// Removes the app from the login items. Err is macOS's reason.
pub fn login_item_unregister() -> Result<(), String> {
    // SAFETY: plain method call; the error comes back as a Retained NSError.
    unsafe { main_app_service().unregisterAndReturnError() }.map_err(|e| describe(&e))
}

fn describe(e: &NSError) -> String {
    e.localizedDescription().to_string()
}

const WAITING_FOR_APPROVAL: &str = "Waiting for approval in System Settings > General > Login Items";

/// Makes macOS match the "start at login" setting, and returns a short status for the
/// window. Uses the login items (SMAppService); if macOS refuses, falls back to a
/// LaunchAgent at ~/Library/LaunchAgents/`agent_label`.plist that opens the app's binary
/// with `--login` at login. Turning it off removes both.
pub fn login_item_apply(enabled: bool, agent_label: &str) -> String {
    let agent = agent_path(agent_label);
    if enabled {
        match login_item_status() {
            LoginItemStatus::Enabled => {
                remove_agent(&agent);
                return "On (login item)".into();
            }
            LoginItemStatus::RequiresApproval => return WAITING_FOR_APPROVAL.into(),
            _ => {}
        }
        match login_item_register() {
            Ok(()) => {
                remove_agent(&agent);
                let s = login_item_status();
                log(&format!("login item: registered ({})", s.name()));
                if s == LoginItemStatus::RequiresApproval {
                    WAITING_FOR_APPROVAL
                } else {
                    "On (login item)"
                }
                .into()
            }
            Err(e) => {
                log(&format!(
                    "login item: register failed ({e}); using a LaunchAgent instead"
                ));
                if write_agent(&agent, agent_label) {
                    "On (LaunchAgent)"
                } else {
                    "Couldn't set it up; see the log"
                }
                .into()
            }
        }
    } else {
        if matches!(
            login_item_status(),
            LoginItemStatus::Enabled | LoginItemStatus::RequiresApproval
        ) {
            match login_item_unregister() {
                Ok(()) => log("login item: unregistered"),
                Err(e) => log(&format!("login item: unregister failed: {e}")),
            }
        }
        remove_agent(&agent);
        "Off".into()
    }
}

/// ~/Library/LaunchAgents/<label>.plist.
pub fn agent_path(agent_label: &str) -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library/LaunchAgents").join(format!("{agent_label}.plist"))
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// The LaunchAgent plist, with keys in the order PropertyListSerialization writes them.
fn agent_plist(agent_label: &str, exe: &Path) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{}</string>
	<key>LimitLoadToSessionType</key>
	<string>Aqua</string>
	<key>ProcessType</key>
	<string>Interactive</string>
	<key>ProgramArguments</key>
	<array>
		<string>{}</string>
		<string>--login</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
</dict>
</plist>
"#,
        xml_escape(agent_label),
        xml_escape(&exe.to_string_lossy())
    )
}

fn write_agent(path: &Path, agent_label: &str) -> bool {
    let plist = agent_plist(agent_label, &executable_path());
    let result = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| std::fs::write(path, plist));
    match result {
        Ok(()) => {
            log(&format!("login item: wrote {}", path.display()));
            true
        }
        Err(e) => {
            log(&format!("login item: couldn't write {}: {e}", path.display()));
            false
        }
    }
}

fn remove_agent(path: &Path) {
    if path.exists() {
        let _ = std::fs::remove_file(path);
        log(&format!("login item: removed {}", path.display()));
    }
}

/// Whether the Login Items list opened the app: its open event says so. Only meaningful
/// while macOS is handling that event, that is during launch (the app delegate's
/// will/did-finish-launching).
pub fn launched_as_login_item() -> bool {
    const OPEN_APPLICATION: u32 = 0x6f61_7070; // kAEOpenApplication 'oapp'
    const PROP_DATA: u32 = 0x7072_6474; // keyAEPropData 'prdt'
    const LAUNCHED_AS_LOGIN_ITEM: u32 = 0x6c67_6974; // keyAELaunchedAsLogInItem 'lgit'
    let Some(e) = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent() else {
        return false;
    };
    // objc2-foundation only declares these with the CoreServices bindings, which this crate
    // doesn't otherwise need.
    // SAFETY: -[NSAppleEventDescriptor eventID] returns an AEEventID (u32).
    let id: u32 = unsafe { msg_send![&*e, eventID] };
    if id != OPEN_APPLICATION {
        return false;
    }
    // SAFETY: -paramDescriptorForKeyword: takes an AEKeyword (u32) and returns a descriptor
    // or nil.
    let param: Option<Retained<NSAppleEventDescriptor>> =
        unsafe { msg_send![&*e, paramDescriptorForKeyword: PROP_DATA] };
    param.is_some_and(|d| d.enumCodeValue() == LAUNCHED_AS_LOGIN_ITEM)
}

// MARK: running apps

/// One running app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningApp {
    /// Its process ID.
    pub pid: i32,
    /// Its bundle ID; None for a process without an Info.plist.
    pub bundle_id: Option<String>,
    /// The name it shows in the Dock and menu bar.
    pub name: Option<String>,
}

/// Every running app the user could see (NSWorkspace.runningApplications). Changes show up
/// once the main run loop has run.
pub fn running_apps() -> Vec<RunningApp> {
    NSWorkspace::sharedWorkspace()
        .runningApplications()
        .iter()
        .map(|a| RunningApp {
            pid: a.processIdentifier(),
            bundle_id: a.bundleIdentifier().map(|s| s.to_string()),
            name: a.localizedName().map(|s| s.to_string()),
        })
        .collect()
}

/// The pids of other running copies of the app with this bundle ID (this process left out).
pub fn other_instances(bundle_id: &str) -> Vec<i32> {
    let me = pid();
    NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(bundle_id))
        .iter()
        .map(|a| a.processIdentifier())
        .filter(|&p| p != me)
        .collect()
}

/// Asks every running copy of the app `bundle_id` to quit, as the Dock's Quit does. Returns
/// how many were asked.
pub fn quit_app(bundle_id: &str) -> usize {
    NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(bundle_id))
        .iter()
        .filter(|a| a.terminate())
        .count()
}

/// Removes the LaunchAgent ~/Library/LaunchAgents/`agent_label`.plist, if there is one.
pub fn remove_login_agent(agent_label: &str) {
    remove_agent(&agent_path(agent_label));
}

/// This process's pid.
pub fn pid() -> i32 {
    std::process::id() as i32
}

/// Whether a process with this pid exists (kill with signal 0).
pub fn process_alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

// MARK: notifications

/// Observer callbacks by key, on the main thread. The blocks handed to Foundation hold only
/// the key, so they are Send and Sync whatever the callback captures, and a notification
/// that arrives after its observer is gone finds nothing.
type Callback = Rc<RefCell<Box<dyn FnMut()>>>;

thread_local! {
    static CALLBACKS: RefCell<HashMap<u64, Callback>> = RefCell::new(HashMap::new());
}
static NEXT_CALLBACK: AtomicU64 = AtomicU64::new(1);

fn fire(key: u64) {
    let cb = CALLBACKS.with(|c| c.borrow().get(&key).cloned());
    let Some(cb) = cb else { return };
    // A callback that triggers its own notification synchronously doesn't run twice at once.
    if let Ok(mut f) = cb.try_borrow_mut() {
        guarded("notification", (), &mut *f);
    };
}

/// A notification subscription; dropping it unsubscribes.
pub struct Observer {
    center: Retained<NSNotificationCenter>,
    tokens: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    key: u64,
}

impl Observer {
    /// Calls `cb` on the main thread for each notification in `names` posted to `center`.
    fn new(center: Retained<NSNotificationCenter>, names: &[&NSNotificationName], cb: Box<dyn FnMut()>) -> Observer {
        assert_main_thread("Observer");
        let key = NEXT_CALLBACK.fetch_add(1, Ordering::Relaxed);
        CALLBACKS.with(|c| c.borrow_mut().insert(key, Rc::new(RefCell::new(cb))));
        let block = RcBlock::new(move |_: NonNull<NSNotification>| fire(key));
        let queue = NSOperationQueue::mainQueue();
        let tokens = names
            .iter()
            .map(|name| {
                // SAFETY: the block only carries a number (Send + Sync) and runs on the main
                // queue, where CALLBACKS lives.
                unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), None, Some(&queue), &block) }
            })
            .collect();
        Observer { center, tokens, key }
    }
}

impl Drop for Observer {
    fn drop(&mut self) {
        for t in &self.tokens {
            let obj: &AnyObject = t.as_ref();
            // SAFETY: t is a token this center returned from addObserverForName.
            unsafe { self.center.removeObserver(obj) };
        }
        // At process exit the table may already be gone (thread-locals are torn down first).
        let _ = CALLBACKS.try_with(|c| {
            if let Ok(mut m) = c.try_borrow_mut() {
                m.remove(&self.key);
            }
        });
    }
}

/// Watches apps launching and quitting (NSWorkspace notifications), on the main queue.
/// Dropping it stops watching.
pub struct AppWatcher(#[allow(dead_code)] Observer);

impl AppWatcher {
    /// Calls `on_change` on the main thread after any app launches or quits; read
    /// [`running_apps`] there. Call on the main thread.
    pub fn start(on_change: Box<dyn FnMut()>) -> AppWatcher {
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        // SAFETY: AppKit's notification name constants, valid for the process's lifetime.
        let names = unsafe {
            [
                NSWorkspaceDidLaunchApplicationNotification,
                NSWorkspaceDidTerminateApplicationNotification,
            ]
        };
        AppWatcher(Observer::new(center, &names, on_change))
    }
}

/// Posts a distributed notification (to every app in the user's session), delivered at
/// once even to suspended observers. Used to tell a running copy of the app to show its
/// settings.
pub fn post_distributed(name: &str) {
    let name = NSString::from_str(name);
    // SAFETY: no object, no user info.
    unsafe {
        NSDistributedNotificationCenter::defaultCenter()
            .postNotificationName_object_userInfo_deliverImmediately(&name, None, None, true)
    };
}

/// Calls `cb` on the main thread whenever the distributed notification `name` is posted.
/// Call on the main thread; dropping the Observer stops it.
pub fn observe_distributed(name: &str, cb: Box<dyn FnMut()>) -> Observer {
    let center = Retained::into_super(NSDistributedNotificationCenter::defaultCenter());
    let name = NSString::from_str(name);
    Observer::new(center, &[&name], cb)
}

// MARK: bundle

/// The app's bundle ID; None when not running from an app bundle.
pub fn bundle_identifier() -> Option<String> {
    NSBundle::mainBundle().bundleIdentifier().map(|s| s.to_string())
}

/// The app bundle's path (…/Name.app); None when the binary isn't running from one.
pub fn bundle_path() -> Option<PathBuf> {
    let p = PathBuf::from(NSBundle::mainBundle().bundlePath().to_string());
    (p.extension().is_some_and(|e| e == "app")).then_some(p)
}

/// A string from the bundle's Info.plist (CFBundleShortVersionString, say); None when
/// missing, not a string, or not in a bundle.
pub fn bundle_info_string(key: &str) -> Option<String> {
    let v = NSBundle::mainBundle().objectForInfoDictionaryKey(&NSString::from_str(key))?;
    v.downcast::<NSString>().ok().map(|s| s.to_string())
}

/// This process's executable.
pub fn executable_path() -> PathBuf {
    NSBundle::mainBundle()
        .executablePath()
        .map(|s| PathBuf::from(s.to_string()))
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_default()
}

// MARK: workspace

fn file_url(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
}

/// Opens a URL with its app (a web page, a System Settings pane). False when macOS can't.
pub fn open_url(url: &str) -> bool {
    let Some(u) = NSURL::URLWithString(&NSString::from_str(url)) else {
        return false;
    };
    NSWorkspace::sharedWorkspace().openURL(&u)
}

/// Whether some app is registered to open this file.
pub fn has_app_for(path: &Path) -> bool {
    NSWorkspace::sharedWorkspace()
        .URLForApplicationToOpenURL(&file_url(path))
        .is_some()
}

/// Opens a file with its default app. False when macOS can't.
pub fn open_path(path: &Path) -> bool {
    NSWorkspace::sharedWorkspace().openURL(&file_url(path))
}

/// Opens a file with a given app (TextEdit, Console). This returns at once; if macOS then
/// fails to open it, the failure is logged and, with `reveal_on_failure`, the file is shown
/// in Finder instead.
pub fn open_with(path: &Path, app_path: &Path, reveal_on_failure: bool) {
    let urls = NSArray::from_retained_slice(&[file_url(path)]);
    let app = file_url(app_path);
    let config = NSWorkspaceOpenConfiguration::configuration();
    let file = path.to_path_buf();
    let app_name = app_path.to_path_buf();
    let done = RcBlock::new(move |_: *mut NSRunningApplication, err: *mut NSError| {
        // SAFETY: Foundation passes a valid NSError or null.
        let Some(err) = (unsafe { err.as_ref() }) else { return };
        log(&format!(
            "can't open {} with {}: {}",
            file.display(),
            app_name.display(),
            describe(err)
        ));
        if reveal_on_failure {
            let file = file.clone();
            on_main_thread(move || reveal_in_finder(&file));
        }
    });
    NSWorkspace::sharedWorkspace().openURLs_withApplicationAtURL_configuration_completionHandler(
        &urls,
        &app,
        &config,
        Some(&done),
    );
}

/// Shows the file selected in a Finder window.
pub fn reveal_in_finder(path: &Path) {
    let urls = NSArray::from_retained_slice(&[file_url(path)]);
    NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&urls);
}

// MARK: app appearance

fn main_thread(what: &str) -> MainThreadMarker {
    MainThreadMarker::new().unwrap_or_else(|| panic!("{what} must be called on the main thread"))
}

/// Shows the app in the Dock and app switcher (regular), or not (accessory: menu bar only).
/// Main thread only.
pub fn set_activation_policy_regular(regular: bool) {
    let app = NSApplication::sharedApplication(main_thread("set_activation_policy_regular"));
    let policy = if regular {
        NSApplicationActivationPolicy::Regular
    } else {
        NSApplicationActivationPolicy::Accessory
    };
    app.setActivationPolicy(policy);
}

/// Brings the app to the front, even from another active app (to show the settings window).
/// Main thread only.
pub fn activate_ignoring_other_apps() {
    let app = NSApplication::sharedApplication(main_thread("activate_ignoring_other_apps"));
    // Deprecated since macOS 14 in favour of activate(), which won't take focus from the
    // active app; showing the window on request needs the old behaviour.
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
}

/// Starts a new copy of the app with these arguments, a second from now, so this one can
/// quit first (a new process sees permissions granted since launch). Quit the app after
/// calling it. From an app bundle it uses `open -n`, so macOS launches it as an app;
/// otherwise it runs the binary itself. Returns false if the helper process didn't start.
pub fn relaunch(args: &[String]) -> bool {
    let (script, target) = match bundle_path() {
        Some(bundle) => ("sleep 1; exec /usr/bin/open -n \"$0\" --args \"$@\"", bundle),
        None => ("sleep 1; exec \"$0\" \"$@\"", executable_path()),
    };
    let started = Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .arg(target)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok();
    log("relaunching");
    started
}
