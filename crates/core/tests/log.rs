// The log file: line format, verbose lines and flush.

use helper_core::log;

#[test]
fn lines_are_stamped_and_flushed() {
    let path = std::env::temp_dir().join(format!("helper-core-log-test-{}.log", std::process::id()));
    std::env::set_var("DYGMA_AUTO_MOUSE_HELPER_LOG", &path);
    assert_eq!(log::log_path(), path);
    log::set_verbose(false);
    log::log("first line");
    helper_core::vlog!("hidden {}", 1);
    log::set_verbose(true);
    helper_core::vlog!("shown {}", 2);
    helper_core::log!("third {}", "line");
    log::flush();
    let text = std::fs::read_to_string(log::log_path()).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    for (line, msg) in lines.iter().zip(["first line", "shown 2", "third line"]) {
        // yyyy-MM-dd HH:mm:ss.SSS <msg>
        let (stamp, rest) = line.split_at(23);
        assert_eq!(rest, format!(" {msg}"));
        let b = stamp.as_bytes();
        assert!(b[4] == b'-' && b[7] == b'-' && b[10] == b' ' && b[13] == b':' && b[16] == b':' && b[19] == b'.');
        assert!(stamp.chars().filter(char::is_ascii_digit).count() == 17, "{stamp}");
    }
    let _ = std::fs::remove_file(log::log_path());
}
