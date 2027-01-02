# Cookbook

`splat` is most likely to be helpful when a JSON file is very large, or
when what is wanted is awkward to extract or not in the form expected
by a particular program.  Here we present some recipes for using
`splat` with these [programs](#versions):

* [ClickHouse](#clickhouse)
* [DuckDB](#duckdb)
* [jq](#jq)[^jq]
* [pandas](#pandas)
* [Polars](#polars)
* [PostgreSQL](#postgresql)
* [command-line tools](#command-line-tools) such as `awk` and `split`

The recipes may also be useful in connection with other tools, such as
[Tad](https://www.tadviewer.com/), a viewer for tabular data.

The first recipe, however, is for creating recipes of your own with the help of
[Claude](https://claude.ai/).

## Using Claude.ai

To use [Claude](https://claude.ai/) to answer a question related to
`splat` or about ingesting JSON in general, it will do best if you tell it:

1. **Where to read about `splat`.** Give it these addresses, or attach the files:
   * https://raw.githubusercontent.com/pkoppstein/json-splat/main/README.md
   * https://raw.githubusercontent.com/pkoppstein/json-splat/main/COOKBOOK.md

2. **What your JSON looks like.** There is no need to upload a large file: the keys and an item or
   two are usually enough. Replace anything confidential first.  Feel
   free to use `splat` to give an idea of what the JSON contains, e.g.

   ```
   splat --keys quakes.json
   splat .features quakes.json | head -n 2
   ```

3. **What you want, and which programs you have.**

4. **Mention anything unusual** -- such as missing values or NUL
   characters in strings.

Claude does make mistakes but responds well to reports of problems, so
we suggest using its response on a small file so the results can be
checked, and reporting any issues back to Claude.

## Sample files

The following recipes use these files:
```
$ cat people.json
{"people": [{"id": 1, "name": "Ann", "tags": ["x", "y"]}, {"id": 2, "name": "Bo \"B\"", "tags": []}]}

$ cat byid.json
{"n-17": {"name": "Ann", "age": 31}, "n-23": {"name": "Bo", "age": 45}}

$ cat table.json
{"columns": ["id", "name", "note"], "data": [[1, "Ann", "a\tb"], [2, "Bo", null], [3, "C, \"D\"", "line 1\nline 2"]]}
```

## jq

To select or transform items one at a time, so that memory use stays small:

```
$ splat .people people.json | jq -c 'select(.id > 1) | {id, name}'
{"id":2,"name":"Bo \"B\""}
```

To compute something from all the items together, here the number of tags, without holding them all in memory:

```
$ splat .people people.json | jq -n 'reduce inputs as $p (0; . + ($p.tags | length))'
2
```

## Command-line tools

Without any options, `splat` emits one item per line, so line-by-line
tools can be used:

```
splat .people people.json | wc -l                  # how many items are there?
splat .people people.json | head -5                # the first five
splat .people people.json | shuf -n 5              # five at random
splat .people people.json | split -l 100000 - part-      # files of 100,000 items each
diff <(splat old.json) <(splat new.json)           # which items have changed?
```

(For `shuf` on a Mac, see the footnote.[^shuf])

To select rows and columns of an array of arrays by number, use `--tsv`, which always writes a row as one line:

```
$ splat --tsv .data table.json | awk -F'\t' '$1 > 1 {print $2}'
Bo
C, "D"
```

## DuckDB

To ingest an array of objects:

```
splat .people people.json |
  duckdb -c "FROM read_json('/dev/stdin', format='newline_delimited')"
```

To ingest an object whose keys are data:

```
$ splat --entries byid.json |
    duckdb -c "SELECT key AS id, value.* FROM read_json('/dev/stdin', format='newline_delimited')"
┌─────────┬─────────┬───────┐
│   id    │  name   │  age  │
│ varchar │ varchar │ int64 │
├─────────┼─────────┼───────┤
│ n-17    │ Ann     │    31 │
│ n-23    │ Bo      │    45 │
└─────────┴─────────┴───────┘
```

To ingest an array of arrays, see [README.md](README.md#csv).

To ingest an array of arrays together with the names of the columns, if these are elsewhere in the
same file:

```
{ splat .columns table.json | jq -rs '@csv'; splat --csv .data table.json; } |
  duckdb -c "FROM read_csv('/dev/stdin', header=true, delim=',', new_line='\n',
                           allow_quoted_nulls=false)"
```

## Polars

To ingest only some of the objects in an array, here those with an `id` greater than 1:

```
splat .people people.json > people.jsonl
```
```python
import polars as pl
pl.scan_ndjson('people.jsonl').filter(pl.col('id') > 1).collect()
```

With `scan_ndjson`, nothing is read until `collect()` is called, and then Polars keeps only what
was asked for. (`read_ndjson` would load everything first.)

To ingest an object whose keys are data:

```
splat --entries byid.json > byid.jsonl
```
```python
pl.scan_ndjson('byid.jsonl').rename({'key': 'id'}).unnest('value').collect()
```

To ingest an array of arrays:

```
splat --csv .data table.json > table.csv
```
```python
pl.scan_csv('table.csv', has_header=False, new_columns=['id', 'name', 'note']).collect()
```

Polars rejects lines that are not objects, so for an array of strings, say, use `--entries`.

## pandas

To ingest an array of objects, 100,000 at a time:

```
splat .people people.json > people.jsonl
```
```python
import pandas as pd
for chunk in pd.read_json('people.jsonl', lines=True, chunksize=100_000):
    print(len(chunk))
```

## PostgreSQL

To ingest an array of arrays, where the table `rows` has the right columns:

```
splat --tsv .data table.json | psql -c '\copy rows from stdin'
```

To ingest selected fields from an array of objects:

```
psql -c 'create table people (id int, name text)'
splat .people people.json |
  jq -c '[[.id, .name]]' |
  splat --tsv |
  psql -c '\copy people from stdin'
```

The double brackets are needed because `splat --tsv` expects an array of rows: see
[README.md](README.md#rows).

To ingest anything else, one item per row, into a table with a single `jsonb` column:

```
psql -c 'create table docs (doc jsonb)'
splat .people people.json |
  psql -c "\copy docs from stdin (format csv, quote e'\x01', delimiter e'\x02')"
```

The two control characters, which cannot occur in JSON unless they are escaped, prevent
PostgreSQL from giving a special meaning to the quotation marks, commas and backslashes in the JSON.

A PostgreSQL string cannot contain the `NUL` character (U+0000,
written `\u0000` in JSON).  If the data does contain `NUL`, the
`jsonb` recipe above will stop with an error, but the recipes with
`--tsv` may lose data without warning. To be safe, remove the NULs:

```
splat --tsv .data table.json | tr -d '\000' | psql -c '\copy rows from stdin'
```

## ClickHouse

To ingest an array of objects, and an array of arrays:

```
splat .people people.json > people.jsonl
splat --tsv .data table.json > table.tsv
```
```sql
SELECT id, name, tags FROM file('people.jsonl', 'JSONEachRow');
SELECT * FROM file('table.tsv', 'TabSeparated', 'id Int32, name String, note Nullable(String)');
```

## Back to a single JSON value

To convert a stream of JSON values into an array, without holding the array in memory:

```
{ echo '['; splat .people people.json | sed '$!s/$/,/'; echo ']'; }
```

To reconstruct an object from the default output of splat:

```
splat byid.json | jq -cn 'reduce inputs as $x ({}; . + $x)'
```

To reconstruct an object from the output of `--entries`:

```
splat --entries byid.json | jq -cn '[inputs] | from_entries'
```

## Versions

jq 1.8.2, DuckDB 2.0.1, Polars 2.2.0, pandas 3.0.5, PostgreSQL 16.15 and ClickHouse 26.12.1 (by way of
[chDB](https://github.com/chdb-io/chdb) 4.6.0) in December 2026.

## Footnotes

[^jq]: Besides the original (C-based) version of jq, there are several implementations suitable for "Big Data",
including gojq (Go), and jaq and njq (Rust).

[^shuf]: `shuf` belongs to the GNU core utilities, which macOS does not include. They can be
installed with `brew install coreutils`.
