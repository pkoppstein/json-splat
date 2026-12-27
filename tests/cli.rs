//! Command-line tests that need real files, or more than tests/splat.test can express.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Output, Stdio};

const SPLAT: &str = env!("CARGO_BIN_EXE_splat");

/// Run splat in tests/data with `args`, giving it `stdin`.
fn run(args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(SPLAT)
        .args(args)
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run splat");
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    child.wait_with_output().expect("wait for splat")
}

fn stdout(o: &Output) -> String {
    String::from_utf8(o.stdout.clone()).unwrap()
}
fn stderr(o: &Output) -> String {
    String::from_utf8(o.stderr.clone()).unwrap()
}

fn small() -> String {
    std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/small.json")).unwrap()
}

#[test]
fn one_argument_is_a_file() {
    let o = run(&["small.json"], "");
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o), "{\"a\":[1,2]}\n{\"b\":{\"c\":[3]}}\n");
}

#[test]
fn file_then_stdin_with_dash() {
    // splat -p "" small.json - < small.json
    let o = run(&["-p", "", "small.json", "-"], &small());
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o), "{\"a\":[1,2]}\n{\"b\":{\"c\":[3]}}\n".repeat(2));
}

#[test]
fn positional_pointer_with_several_files_and_stdin() {
    let o = run(&["/a", "small.json", "other.json", "-"], "{\"a\":[5]}");
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o), "1\n2\n4\n5\n");
}

#[test]
fn empty_pointer_for_several_whole_files() {
    let o = run(&["", "small.json", "other.json"], "");
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o), "{\"a\":[1,2]}\n{\"b\":{\"c\":[3]}}\n{\"a\":[4]}\n");
}

#[test]
fn several_files_without_pointer_is_an_error_with_a_hint() {
    let o = run(&["small.json", "other.json"], "");
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(stdout(&o), "");
    assert!(stderr(&o).contains("splat '' FILE"), "{}", stderr(&o));
}

#[test]
fn with_p_every_argument_is_a_file() {
    let o = run(&["-p", "/a", "small.json", "other.json"], "");
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o), "1\n2\n4\n");
}

#[test]
fn options_may_follow_files() {
    let o = run(&["small.json", "-k"], "");
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o), "\"a\"\n[1,2]\n\"b\"\n{\"c\":[3]}\n");
}

#[test]
fn double_dash_ends_options() {
    // after --, "-k" is a file name, so it is the only argument: a file that does not exist
    let o = run(&["--", "-k"], "");
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("-k"), "{}", stderr(&o));
}

#[test]
fn missing_file_names_the_file() {
    let o = run(&["/a", "small.json", "no-such-file.json"], "");
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(stdout(&o), "1\n2\n"); // the first file was processed
    assert!(stderr(&o).contains("no-such-file.json"), "{}", stderr(&o));
}

#[test]
fn read_errors_name_the_file() {
    let o = run(&["."], ""); // a folder: it cannot be read as a file
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(stdout(&o), "");
    assert!(stderr(&o).starts_with("splat: .: "), "{}", stderr(&o));
}

#[test]
fn pretty_printed_input() {
    let o = run(&["/features", "pretty.json"], "");
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o), "{\"id\":1,\"tags\":[\"x\",\"y\"]}\n{\"id\":2}\n");
    let o = run(&["/-/tags", "-"], "[\n {\"tags\": [ 1,\n 2 ]}\n]\n");
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o), "1\n2\n");
}

#[test]
fn version_and_help() {
    let o = run(&["--version"], "");
    assert!(o.status.success());
    assert_eq!(stdout(&o), format!("splat {}\n", env!("CARGO_PKG_VERSION")));
    let o = run(&["-h"], "");
    assert!(o.status.success());
    assert!(stdout(&o).starts_with("Usage: splat"), "{}", stdout(&o));
}

#[test]
fn closed_pipe_ends_early_and_quietly() {
    // Like `splat big.json | head -1`: the reader goes away after one line. The input is
    // about 15 MB, far more than pipes and buffers hold, so if splat stops reading early,
    // the thread that writes the input finds its pipe closed.
    let mut child = Command::new(SPLAT)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run splat");
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(b"[");
        for i in 0..2_000_000 {
            if stdin.write_all(format!("{i},").as_bytes()).is_err() {
                return true; // splat has exited
            }
        }
        stdin.write_all(b"0]").is_err()
    });
    let mut first = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut first).unwrap();
    assert_eq!(first, "0\n");
    // the reader has been dropped here, closing the pipe
    let out = child.wait_with_output().unwrap();
    let stopped_early = writer.join().unwrap();
    assert!(out.status.success(), "status {:?}", out.status);
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    assert!(stopped_early, "splat read all of its input");
}

#[cfg(unix)]
#[test]
fn arguments_need_not_be_utf8() {
    use std::os::unix::ffi::OsStrExt;
    let bad = std::ffi::OsStr::from_bytes(b"no-such-\xff.json");
    let status = |args: &[&std::ffi::OsStr]| {
        let o = Command::new(SPLAT).args(args).stdin(Stdio::null()).output().unwrap();
        assert!(!stderr(&o).contains("panicked"), "{}", stderr(&o));
        o.status.code()
    };
    assert_eq!(status(&[bad]), Some(1)); // an ordinary missing file
    assert_eq!(status(&["-p".as_ref(), bad]), Some(2));
    assert_eq!(status(&[std::ffi::OsStr::from_bytes(b"--pointer=/\xff")]), Some(2));
}

#[cfg(target_os = "linux")]
#[test]
fn output_errors_do_not_blame_the_input() {
    let full = std::fs::OpenOptions::new().write(true).open("/dev/full").unwrap();
    let mut child = Command::new(SPLAT)
        .stdin(Stdio::piped())
        .stdout(full)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"[1]").unwrap();
    let o = child.wait_with_output().unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).starts_with("splat: error writing output: "), "{}", stderr(&o));
}
