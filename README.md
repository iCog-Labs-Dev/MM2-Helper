# MORK Helper Extension Package

Helper extension package for MORK grounding functions.

Current helpers included:

- `partitions`
- `is_var`
- `vars_to_indices`
- `indices_to_vars`
- `indexed_vars_in_expr`
- `freshen-pattern`
- `factorial`
- `falling_factorial`
- `beta_cdf_f64`
- `kld_f64`
- `count-fast`, an installable streaming sink for counting complete support
  assignments without retaining every matched binding
- `count-min`, a sink that answers whether at least N distinct matches exist,
  and can stop the query as soon as they do
- `count-factorized`, an exact grouped counter for ordinary atom-space
  conjunctions that avoids enumerating their Cartesian result; unsupported
  query shapes automatically use the streaming matcher

The grouped counter seeks each clause's fixed byte prefix, aggregates private
variables immediately, and joins the smallest available factor tables first.
Stored variables that require unification trigger the streaming fallback,
including variables along an otherwise fixed prefix. Factor tables are local
to a query; there is no persistent cache of mutable atom-space contents.

Tuple/list helpers such as `length`, `car`, `cdr`, `cons`, and `decons`
are intentionally not implemented here anymore. They are provided by
[`mm2-stdlib`](https://github.com/abnsol/mm2-stdlib), so install/register
`mm2-stdlib` alongside this package when your MM2 code uses those functions.

Example:

```lisp
(pure (factorial-result $out) $out
  (i64_to_string (factorial (i64_from_string 5))))
```

Safe binomial-style usage:

```lisp
;; C(n,k) = falling_factorial(n,k) / factorial(k)
(pure (choose-result $out) $out
  (i64_to_string
    (div_i64
      (falling_factorial (i64_from_string 25) (i64_from_string 3))
      (factorial (i64_from_string 3)))))
```

Beta CDF usage:

```lisp
(pure (beta-cdf-result $out) $out
  (f64_to_string
    (beta_cdf_f64
      (f64_from_string 2.0)
      (f64_from_string 3.0)
      (f64_from_string 0.5))))
```

KLD usage over two CDF tuples:

```lisp
(pure (kld-result $out) $out
  (f64_to_string
    (kld_f64 (' (0.5 1.0)) (' (0.5 1.0)))))
```


## Direct `indices_to_vars` calls

The installer handles both substitution and guard-based unification in MORK.
Direct conversions create fresh variables independent of the surrounding
template. Nested conversions keep the default evaluator behavior. Run
`tests/check-indices-to-vars.sh` to verify repeated labels after installation.

## Exact support with `count-factorized`

```metta
(exec 0
  (, (likes $person $food) (knows $person $friend))
  (O (count-factorized (support $n) $n)))
```

For each person, the counter multiplies the number of foods by the number of
friends and sums those products. It emits `(support 0)` when nothing matches.
Use one output variable for the count. The output must be independent of
the query bindings. The optimized path requires a single sink. With multiple
sinks, the counter counts matches from the streaming matcher.

Run `tests/check-counts.sh` after installation to check all three counters.
Set `MORK_BIN` to select a particular MORK executable.

## `count-min`: threshold support check

```lisp
(count-min <N> <output> <result> <source>)
```

`<result>`, a variable that appears in `<output>`, becomes `true` if at least
`N` distinct values of `<source>` match, otherwise `false`.

The query stops early only when `<output>` has no variable other than
`<result>` at the time the exec runs, and every sink of that exec is a
`count-min` that has reached its threshold. To get that for many candidates,
spawn one exec per candidate:

```lisp
(exec 0
  (, (node $n))
  (, (exec 1
       (, (edge $n $v))
       (O (count-min 2 (frequent $n $ok) $ok $v)))))
```

Otherwise matches are grouped by output, as with `count`, and every match is
visited. In that case a group with no matches produces no result, and the sink
is somewhat slower than `count`.

### Measured

500,000 matching facts, one output, on Intel(R) Core(TM) i3-10110U CPU @ 2.10GHz with 7.6 GiB RAM, MORK `45bdb9a`:

| Case | Time | Unifications |
|---|---|---|
| `count` | about 400 ms | 500,001 |
| `count-min`, threshold 10 (reached) | under 1 ms | 10 |
| `count-min`, threshold 500,001 (never reached) | about 485 ms | 500,000 |

Peak memory was about 77 MB for both `count` and the unreached case.

## What this package does

This package applies a small patch to a MORK checkout:

1. Copies `helper_ext.rs` and `factorized_count.rs` into `kernel/src/`
2. Wires module/import/registration and the helper-owned `count-fast`, `count-min`, and
   `count-factorized` sink dispatchers into kernel sources
3. Builds MORK release binary
4. Installs a user-level `mork` launcher so the binary can be run without an absolute path

## Requirements

- `git`
- Rust toolchain (nightly-compatible for MORK)
- `cargo`
- `perl`
- `rg` (ripgrep)

## Quick Start (from GitHub)

```bash
git clone https://github.com/tezena/MM2-Helper.git
cd MM2-Helper
bash setup_mork_helper_ext.sh /absolute/path/to/MORK
```

If `/absolute/path/to/MORK` does not exist, the script clones upstream MORK there automatically.
It also ensures a sibling `PathMap` checkout exists in the same parent directory as your chosen MORK path, cloning `https://github.com/Adam-Vandervorst/PathMap.git` when needed.

After the build, the script installs a `mork` launcher into a user-writable bin directory.
It uses `~/.local/bin`.
If needed, it appends that directory to `PATH` in your common bash and zsh startup files.
If `mork` already exists there and points somewhere else, the script stops instead of replacing it.

## Run MORK

```bash
mork run your_file.metta
```

## Re-run after updates

If you update this package later, run the setup command again:

```bash
bash setup_mork_helper_ext.sh /absolute/path/to/MORK
```

The script is designed to be repeatable and keeps wiring in sync.
