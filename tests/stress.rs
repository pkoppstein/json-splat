//! Stress tests: enormous inputs, very deep nesting and very long pointers, with little memory.
//!
//!   cargo test --release --test stress -- --ignored
//!
//! They take about half a minute, so they are run only on request. Nothing is stored: the
//! input is generated as splat reads it, and the output is checked as splat writes it.
//!
//! Each case runs in a sandbox: this program's memory allocator refuses to let splat have
//! more than the case allows. If splat needs more, the program is aborted with the message
//! "memory allocation of N bytes failed"; the last line before that names the case.

use json_splat::{splat_at, Error, ObjectMode, Pointer};
use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{self, BufWriter, Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

/// The system's allocator, except that it keeps count, and enforces a limit.
struct Sandbox;
static IN_USE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static LIMIT: AtomicUsize = AtomicUsize::new(usize::MAX);

unsafe impl GlobalAlloc for Sandbox {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let total = IN_USE.load(Relaxed) + layout.size();
        if total > LIMIT.load(Relaxed) {
            return std::ptr::null_mut();
        }
        IN_USE.fetch_add(layout.size(), Relaxed);
        PEAK.fetch_max(total, Relaxed);
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        IN_USE.fetch_sub(layout.size(), Relaxed);
        System.dealloc(p, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Sandbox = Sandbox;

/// What splat may use when nothing in the input or the pointer is large: its input buffer
/// takes 64 KiB of this.
const BASE: usize = 100_000;

/// A growing buffer moves to one twice as big when it is full, so at that moment the two
/// together may take three times what the buffer holds.
const GROWTH: usize = 3;

const M: usize = 1_000_000;

/// A long text given as pieces, each with the number of times it is repeated.
type Pieces<'a> = &'a [(&'a str, usize)];

/// Produces such a text as it is read.
struct Generator {
    pieces: Vec<(Vec<u8>, usize)>,
    /// The present piece, how often it has been produced already, and the position in it.
    piece: usize,
    times: usize,
    pos: usize,
}

impl Generator {
    fn new(pieces: Pieces) -> Generator {
        // for speed, make small pieces longer and repeat them less often
        let mut longer = Vec::new();
        for &(s, n) in pieces {
            let k = 65_536usize.div_ceil(s.len());
            for (len, times) in [(k, n / k), (n % k, 1)] {
                if len * times > 0 {
                    longer.push((s.repeat(len).into_bytes(), times));
                }
            }
        }
        Generator { pieces: longer, piece: 0, times: 0, pos: 0 }
    }
}

impl Read for Generator {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some((s, n)) = self.pieces.get(self.piece) else { return Ok(0) };
        let len = buf.len().min(s.len() - self.pos);
        buf[..len].copy_from_slice(&s[self.pos..self.pos + len]);
        self.pos += len;
        if self.pos == s.len() {
            self.pos = 0;
            self.times += 1;
            if self.times == *n {
                self.times = 0;
                self.piece += 1;
            }
        }
        Ok(len)
    }
}

/// Compares what is written to it with the expected text.
struct Checker {
    expected: Generator,
    written: usize,
}

impl Write for Checker {
    fn write(&mut self, got: &[u8]) -> io::Result<usize> {
        let mut want = [0; 4096];
        let len = self.expected.read(&mut want[..got.len().min(4096)])?;
        if len == 0 || want[..len] != got[..len] {
            LIMIT.store(usize::MAX, Relaxed); // reporting the failure takes memory
            panic!("wrong or unexpected output after about {} bytes", self.written);
        }
        self.written += len;
        Ok(len)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Splat `input`, letting splat allocate no more than `memory` bytes, and check the output.
fn run(name: &str, memory: usize, input: Pieces, (mode, pointer): (ObjectMode, &str), output: Pieces) -> Result<(), Error> {
    let size: usize = input.iter().map(|(s, n)| s.len() * n).sum();
    // written directly, so that it is seen even if the program is aborted
    write!(io::stderr(), "{name:44} {:7.1} MB ", size as f64 / 1e6)?;

    let input = Generator::new(input);
    let mut out = BufWriter::with_capacity(65_536, Checker { expected: Generator::new(output), written: 0 });
    let pointers = [Pointer::parse(pointer).unwrap()];
    let start = Instant::now();
    let before = IN_USE.load(Relaxed);
    PEAK.store(before, Relaxed);
    LIMIT.store(before + memory, Relaxed);
    let result = splat_at(input, &mut out, mode, &pointers);
    LIMIT.store(usize::MAX, Relaxed);

    let used = PEAK.load(Relaxed) - before;
    writeln!(
        io::stderr(),
        "{:6.2} s   memory: {:7.2} MB of {:7.2} allowed",
        start.elapsed().as_secs_f64(),
        used as f64 / 1e6,
        memory as f64 / 1e6
    )?;
    out.flush()?;
    assert_eq!(out.get_mut().expected.read(&mut [0])?, 0, "there is less output than expected");
    result
}

// All in one test, because the sandbox can hold only one at a time.
#[test]
#[ignore = "takes about half a minute"]
fn stress() -> Result<(), Error> {
    const ALL: (ObjectMode, &str) = (ObjectMode::Singleton, "");
    fn at(pointer: &str) -> (ObjectMode, &str) {
        (ObjectMode::Singleton, pointer)
    }
    writeln!(io::stderr())?;

    // the sandbox works
    LIMIT.store(IN_USE.load(Relaxed) + BASE, Relaxed);
    let (fits, does_not) = (Vec::<u8>::new().try_reserve(BASE / 2), Vec::<u8>::new().try_reserve(2 * BASE));
    LIMIT.store(usize::MAX, Relaxed);
    assert!(fits.is_ok() && does_not.is_err());

    // Memory does not depend on the size of the input ...
    run("array of 100 million elements", BASE,
        &[("[0", 1), (",[ 1, 2 ]", 100 * M), ("]", 1)], ALL,
        &[("0\n", 1), ("[1,2]\n", 100 * M)])?;
    run("object of 20 million members", BASE,
        &[("{\"a\":0", 1), (",\"b\" : [1]", 20 * M), ("}", 1)], ALL,
        &[("{\"a\":0}\n", 1), ("{\"b\":[1]}\n", 20 * M)])?;
    run("60 million values in a row", BASE,
        &[("{} [1] 2 ", 20 * M)], ALL,
        &[("1\n", 20 * M)])?;
    run("--keys, with a large value", BASE,
        &[("{\"x\":[0", 1), (",[ 1, 2 ]", 20 * M), ("]}", 1)], (ObjectMode::Keys, ""),
        &[("\"x\"\n", 1)])?;
    run("the last of 20 million members", BASE,
        &[("{\"a\":0", 1), (",\"b\" : [1]", 20 * M), (",\"c\":[2]}", 1)], at("/c"),
        &[("2\n", 1)])?;
    run("the last of 20 million elements", BASE,
        &[("[", 1), ("[1],", 20 * M - 1), ("[2]]", 1)], at("/19999999"),
        &[("2\n", 1)])?;
    run("a string of 1 billion characters, skipped", BASE,
        &[("{\"x\":\"", 1), ("x", 1000 * M), ("\",\"a\":[1]}", 1)], at("/a"),
        &[("1\n", 1)])?;

    // ... but on the largest item,
    run("a string of 100 million characters", BASE + GROWTH * 100 * M,
        &[("[\"", 1), ("x", 100 * M), ("\"]", 1)], ALL,
        &[("\"", 1), ("x", 100 * M), ("\"\n", 1)])?;
    run("a number of 100 million digits", BASE + GROWTH * 100 * M,
        &[("[", 1), ("7", 100 * M), ("]", 1)], ALL,
        &[("7", 100 * M), ("\n", 1)])?;

    // on the depth of nesting (one byte for each array or object that is open),
    run("100 million nested arrays, skipped", BASE + GROWTH * 100 * M,
        &[("{\"x\":", 1), ("[", 100 * M), ("]", 100 * M), (",\"a\":[1]}", 1)], at("/a"),
        &[("1\n", 1)])?;
    run("50 million nested objects, skipped", BASE + GROWTH * 50 * M,
        &[("{\"x\":", 1), ("{\"\":", 50 * M), ("0", 1), ("}", 50 * M), (",\"a\":[1]}", 1)], at("/a"),
        &[("1\n", 1)])?;
    run("30 million nested arrays, as an item", BASE + GROWTH * (60 + 30) * M,
        &[("[", 30 * M + 1), ("]", 30 * M + 1)], ALL,
        &[("[", 30 * M), ("]", 30 * M), ("\n", 1)])?;

    // and on the pointer: here, on how many arrays or objects it leads into, or how long a key is.
    run("a pointer of 1 million tokens: /-/-/-...", BASE + 200 * M,
        &[("[", M), ("[5]", 1), ("]", M)], at(&"/-".repeat(M)),
        &[("5\n", 1)])?;
    run("a pointer of 1 million tokens: /a/a/a...", BASE + 200 * M,
        &[("{\"a\":", M), ("[5]", 1), ("}", M)], at(&"/a".repeat(M)),
        &[("5\n", 1)])?;
    run("a jq path of 1 million tokens: .[].[].[]...", BASE + 200 * M,
        &[("[", M), ("[5]", 1), ("]", M)], at(&".[]".repeat(M)),
        &[("5\n", 1)])?;
    run("a pointer to a key of 20 million characters", BASE + (GROWTH + 1) * 20 * M,
        &[("{\"", 1), ("k", 20 * M), ("\":[5]}", 1)], at(&format!("/{}", "k".repeat(20 * M))),
        &[("5\n", 1)])?;

    // An error is reported at the right place even after more than 4 GiB (2^32 bytes).
    let error = run("a syntax error after 4.5 GB", BASE,
        &[("[1,", 1), (" \n\t", 1500 * M), ("x]", 1)], ALL,
        &[("1\n", 1)]).unwrap_err().to_string();
    assert!(error.ends_with("found 'x' at byte 4500000003"), "{error}");
    Ok(())
}
