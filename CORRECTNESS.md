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
   if several pointers are given.  If more than one
   pointer is specified, then, ignoring equivalent specifications, they must be
   [nonoverlapping](#overlapping-pointers).
7. **Paths.** With `--paths` or `--array-paths`, there is one line for each element, member
   or, with `--scalars`, scalar. The line consists of a path (beginning at the top of the document)
   followed by a tab and the corresponding value minus whitespace. The keys in the path are spelled as in the source.
   No line contains any other tab. With `--array-paths`, the path is a
   JSON array; with `--paths`, it is a jq path that `splat` would
   accept as a pointer, and that would select
   the value on the same line. If a key is repeated in an object, its path selects all of its values.
8. **CSV.** With `--csv`, there is one row, ended by a line feed
   character (LF), for each element of a selected array, and one field
   for each value in that element, except that both `[]` and `[null]`
   yield an empty line. Reading the rows as CSV gives back the text of
   every string; every number, `true` and `false` as in the source;
   and the JSON text, minus whitespace, of every nested array or
   object. An empty field without quotation marks is `null`. What is
   said above of lines applies to rows, since a string may contain line breaks.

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

## Overlapping pointers

To formalize the notion of overlapping pointers, let us consider a pointer, p, and a JSON
document, J. Let S(p, J) be the set of paths, written as by `--array-paths`, of all the values that
p selects in J.

* Two pointers, p and q, are *equivalent* if S(p, J) and S(q, J) are the same for every J. For
  example, `.a`, `."a"` and `/a` are equivalent, whereas `.[]` and `/-` are not: if J is
  `{"-":1}`, the first selects nothing, and the second selects the `1`.
* Two pointers, p and q, *overlap* if there is a J for which some path in one of S(p, J) and S(q, J)
  is the same as, or the beginning of, some path in the other. In other words, one pointer can
  select a value that is the same as, or inside, a value that the other selects.

Before reading any input, `splat` winnows the specified collection of pointers, keeping only one of
any that are equivalent. If any two of the remaining pointers overlap, it reports an error and
exits with status 2.

The two notations do not correspond one to one, because what a step of a JSON Pointer selects can
depend on whether it is applied to an object or to an array:

| Step | In an object, the value of the key | In an array |
|---|---|---|
| `/0` | `0` | the first element |
| `/-` | `-` | every element |
| `/a` | `a` | nothing |
| `."0"` | `0` | nothing |
| `[0]` | nothing | the first element |
| `[]` | nothing | every element |

For this reason, `splat` does not translate one notation into the other. For each step, it records
the key and the elements that the step can select. Two steps are *compatible* if they have a key
or an element in common, and two pointers are taken to overlap if their first steps are compatible,
and their second steps, and so on until the shorter pointer ends. This is correct because:

* **No overlap is missed.** If a value selected by one pointer is inside, or the same as, a value
  selected by the other, then the way to it from the top of the document begins with steps that
  both pointers allow, so these steps are compatible.
* **No pointers are rejected without reason.** If the steps are compatible, a document that shows
  the overlap can be built from them: at each level, an object with the key they have in common,
  or an array with the element. For `/-/0` and `."-"[0]`, for example, `{"-":[1]}` is such a
  document, as both select the `1`.

Since the input plays no part in this, two pointers may be rejected even though they would not
select the same value in the input at hand. If the top level is known to be an array, for example,
`.[][0]` can be used instead of `/-/0`. It does not overlap with `."-"[0]`.

On 1 January 2027, this was checked by comparing `splat` with an independent program that applies
the definition directly, by trying every path through a document. All 844 pointers that have at
most three steps, each of them one of `/0`, `/1`, `/-`, `/a`, `/01` and `/` or one of `[0]`,
`[1]`, `[]`, `."0"`, `."-"`, `.a`, `."01"` and `.""`, were compared with each other, in both
orders. There were no differences in the 712,336 pairs. (This program is not currently included in
the tests below.)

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
and the source code of version 0.4.6, except for a later change to one error message:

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
