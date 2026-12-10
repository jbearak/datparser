# datparser (development version)

## Changes to what `read_fixed_width()` returns

* A numeric field of `-0` equals `0` in `IF` conditions, as it already
  did in recodes; `IF X = 0 THEN DELETE` dropped `00` but kept `-0`.
* A code that a recode sends to `.a`, and a later one to `.b`, is
  labelled only under `.a`, where the value goes; unless a statement
  between them can bring the code back.
* `INPUT` reading a variable that `INPUT()` made is now an error, as
  the other order was; the variable kept the `INPUT()` value though the
  warning said it read the last columns.

## Bug fixes

* Crafted files can no longer hang R or fill its memory:
  `read_fixed_width()` refuses a data or setup path that is not a
  regular file, such as a pipe or `/dev/zero`; refuses names longer
  than 32 characters, which a FORMAT or VALUE list could copy into
  gigabytes; stops listing warnings after 1,000; and refuses a `/*`
  comment that is not closed, which dropped the rest of the setup
  without a word.
* `n_max = 0` and `col_select = character(0)` no longer hand R's empty
  vectors to Rust as slices, which was undefined behaviour.

# datparser 0.1.1

Released 2026-12-01.

## New features

* `read_fixed_width()` warns when `INPUT` reads two variables from
  column ranges that run into each other with neither inside the other,
  such as `Q1 1-4` and `Q2 4-7`, which usually means a misprinted
  column in the setup. Both are still read as given. A range wholly
  inside another, such as a record type or a recode over its parts,
  gets no warning.

# datparser 0.1.0

The first release, 2026-11-29. Until 1.0.0, a version may change
what `read_fixed_width()` returns; this file says when one does, under
"Changes to what `read_fixed_width()` returns". Dates are when each
change reached the main branch.

## Documentation

* New help pages: `?datparser` (troubleshooting, speed and memory, how
  the package is tested, and a guide for asciiSetupReader users),
  `?datparser_setup` (the SAS statements the reader runs, skips and
  stops at), `?datparser_missing`, `?datparser_conditions` (warnings
  and errors) and `?datparser_nsfg` (reading CDC's NSFG files, with a
  table pairing each setup with its data file).
* The help now says what was undocumented or misstated before:
  statements inside an `IF ... THEN DO;` block run on every record;
  whether a column is integer or double, and the warnings about bad
  values, depend on every record the setup keeps, while a tagged NA
  makes a column double only when it is in the rows returned; columns
  count bytes; `RECFM=FB` works like `RECFM=F`.
* The README's "Tests and the oracle" now summarizes the three
  comparisons behind the reader. It, `?datparser` and `?datparser_nsfg`
  say where the `.dta` files of the NSFG cross-format check get their
  layout: CDC's Stata dictionaries for 2002 on, the SAS setups before
  that.
* `scripts/bench-fixed-width.R` times `read_fixed_width()` against
  asciiSetupReader and readr on a long and a wide file and measures
  peak memory; the README and `?datparser` give its results.

## New features

* `read_fixed_width(include_commented_recodes = TRUE)` applies the
  missing-value recodes a setup has put in a comment for the user to
  turn on ([#4](https://github.com/jbearak/datparser/pull/4), 2026-11-28). The default is unchanged.
  Since [#8](https://github.com/jbearak/datparser/pull/8) (2026-11-29), every commented rule that sets a variable to missing runs as
  it would uncommented: `IN` lists, ranges such as `X >= 97`, tests of
  another variable and strings set to blank, which were skipped with a
  warning, now run too.

## Changes to what `read_fixed_width()` returns

* An `IF` condition may test a variable against a list,
  `X IN (98, 99)`, which reads as `X = 98 OR X = 99`, so
  `IF X IN (98, 99) THEN X = .;` is a recode. Such statements were
  skipped with a warning before ([#8](https://github.com/jbearak/datparser/pull/8), 2026-11-29).
* A value label with stray quotes, such as `2 = ""DAY AFTER" PILL"` in
  one of CDC's 2002 setups, is read from its first quote to the last on
  its line, with a warning, and listed first in the read's warning.
  Before, that code got an empty label and the next code none ([#3](https://github.com/jbearak/datparser/pull/3),
  2026-11-28).

## Moved from dta-parser

* `read_fixed_width()` moved here from dta-parser, with the Rust reader
  and its tests ([#1](https://github.com/jbearak/datparser/pull/1), 2026-11-10). The setup warning's class is now
  `datparser_fixed_width_warning`; it also keeps
  `datakit_fixed_width_warning`, its class before.

## Tests

* An opt-in test compares `read_fixed_width()` on CDC's NSFG `.dat`
  files with dtaparser's `read_dta()` on `.dta` files made from the same
  survey files ([#2](https://github.com/jbearak/datparser/pull/2), 2026-11-28).
