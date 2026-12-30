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

/// bom.json begins with a byte order mark. One is skipped at the beginning of each input.
#[test]
fn byte_order_marks() {
    let bom = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/bom.json")).unwrap();
    assert!(bom.starts_with(b"\xEF\xBB\xBF"));
    let o = run(&["/a", "bom.json", "-", "bom.json"], "\u{feff}{\"a\":[5]}");
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o), "4\n5\n4\n");
    // the input that is being read is named if a second one follows the first
    let o = run(&["/a", "bom.json", "-"], "\u{feff}\u{feff}{\"a\":[5]}");
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(stdout(&o), "4\n");
    assert!(stderr(&o).contains("<stdin>: expected a value, found byte 0xef at byte 3"), "{}", stderr(&o));
}

#[test]
fn several_files_without_pointer_is_an_error_with_a_hint() {
    let o = run(&["small.json", "other.json"], "");
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(stdout(&o), "");
    assert!(stderr(&o).contains("splat . FILE"), "{}", stderr(&o));
    // but the hint would be wrong for a pointer given with -p
    let o = run(&["-p", "small.json", "other.json"], "");
    assert_eq!(o.status.code(), Some(2));
    assert!(!stderr(&o).contains("splat . FILE"), "{}", stderr(&o));
}

#[test]
fn with_p_every_argument_is_a_file() {
    let o = run(&["-p", "/a", "small.json", "other.json"], "");
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o), "1\n2\n4\n");
}

/// The messages that `--verbose` adds, without the "splat: <stdin>: " before each.
fn verbose(args: &[&str], input: &str) -> Vec<String> {
    let quiet = run(args, input);
    let with = |option| {
        let o = run(&[&[option], args].concat(), input);
        assert_eq!((o.status.code(), stdout(&o)), (quiet.status.code(), stdout(&quiet)), "{args:?}");
        stderr(&o)
    };
    let messages = with("--verbose");
    assert_eq!(with("-v"), messages);
    let added = messages.strip_prefix(&stderr(&quiet)).expect("the usual messages come first");
    added.lines().map(|l| l.strip_prefix("splat: <stdin>: ").unwrap().to_string()).collect()
}

/// An empty row is an empty line, which `tests/splat.test` cannot express.
#[test]
fn empty_rows() {
    assert_eq!(stdout(&run(&["--csv"], "[[], [null], [\"\"]]")), "\n\n\"\"\n");
    assert_eq!(stdout(&run(&["--tsv"], "[[], [null], [\"\"]]")), "\n\\N\n\n");
}

#[test]
fn verbose_messages() {
    let doc = "{\"a\": [1, 2], \"b\": 3, \"c\": [], \"d\": [4, {\"x\": 5}]}";
    assert_eq!(verbose(&[], doc), ["4 items written"]);
    assert_eq!(verbose(&["-k"], "{\"a\": 1}"), ["1 item written"]);
    assert_eq!(verbose(&["-p", ".a"], doc), ["2 items written"]);
    assert_eq!(
        verbose(&["-p", ".A", "-p", "/a"], doc),
        [".A: selected nothing: found an object at the top level, but nothing at .A", "2 items written"]
    );
    assert_eq!(
        verbose(&["-p", ".b"], doc),
        [".b: 1 scalar skipped (use --scalars to write scalars)", "0 items written"]
    );
    assert_eq!(verbose(&["--scalars", "-p", ".b"], doc), ["1 item written"]);
    assert_eq!(
        verbose(&[], "1 [2] 3"),
        ["top level: 2 scalars skipped (use --scalars to write scalars)", "1 item written"]
    );
    assert_eq!(verbose(&["-p", ".c"], doc), [".c: selected only empty arrays or objects", "0 items written"]);
    assert_eq!(verbose(&["-p", ".[]"], "[[], [1]]"), ["1 item written"]);
    assert_eq!(
        verbose(&["-p", ".[]"], "[[], {}]"),
        [".[]: selected only empty arrays or objects", "0 items written"]
    );
    assert_eq!(
        verbose(&["--keys", "-p", ".d[]", "-p", ".a"], doc),
        [".d[]: 1 scalar skipped", ".a: 1 array skipped (--keys writes only the keys of objects)", "1 key written"]
    );
    assert_eq!(
        verbose(&["-p", ".a"], " "),
        ["there are no JSON values in the input", "0 items written"]
    );
    assert_eq!(verbose(&[], "[1, 2, 3"), ["2 items written before the error"]);
    assert_eq!(verbose(&["--csv"], "[[1, 2], [3, null]] 4"), ["top level: 1 scalar skipped", "2 rows written"]);
    assert_eq!(
        verbose(&["--csv"], "[[1, 2], [3], [4, 5]]"),
        ["row 2 differs in length from the first, which has 2 values", "3 rows written"]
    );
    assert_eq!(
        verbose(&["--csv"], "[[1], [2]] [[3], [4, 5], [6], []]"),
        ["2 rows differ in length from the first, which has 1 value; the earliest is row 4", "6 rows written"]
    );
    assert_eq!(
        verbose(&["--csv"], "[[], [null]]"),
        ["row 2 differs in length from the first, which has 0 values", "2 rows written"]
    );
    assert_eq!(
        verbose(&["--tsv"], "[[1, 2], [3]] 4"),
        ["top level: 1 scalar skipped", "row 2 differs in length from the first, which has 2 values", "2 rows written"]
    );
    assert_eq!(verbose(&["--entries"], "[1, 2] 3 {\"a\": 4}"), ["top level: 1 scalar skipped", "3 items written"]);
    assert_eq!(
        verbose(&["--entries"], "{} []"),
        ["top level: selected only empty arrays or objects", "0 items written"]
    );
    assert!(verbose(&["--nonsense"], "").is_empty());
}

#[test]
fn verbose_messages_name_each_file() {
    let o = run(&["-v", ".", "small.json", "other.json"], "");
    let e = stderr(&o);
    let lines: Vec<&str> = e.lines().collect();
    assert_eq!(lines.len(), 2, "{e}");
    assert!(lines[0].starts_with("splat: small.json: ") && lines[1].starts_with("splat: other.json: "), "{e}");
    let e = stderr(&run(&["-v", "no-such-file.json"], ""));
    assert_eq!(e.lines().count(), 1, "{e}"); // the error alone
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
    closed_pipe(&[], "");
    closed_pipe(&["-v"], "splat: <stdin>: stopped early, because the output is no longer being read\n");
}

fn closed_pipe(args: &[&str], messages: &str) {
    // Like `splat big.json | head -1`: the reader goes away after one line. The input is
    // about 15 MB, far more than pipes and buffers hold, so if splat stops reading early,
    // the thread that writes the input finds its pipe closed.
    let mut child = Command::new(SPLAT)
        .args(args)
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
    assert_eq!(String::from_utf8_lossy(&out.stderr), messages);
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

/// If only part of the output can be written, that is an error, even if it is discovered
/// only when the last of the output is flushed.
#[cfg(unix)]
#[test]
fn incomplete_output_is_an_error() {
    // 1200 bytes of output, to a file that may hold only 1 or 2 blocks (of 512 or 1024 bytes)
    let input = format!("[{}]", ["1234567"; 150].join(","));
    let path = std::env::temp_dir().join(format!("splat-test-{}", std::process::id()));
    for blocks in ["1", "2"] {
        let mut child = Command::new("sh")
            .args(["-c", "trap '' XFSZ; ulimit -f $1; exec \"$0\" > \"$2\"", SPLAT, blocks])
            .arg(&path)
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        let o = child.wait_with_output().unwrap();
        let written = std::fs::metadata(&path).unwrap().len();
        std::fs::remove_file(&path).unwrap();
        if written < 1200 {
            assert_eq!(o.status.code(), Some(1), "{written} bytes written");
            assert!(stderr(&o).starts_with("splat: error writing output: "), "{}", stderr(&o));
        }
    }
}

#[cfg(unix)]
#[test]
fn messages_use_the_name_splat_was_run_under() {
    use std::os::unix::process::CommandExt;
    let o = Command::new(SPLAT).arg0("some/folder/other-name").arg("--bad").output().unwrap();
    assert!(stderr(&o).starts_with("other-name: unknown option"), "{}", stderr(&o));
}
