# Correctness

This file sets out the guarantees that `splat` is intended to honor,
and how conformance has been, and continues to be, tested.

## Invariants

These hold whenever `splat` exits with status 0, with one exception: if the program reading
the output stops early, as in `splat huge.json | head`, then `splat` stops too, and also
exits with status 0. In that case only a beginning of the full output has been delivered,
possibly ending within a line, and the rest of the input may not have been checked.

"Minus whitespace" means without the whitespace between tokens; whitespace inside strings
is always kept.

1. **Reconstruction.** For an array, `[`, the output lines joined by `,`, and `]` together
   are the source, byte for byte, minus whitespace. The same is true of an object if the
   outer braces of each line are dropped and `{` and `}` are used; and with `-k`, if each
   key line is joined to its value line by `:`. (For `--paths` and `--array-paths`, see 7; for `--csv` and `--tsv`, see 8; for `--entries`, see 9.)
2. **Count.** An array of *n* elements produces exactly *n* lines. An object of *n* members
   produces *n* lines, or 2*n* with `-k`. Repeated keys count as separate members.
   With `--keys`, an object produces the *n* key lines that `-k` would write, and nothing
   else; an array produces nothing.
3. **Order.** Lines are in the order of the source. In particular, an object's keys are
   never sorted or merged.
4. **Validity.** Except with `--paths`, `--array-paths`, `--csv` and `--tsv`, each line is one
   complete JSON value. For an object, it is an object with a single member or, with `-k` or `--keys`, a key
   or a value, or, with `--entries`, an entry.
5. **Layout.** Whitespace between tokens in the source has no effect on the output.
6. **Pointers.** A pointer is a JSON Pointer or a jq path. The output for a pointer is what
   `splat` would produce for each selected value by itself, in the order of the source, even
   if several pointers are given. (With `--paths` and `--array-paths`, though, every path
   begins at the top of the document.)
7. **Paths.** With `--paths` or `--array-paths`, there is one line for each element, member
   or, with `--scalars`, scalar. It consists of a path, a tab, and the element, the member's
   value, or the scalar, minus whitespace. The keys in the path are spelled as in the source.
   No line contains any other tab. With `--array-paths`, the path is a JSON array. With
   `--paths`, it is a jq path that `splat` accepts as a pointer, and it selects the value on
   the same line. If a key is repeated in an object, its path selects all of its values.
8. **CSV.** With `--csv`, there is one row, ended by a line feed, for each element of a selected
   array, and one field for each value in that element, except that `[]` gives an empty line, as
   `[null]` does. Reading the rows as CSV gives back the text of every string; every number,
   `true` and `false` as in the source; and the JSON text, minus whitespace, of every nested
   array or object. An empty field without quotation marks is `null`. What is said above of
   lines applies to rows, since a string may contain line breaks.

   With `--tsv`, the same is true, except as follows. Fields are separated by tabs. A field that is
   `\N` stands for `null`. In any other field, `\t`, `\n`, `\r` and `\\` stand for a tab, a line feed, a
   carriage return and a backslash respectively, and there is no other
   special use of a backslash. Each row is one line, and it is
   `[""]`, not `[null]`, that gives the same as `[]`.
9. **Entries.** With `--entries`, there is one line for each member or element:
   `{"key":`, the key as in the source or the index of the element, `,"value":`, the value minus
   whitespace, and `}`. Indices start from 0 in each array.
   A scalar that is itself selected produces no output as it has no key.

`--verbose` adds messages to standard error, and makes no other difference.

Except for `--keys`, which the first does not cover, the second and third follow from the
first and fourth together. The first is not enough by itself: the lines `[],[null` and `""]`
reconstruct `[[],[null,""]]`, but neither is valid JSON.

If the input is cut short, the lines already written are a correct beginning of the full
output. An item is written only once the comma or bracket after it has been read, so an
incomplete number, such as `12` from `123`, is never written. (The one exception needs
`--scalars`: a number at the top level may be ended by the end of the input, so if the
input is cut short there, what is left of it is written.)

## Exceptions

* A scalar, at the top level or selected by a pointer, produces no output or, with
  `--scalars`, one line: the scalar itself.
* A UTF-8 byte order mark at the beginning of the input is skipped, as RFC 8259 allows.
* Strings are not checked for valid UTF-8. Invalid bytes are copied unchanged, so a line
  is only as valid as its source in that respect. The same goes for unpaired surrogates
  such as `"\ud800"`, except that with `--csv` or `--tsv`, one that is in a string, but not in a nested
  value, becomes U+FFFD. A path that contains invalid bytes cannot be used as a pointer.

## Resources

* Memory use depends mainly on the size of the largest item, not on the size of the input.
  Values that no pointer selects, and with `--keys` all values, are checked but not stored.
* Some more memory is needed to keep track of
  * nesting: a byte or two for each array or object that is open at one time, even within a
    value that is not written. For example, 20 million levels took 22 MB;
  * keys: where a pointer leads into an object, each of its keys is held in memory, one at a
    time, both as written and decoded;
  * pointers: the pointers themselves, and how far each has been followed. This depends on
    the pointers, not on the input;
  * paths: with `--paths` or `--array-paths`, the path to the current item.
* Neither deeply nested input nor a long pointer can overflow the call stack.

## Tests

`cargo test --release` runs them all except two. The stress tests take about half a minute,
and run only on request:

```
cargo test --release --test stress -- --ignored
```

If [DuckDB](https://duckdb.org/) is installed, the following command
will check that the invocation of duckdb's read_csv() as shown in
README.md reads the output of `--csv` correctly. It takes about 20
seconds:

```
cargo test --release --test duckdb -- --ignored --nocapture
```

| File | What it tests |
|---|---|
| `tests/splat.test` | the command, case by case, in a format modelled on jq's `tests/jq.test`: arguments, one line of input, and the expected output, with `%%FAIL` marking cases that must fail |
| `tests/invariants.rs` | the invariants above, on thousands of generated documents; also that it makes no difference how the input is delivered or where the end of the input buffer falls |
| `tests/cli.rs` | the command with files, pipes and unusual arguments; its data is in `tests/data/` |
| `tests/stress.rs` | the claims under "Resources", with enormous inputs, very deep nesting and very long pointers. The input is generated as it is read, and each case runs in a sandbox: a memory allocator that enforces a limit, which is 100 KB unless an item, the nesting or the pointer is itself enormous |
| `tests/duckdb.rs` | that DuckDB reads the output of `--csv` exactly, on 300 files full of awkward strings |
| `src/lib.rs` | the parts: scanning, pointers, error positions, stack use |

[COVERAGE.md](COVERAGE.md) shows which combinations of options, kinds of pointer and types
of value the cases in `tests/splat.test` cover.

## Testing the tests

The tests themselves have been checked by *mutation testing*: a small bug is planted in the
program, such as `<` changed to `<=`, and all but the stress tests are run. If none of them
fails, the tests have a gap. This is repeated with many different bugs, one at a time.

A first run found gaps, and tests were added to close them. Then, on 30 December 2026,
[cargo-mutants](https://mutants.rs/) 27.1.0 was run again, with the tests as they are now
and the source code of version 0.4.6:

| Planted bugs | Number |
|---|---:|
| Caught because a test failed | 422 |
| Caught because the tests did not finish in time | 29 |
| Not caught | 1 |
| Rejected by the compiler | 9 |
| **Total** | **461** |

The one that was not caught does not change what `splat` does. It disables a check in
`decode_string`, that `\u` is followed by four more characters, but the scanner has already
rejected any string in which it is not.

These bugs are simple ones, so the results say more about gaps in the tests than about the
correctness of the program. To repeat the check (about 12 minutes with two processors):

```
cargo install cargo-mutants --locked
cargo mutants -j2 --timeout 25 -o /tmp
```

The details are then in `/tmp/mutants.out`.
