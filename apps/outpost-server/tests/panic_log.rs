//! A panic of the server is in its error log (PT143). The test starts
//! itself again as the server, with a console input that panics, so that
//! nothing in the server has to panic for a test.

mod support;

use std::io::{BufRead, Read, Result};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use outpost_server::{ERROR_LOG_FILE, Options, run};
use support::{START_WAIT, data_root, fresh_dir, outdir, toml_string};

/// The server's configuration file, for the test's second process.
const CONFIG: &str = "OUTPOST_PANIC_CONFIG";
const REASON: &str = "the console broke";

/// A console input whose first line panics.
struct Broken;

impl Read for Broken {
    fn read(&mut self, _: &mut [u8]) -> Result<usize> {
        panic!("{REASON}");
    }
}

impl BufRead for Broken {
    fn fill_buf(&mut self) -> Result<&[u8]> {
        panic!("{REASON}");
    }

    fn consume(&mut self, _: usize) {}
}

#[test]
fn a_panic_is_in_the_error_log() {
    if let Some(config) = std::env::var_os(CONFIG).map(PathBuf::from) {
        run(&Options { config }, Broken).expect("the server runs");
        return;
    }
    if data_root("the panic's test").is_none() {
        return;
    }
    let dir = fresh_dir("panic");
    let config = dir.join("OutpostServer.toml");
    let errors = dir.join(ERROR_LOG_FILE);
    let text = format!(
        "[network]\naddress = \"127.0.0.1\"\nport = 0\n[paths]\ninstall_dir = {}\nuser_data = {}\n[log]\nerror_log = {}\n",
        toml_string(&outdir()),
        toml_string(&dir.join("user")),
        toml_string(&errors),
    );
    std::fs::write(&config, text).unwrap();
    let mut server = Command::new(std::env::current_exe().unwrap())
        .args(["a_panic_is_in_the_error_log", "--exact", "--nocapture"])
        .env(CONFIG, &config)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the server starts");
    let end = Instant::now() + START_WAIT;
    let read = || std::fs::read_to_string(&errors).unwrap_or_default();
    while !read().contains(REASON) && Instant::now() < end {
        if server.try_wait().unwrap().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // Time for the backtrace, whose lines follow the reason.
    std::thread::sleep(Duration::from_secs(2));
    let log = read();
    let _ = server.kill();
    let _ = server.wait();
    let place = log.lines().find(|l| l.contains(REASON));
    let place = place.unwrap_or_else(|| panic!("no reason in the error log:\n{log}"));
    assert!(place.contains("panic_log.rs("), "{place}");
    assert!(place.contains(") : *** PANIC: "), "{place}");
    // The backtrace, a line for each step.
    let steps = log.lines().skip_while(|l| !l.contains(REASON)).count();
    assert!(steps > 10, "{steps} lines:\n{log}");
    let _ = std::fs::remove_dir_all(&dir);
}
