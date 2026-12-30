# NEWS

What changed in each version of `splat`, newest first.

## 0.4.6 (2026-12-30)

* New option `--entries`: write `{"key":key,"value":value}` for each member of an object or
  element of an array, like jq's `to_entries`. See [README.md](README.md#entries).
* New option `--tsv`: like `--csv`, but with tab-separated values, as read by PostgreSQL and
  ClickHouse. See [README.md](README.md#tsv).
* [COOKBOOK.md](COOKBOOK.md), which is new, shows how to use `splat` with other programs.

## 0.4.5 (2026-12-28)

* New option `--csv`: write an array of arrays as CSV, for loading into a table. See
  [README.md](README.md#csv) for details, and [RATIONALE.md](RATIONALE.md), which is new, for
  the reasons behind them.
* With `--csv`, `--verbose` also says whether any rows differ in length from the first.

## 0.4.4 (2026-12-28)

* New option `--verbose` (`-v`): describe on standard error how much was written, and what was
  not and why, for example if a pointer selected nothing. See
  [README.md](README.md#verbose-messages).
* In the library, `splat_report` gives the same information.

## 0.4.3 (2026-12-28)

* New options that show where each item came from. See
  [README.md](README.md#keeping-track-of-paths) for details.
  - `--paths` writes the path to each item, a tab, and its value. The path is a jq path such
    as `.a[0].b`.
  - `--array-paths` does the same, but the path is an array such as `["a",0,"b"]`, for further
    processing with jq.

## 0.4.2 (2026-12-27)

* What to splat can now also be specified by a jq path:
  - `.a[].b` means the same as the JSON Pointer `/a/-/b`.
  - `splat . a.json b.json` is thus equivalent to `splat "" a.json b.json`.
  - See [README.md](README.md#jq-paths) for details.
* `splat` is about 18% faster (as measured on Linux with a 190 MB file).
* Bug fix: when the input was typed at a terminal, ^D had to be typed two or three times to
  end it. Once is now enough, at the beginning of a line.

## 0.4.1 (2026-12-27)

* A UTF-8 byte order mark at the beginning of a file or of standard input is now skipped.
  Previously it was an error.
* On Windows, `splat` now calls itself `splat` in its messages, not `splat.exe`. All the
  tests now pass on Windows, as well as on Linux and macOS.
* The README describes the exit statuses, what `--` does, and what happens when a pointer
  selects nothing.
* There are many more tests, including stress tests that run on request. The tests
  themselves have been checked by mutation testing: see
  [CORRECTNESS.md](CORRECTNESS.md) and [COVERAGE.md](COVERAGE.md).

## 0.4.0 (2026-12-26)

* New option `--keys`: write only the keys of objects. This helps to explore a large
  document, since the values are not stored.
* New option `--scalars`: write a scalar as itself, instead of skipping it.
* In the library, `splat` and `splat_at` now accept `Options`, and `ObjectMode` has a new
  variant, `Keys`.

## 0.3.1 (2026-12-24)

Stricter about malformed input:

* If the input ends right after a number in an array or object, the number is no longer
  written, because it may have been cut short. For example, `[123,45` produced `123` and
  `45`, but the `45` may have been the beginning of `456`; now only `123` is written. The
  exit status was, and is, 1.
* Top-level numbers and literals must now be separated: `truefalse` and `01` used to be
  read as two values each, and are now errors.

Extended:

* File names no longer have to be valid UTF-8.
* There is no longer a limit on the length of a pointer, other than memory and the operating
  system's limit on the command line. Previously, a pointer of about 50,000 tokens, leading
  into a document nested as deeply, could overflow the call stack.

Bug fix:

* An error in writing the output, such as a full disk, was reported as if the input were at
  fault.

[CORRECTNESS.md](CORRECTNESS.md), new in this version, sets out what `splat` guarantees.

## 0.3.0 (2026-12-24)

* JSON Pointers select what to splat, as in `splat /features citylots.json`. The option `-p`
  may be repeated, and the token `-` stands for every element of an array.
* Incompatible change: with two or more arguments, the first is now a pointer. To splat
  several whole files, use `splat '' a.json b.json` instead of `splat a.json b.json`.

## 0.2.0 (2026-12-23)

* The first published version. It splats top-level arrays and objects, with `-k` to write
  keys and values on separate lines.
