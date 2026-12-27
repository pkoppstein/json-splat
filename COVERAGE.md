# Functional coverage of `splat` testing

The 162 command-line cases in [`tests/splat.test`](tests/splat.test) exercise
all five output modes with each of four ways to select values.

| What the cases exercise | Combinations covered |
|---|---:|
| Output mode × selection method × selected value type | 60 of 60 |
| Output mode × selection method with malformed JSON | 20 of 20 |
| Output mode with multiple input sources | 5 of 5 |

The counts describe expected behavior in this test file. For the guarantees
and the other test suites, see [CORRECTNESS.md](CORRECTNESS.md).

## Expected exit status

| Status | Expected outcome | Cases |
|:---:|---|---:|
| 0 | Success, including cases with no output | 102 |
| 1 | Malformed JSON (39) or a file error (1) | 40 |
| 2 | Command-line error | 20 |
| | **Total** | **162** |

The 20 command-line errors cover invalid pointer syntax (6), overlapping
pointers (6), incompatible options (4), missing pointer arguments (2),
and unknown options (2).

## Selection methods

Both matrices use the same four columns.

- **Root** selects each whole document, either by default or with the empty pointer.
- **Positional** uses one nonempty pointer before the file arguments, as in `splat /a -`.
- **One `-p`** uses one distinct nonempty pointer supplied by option.
- **Several `-p`** uses two or more distinct pointers supplied by option.

Identical pointers count once. The tables group `--pointer` and `--pointer=…`
with `-p`, and `--kv` with `-k`.

## Successful cases by selected value type

Each cell gives three case counts in the order **array / object / scalar**.
For example, `9 / 4 / 2` means that nine cases select a nonempty array,
four select a nonempty object, and two select a scalar.

| Output mode | Root | Positional | One `-p` | Several `-p` |
|---|:---:|:---:|:---:|:---:|
| Default | 9 / 4 / 2 | 31 / 3 / 2 | 5 / 1 / 1 | 8 / 2 / 1 |
| `-k` | 1 / 4 / 1 | 2 / 2 / 1 | 1 / 2 / 1 | 1 / 1 / 1 |
| `--keys` | 1 / 3 / 1 | 1 / 1 / 1 | 1 / 1 / 1 | 1 / 2 / 1 |
| `--scalars` | 2 / 2 / 3 | 2 / 1 / 2 | 1 / 1 / 1 | 1 / 1 / 3 |
| `-k --scalars` | 1 / 2 / 2 | 1 / 1 / 1 | 1 / 1 / 1 | 1 / 1 / 1 |

The type is that of the **selected value**, before splatting. For example,
on input `[1,[2],{"a":3}]`, the pointer `/-` selects all three types.
With `--keys`, the only output is `"a"`. The case also checks that the
scalar and array produce no output.

Each case counts once for each type it selects. Cases that select only empty
containers or match nothing count as successes but contribute no entries to
this matrix. The matrix counts therefore need not sum to 102.

## Malformed JSON

Each cell counts cases that expect status 1 for a JSON syntax error.
The [test runner](tests/cases.rs) checks the expected output, including any
items emitted before the error, and the diagnostic, including its byte offset.

| Output mode | Root | Positional | One `-p` | Several `-p` | Total |
|---|---:|---:|---:|---:|---:|
| Default | 8 | 4 | 1 | 1 | 14 |
| `-k` | 1 | 1 | 1 | 1 | 4 |
| `--keys` | 3 | 1 | 1 | 1 | 6 |
| `--scalars` | 7 | 2 | 1 | 1 | 11 |
| `-k --scalars` | 1 | 1 | 1 | 1 | 4 |
| **Total** | **20** | **9** | **5** | **5** | **39** |

Examples include errors in unselected values, truncated input, invalid
escapes and numbers, and missing separators between documents. The cases
for `1x` and `1?` check that with `--scalars` both inputs fail but only
`1?` produces the line `1`.

## Multiple input sources

All five modes use the same pair of pointers, `-p /b -p /a`, with
[`small.json`](tests/data/small.json), standard input, and
[`other.json`](tests/data/other.json), in that order. The selected values
change type and order across inputs. The cases check that output follows
source order even when the pointers appear in the opposite order.

A separate case checks that a syntax error in standard input reports a byte
offset relative to that input and stops processing before the final file.

## Running the cases

Run the full set from the repository root or select a group by its heading.

```sh
cargo test --release --test cases
cargo test --release --test cases -- -v 'one pointer, five output modes'
cargo test --release --test cases -- -v 'several pointers across files'
```
