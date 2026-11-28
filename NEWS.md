# datparser 0.0.9000 (development version)

datparser has not had a release yet. Until 1.0.0, a version may change
what `read_fixed_width()` returns; this file says when one does.

## Documentation

* New help pages: `?datparser`, `?datparser_setup` (the SAS statements
  the reader runs, skips and stops at), `?datparser_missing`,
  `?datparser_conditions` (warnings and errors) and `?datparser_nsfg`
  (reading CDC's NSFG files).
* `scripts/bench-fixed-width.R` times `read_fixed_width()` against
  asciiSetupReader and readr; the README gives its results.

## New features

* `read_fixed_width(include_commented_recodes = TRUE)` applies the
  missing-value recodes a setup has put in a comment for the user to
  turn on (#4).

## Changes

* A value label with stray quotes, such as `2 = ""DAY AFTER" PILL"` in
  one of CDC's 2002 setups, is read from its first quote to the last on
  its line, with a warning, and listed first in the read's warning.
  Before, that code got an empty label and the next code none (#3).

## Moved from dta-parser

* `read_fixed_width()` moved here from dta-parser, with the Rust reader
  and its tests (#1). The setup warning's class is now
  `datparser_fixed_width_warning`; it also keeps
  `datakit_fixed_width_warning`, its class before.

## Tests

* An opt-in test compares `read_fixed_width()` on CDC's NSFG `.dat`
  files with dtaparser's `read_dta()` on `.dta` files made from the same
  survey files (#2).
