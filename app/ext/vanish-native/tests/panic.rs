//! A panic in the running program reaches the log with its place and a backtrace.

#[path = "../src/log.rs"]
#[allow(dead_code, clippy::unwrap_used)]
mod log;

#[test]
fn a_panic_is_written_with_its_place() {
    let dir = std::env::temp_dir().join(format!("vanish-panic-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // Safe: this test binary has one test and no other thread reads the environment yet.
    unsafe { std::env::set_var("VANISH_LOG_DIR", &dir) };
    log::install_panic_hook();
    let outcome = std::thread::spawn(|| panic!("broken on `private words`")).join();
    assert!(outcome.is_err());
    let written = std::fs::read_to_string(dir.join("vanish.log")).unwrap();
    assert!(written.contains("panic at tests"), "{written}");
    assert!(written.contains("broken on `…`"), "{written}");
    assert!(!written.contains("private words"), "{written}");
    assert!(
        written.lines().count() > 3,
        "a backtrace follows: {written}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
