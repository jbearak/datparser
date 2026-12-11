# datparser (development version)

## Changes to what `read_fixed_width()` returns

* A commented `PROC FORMAT` whose header holds anything but its
  options, such as `/* PROC FORMAT is shown here for reference; VALUE
  flag 1='Retired'; RUN; */`, stays a comment. Its `VALUE` replaced the
  setup's live one. `LIBRARY=`, `CNTLOUT=`, `FMTLIB` and the other
  options still read.
* A commented `FORMAT` that gives a format with no name before it,
  `/* FORMAT X flag8.2 retired.; */` or `/* FORMAT X flag. 8.; */`,
  stays a comment. It gave `X` `flag`'s labels. Uncommented, the loose
  format is ignored, as before.
* A commented `FORMAT` that gives both `flag.` and a format with
  decimals stays a comment if it names a variable not yet defined, as
  one of decimal formats alone does: `INPUT X 1 @; /* FORMAT X flag8.2
  Y flag.; */ INPUT Y 2;` labelled both.
* `INFILE '("a.dat")'` names `a.dat`. After `INFILE 'a.dat'` it was an
  error, as if it named another file.
* `INFILE (f)` no longer warns that `f` is an option it does not read,
  and `INFILE (obs)` no longer warns that `OBS` is ignored.
* An `INFILE` that names a list of files, `INFILE ('a.dat' 'b.dat')`
  or `INFILE '("a.dat" "b.dat")'`, is an error, and so is one naming a
  fileref that `FILENAME f '("a.dat" "b.dat")'` gives a list. So is a
  wildcard in either, `INFILE 'dir/*.dat'`. SAS reads every file; only
  `file` was read. A list may name a fileref, `INFILE ('a.dat' b)` or
  `FILENAME c ('a.dat' b)`: such a list was read as `a.dat` alone.
* A commented `FORMAT` with decimals, `/* FORMAT X flag8.2; */`, is
  read as `/* FORMAT X flag8.; */` is: it stayed a comment, and `X` had
  none of `flag`'s labels. In a comment whose formats all have
  decimals, only those an earlier `VALUE` defines are read: a SAS
  format there, such as `COMMA8.2` or `8.2`, takes no labels away. One
  that also gives a format without decimals is read whole, as
  uncommented: `/* FORMAT X flag8.2 Y 8.; */` takes `Y`'s labels away.
  Either kind stays a comment if none of its formats is the setup's, or
  if it names a variable not yet defined, by `INPUT` or an assignment
  before it: prose such as `/* FORMAT X flag8.2 was added in 2020; */`
  gave `X` `flag`'s labels.
* A second `INFILE` naming a list of one other file,
  `INFILE ('a.dat'); INPUT A 1 @; INFILE ('b.dat');`, is an error, as
  one naming the other file without the brackets was: every such list
  was taken for the same file, and the next `INPUT` read `file`.
* A text that `IF` assigns warns when the string's length cuts it inside
  a UTF-8 character, which is dropped: `S = 'é'` made a one-column `S`
  blank without a word.
* A string field that is a lone `.` warns when an `IF` compares that
  variable with a text for which `.` and blank differ. SAS's column
  input reads it as blank, so `IF S = ' ' THEN DELETE;` drops the
  record in SAS and kept it here without a word. The value stays `.`,
  as asciiSetupReader reads it.
* A `FORMAT` with decimals keeps the setup's value labels: `FORMAT X
  flag8.2;` dropped `flag`'s labels, where `flag8.` kept them.
* `IF` setting a string to a missing number, such as `S = .A`, is an
  error, as setting it to any other number is. It made `S` blank. A
  commented recode that does is skipped with a warning.
* A numeric `LENGTH` naming a variable that a later `INPUT` reads as a
  string, `LENGTH S 8; INPUT S $ 1;`, is an error, as it is in SAS.
* An `INPUT(S, w.)` width outside 1 to 32 is an error. `INPUT(S, 0.)`
  gave missing values without a word.
* A `LABEL` before `INPUT` no longer silences the warning that a
  character `FORMAT` after it, such as `$CHAR1.`, sets the string's
  length in SAS: `LABEL S='Code'; FORMAT S $CHAR1.; INPUT S $ 1-2;`
  read `AB` where SAS keeps `A`, without a word.
* An `INFILE` option the reader does not know, such as `STOPOVER`, and
  a `RECFM` other than `F`, `FB`, `V`, `VB` or `D` warn. `MISSOVER`,
  `TRUNCOVER`, `PAD`, `END=` and the like stay silent.
* `INFILE ... RECFM=N` is an error. It read the stream of bytes as
  lines, so a file of 512 bytes without line breaks read through
  `LRECL=256` gave one row, not two.
* An `INFILE` naming a fileref that `FILENAME` gives a list of files,
  `FILENAME f ('a.dat' 'b.dat')`, is an error. SAS reads every file in
  the list; only `file` was read.
* `OPTIONS LRECL=` warns when no `INFILE` gives `LRECL`. SAS cuts the
  records at it; every byte was read.
* With `MULTILABEL`, a value that `VALUE` gives two labels keeps the
  first, the one SAS shows. It kept the last.
* A `VALUE` option other than `MULTILABEL`, `NOTSORTED`, `DEFAULT=`,
  `MIN=` and `MAX=`, such as `FUZZ=`, warns. With `FUZZ=.2`, SAS labels
  2.1 with 2's label; here only 2 has it.
* A text that `IF` assigns warns when the string's length cuts it to
  end in a tab: `S = 'A<tab>B'` makes a two-column `S` `A<tab>`, which
  the reader compares as `A`.
* A `LABEL` in the DATA step that names a variable before `INPUT`
  defines it counts as defining it, as `LENGTH` and `FORMAT` do, so a
  `FORMAT _NUMERIC_` or `_ALL_` after it gives that variable its value
  labels. `LABEL B='Second'; FORMAT _NUMERIC_ yes.; INPUT A 1 B 2;`
  dropped `B`'s value labels without a word.
* An `LRECL` followed by anything but the next option is an error.
  `LRECL=1-2` was read as `LRECL=1`, so `RECFM=F` split the file into
  records of one byte.
* `INFILE ... FILEVAR=` is an error. The values were read from `file`,
  not from the files the variable names.
* A `VALUE` whose options in parentheses have no `)` before its first
  label is an error. `VALUE f ( 1='one' 2='two';` took the labels for
  options and dropped them all.
* A text that `IF` compares or assigns and that ends in a tab, or in
  other white space that is not a blank, warns. The reader drops the
  tab, as it drops a field's trailing tabs, so `IF S = 'A<tab>' THEN
  DELETE` deletes the record `A `, which SAS keeps.
* Texts are compared as SAS compares them, the shorter padded with
  blanks: a string `A` followed by byte 1 was above `'A'`, and is now
  below it.
* `LABEL X = ' '` takes `X`'s label away, as in SAS. It was a label of
  one blank.
* A short record that `IF ... THEN DELETE` drops after `INPUT` read
  past its end counts in the short-records warning. SAS's default
  `FLOWOVER` reads the missing fields from the next line, so the
  records after it differ from SAS's; it was dropped without a word.
* A `FORMAT` in the DATA step that names a variable before `INPUT`
  defines it, or one `INPUT` never defines, warns as `LENGTH` does:
  SAS makes the column there.
* A numeric `LENGTH` (or `DEFAULT=`) under 8 bytes warns when a value
  read needs more bytes: SAS stores 8193 in 3 bytes as 8192. Values are
  still read in full.
* `INFILE`'s `EXPANDTABS` is still ignored, now with a warning.
* A double-quoted label, value label or compared text that holds
  `%name` or `&name` warns: SAS resolves the macro reference there.
* A character format (`$CHAR1.`, `$1.`, `$f.`) that a `FORMAT` in the
  DATA step gives a string before `INPUT` or `LENGTH` defines it warns: SAS takes
  the string's length from the format, so `FORMAT S $CHAR1.;` before
  `INPUT S $ 1-2;` makes `S` one byte. `S` is still read from all its
  columns.
* A double-quoted text in a commented recode the reader runs warns
  about `%name` and `&name` as the same live statement does.
* `PROC FORMAT CNTLIN=` warns that it is ignored: the formats it would
  read from a data set add no value labels.
* A numeric `LENGTH` with a list, such as `LENGTH X1-X3 3;`, warns that
  the names inside the list are not given its length, so values SAS
  would store less precisely there are not warned about.
* A variable named `_N_` or `_ERROR_` warns: SAS never writes these
  automatic variables to the data set.
* A text assigned to a string is cut to the string's columns, as SAS
  cuts it: after `INPUT S $ 1; IF S = 'x' THEN S = 'AB';`, `S` is `A`,
  so a later `IF S = 'A'` matches.
* `._` is below `.` in conditions. It was read as `.`, so a blank `X`
  matched `IF X = ._`, and `IF X < .` missed an `X` set to `._`. A
  value that stays `._` is still read as `.`.
* A commented recode with a `;` inside quotes, such as
  `/* IF S = ';' THEN X = .; */`, is read as one rule. It was cut at
  the `;` and dropped without a word.
* A commented recode of a code an earlier commented recode named is
  kept when a statement in between sets the variable to that code
  again: with `/* IF X = 9 THEN X = .A; */ IF X = .A THEN X = 9;
  /* IF X = 9 THEN X = .B; */`, the 9 stayed 9 rather than `.B`.
* A second `INFILE` that names another file is an error. Its `INPUT`
  read the first file.
* `FORMAT _ALL_` (or `_NUMERIC_` or `_CHARACTER_`) applies only to the
  variables defined before it, as in SAS.
* `OPTIONS OBS=` and `FIRSTOBS=`, `ENCODING` and `TERMSTR` on
  `FILENAME`, and `TERMSTR` on `INFILE` are still ignored, now with a
  warning.
* A numeric `LENGTH` before `INPUT` warns when it names a variable
  `INPUT` never defines, which SAS makes a column of missing values, or
  names variables in another order than `INPUT`, which SAS follows.
* A `VALUE` defined again under another `PROC FORMAT LIBRARY=` warns:
  the last definition is used, whatever `FMTSEARCH` chooses.
* A macro definition (`%MACRO name; ... %MEND;`) is an error. Its
  statements were read as the DATA step's, so an `IF X = 1 THEN X = 9;`
  in a macro never called changed `X`.
* Inline data (`DATALINES`, `CARDS`, `LINES` or their `4` forms) in the
  DATA step is an error. Its lines were read as statements.
* `RUN CANCEL;`, `RECFM` and `LRECL` on `FILENAME`, and `LINESIZE`,
  `LS` and `ENCODING` on `INFILE` are still ignored, now with a warning.
  Each changes what SAS reads: `FILENAME f RECFM=F LRECL=1;` read the
  line `12` as one record rather than two, without a word.
* `LRECL=1oops` is an error. It was read as `LRECL=1`.
* A `VALUE` key that is not a whole number as written, such as
  `0.99999999999999999`, is skipped with a warning. A double rounds it
  to 1, which it labelled.
* With `recodes = "tagged"` and `include_commented_recodes = TRUE`, a
  commented recode skipped for want of letters `.a` to `.z` no longer
  takes its codes from a later commented recode: after one of 27 codes,
  `/* IF X = 1 THEN X = .A; */` left `X` at 1.
* Many `FORMAT _ALL_;` statements (or `_NUMERIC_` or `_CHARACTER_`)
  take time linear in the setup's size. 128,000 of them, with as many
  variables, took 17 s; now 0.1 s.
* A second `INFILE` whose records differ from the first's
  (fixed-length or lines, or another `LRECL`) is an error. The first's
  options stayed in force, so `INFILE a RECFM=F LRECL=1; INFILE b;` read
  each line as two records. A first `INFILE` after the `INPUT` that
  makes records fixed-length or sets `LRECL` warns that this applies to
  every record.
* An assigned text keeps its leading blanks: after `S = ' a'`,
  `IF S = ' a'` did not match.
* A code recoded to a missing value, which a later statement sets
  again, keeps its label: with `IF X = 9 THEN X = .A; IF Y = 1 THEN
  X = 9;`, the 9s left had no label.
* `FORMAT X COMMA8.2;` is one SAS format. It was read as a variable
  `COMMA8` and a format `.2`, which took `COMMA8`'s value labels away.
* A `LABEL` list that names one undefined variable keeps the others'
  labels, and warns about that name. `LABEL X 'A' GONE 'B' Y 'C';` made
  everything after `X` its label, and `Y` had none.
* `FORMAT _ALL_;`, `_NUMERIC_` and `_CHARACTER_` reach every variable,
  every numeric one and every string one. They were taken for a name
  INPUT does not define, and `FORMAT _ALL_;` changed nothing.
* `VALUE f +1 = 'Yes'` labels 1, rather than skipping the label with a
  warning.
* `FORMAT B yn8.` gives `B` the labels of `VALUE yn`, as SAS reads a
  width after the name; `B` lost them without a word.
* A setup or data file that is UTF-8 apart from a few other bytes is
  warned about: the whole file is read as Windows-1252, so one stray
  byte in a comment made `IF S = 'é'` match nothing, and UTF-8 labels
  came out garbled.
* A file whose name is not ASCII is read in a C or other non-UTF-8
  locale; a file named like the name's bytes, such as `d_<c3><a9>.dat`,
  was read instead.
* A data file with 1,000 warnings leaves room for the setup's: a
  skipped statement was not listed.
* A `DATA` statement after an `INPUT` gets a warning: every DATA step
  is read into one data set, so a second step's columns and `IF`
  statements joined the first's, and the first's `DELETE` dropped its
  rows, without a word.
* A commented `PROC FORMAT` step read as code inside a DATA step no
  longer ends the step: the `IF` statements after it were skipped, so
  `commented_formats = TRUE` changed values.
* A variable may be named `THEN`: `IF THEN = 1 THEN X = 8;` was skipped,
  and a commented recode of it was ignored without a word.
* A code that a later statement sets some other number keeps its one
  label: `IF X = 2 THEN X = 3` between two recodes of 9 gave 9's label to
  a letter no value can take.
* With `recodes = "tagged"`, a code recoded to `.` skips the letters its
  format labels: with `.A = 'not asked'`, code 9 took `.a`, labelled
  "not asked / refused".
* `FORMAT S $1.` is read as a character format; it was an error.
* A setup whose lines end in CR alone reads as one with LF: a value
  label with stray quotes ran into the next line's label.
* `col_select` naming a column twice, as in `c(First = X, Second = X)`,
  gives it once by its own name, as haven does; it gave two columns
  named `X`.
* A missing `file` or `setup` path is named with its control characters
  escaped.

* In a Windows-1252 data file, the setup's text in conditions and
  assignments is taken as Windows-1252: `IF S = 'é'` matched no field,
  and an assigned `'é'` came out as `Ã©`. Text that Windows-1252 cannot
  hold is an error there, or a commented recode skipped with a warning.
* `RUN = ...`, `QUIT = ...`, `DATA = ...`, `PROC = ...`, `INFILE = ...`,
  `IF = ...`, `INPUT = ...`, `FORMAT = ...` and `LABEL = ...` assign a
  variable of that name; the first six were taken for the statement and
  the column dropped without a word, the last three were errors.
* With `factors = TRUE`, distinct unlabelled values that `as.character()`
  shows alike, such as 1.0000000000000011 and 1.000000000000002, get
  their own levels, shown with 17 digits, rather than sharing one.
* `LRECL=0` is an error; it read every field as blank. An `INPUT`
  column past `LRECL`, which is always blank, is warned about.
* A string field whose columns cut a UTF-8 character is warned about,
  with how many and the first record; it shows `U+FFFD`.

* With `recodes = "tagged"`, a code recoded to `.` is still `.` to the
  statements after it, as with `recodes = "setup"`: `IF X = . THEN X = 5`
  missed values the recode had tagged, so the two modes gave different
  numbers.
* The last `FORMAT` to name a variable decides its value labels: a later
  SAS format, or `FORMAT X;`, takes away the labels an earlier one gave.
* A `LABEL` statement before `INPUT` is read once the names are known, so
  `LABEL A 'First' B 'Second';` is two labels, not one with stray quotes.
* `TITLE = ...`, `OPTIONS = ...` and the like assign a variable of that
  name, rather than being skipped.
* Text compared in a condition loses only ASCII blanks at its end, as a
  field does; a no-break space at its end is kept.
* A number too large for a double, such as `1e400`, is not a constant;
  the statement is skipped with a warning rather than setting `Inf`.
* A code past 2^63 recoded to a letter is labelled with its own digits,
  not 9223372036854775807.
* A block comment such as `/* FORMAT X f. is only an example; */` stays
  a comment: a commented `FORMAT` is read only when every name in it
  gets a format.
* `col_select` refuses predicates such as `where(is.character)`, which
  were tested on column positions and picked the wrong columns.
* The warnings list what the data hold (fields that are not numbers,
  short records) first, then value labels with stray quotes, then the
  rest; a setup with over 1,000 warnings of its own hid them.
* New warnings: for `DATA` data set options and the `INFILE` options
  `FIRSTOBS`, `OBS`, `DLM`, `DLMSTR`, `DELIMITER` and `DSD`, which are
  ignored; for an `INPUT` after one with no trailing `@`, which SAS
  would read from the next record; and for a label holding a NUL byte,
  which R cuts short.

* A numeric field of `-0` equals `0` in `IF` conditions, as it already
  did in recodes; `IF X = 0 THEN DELETE` dropped `00` but kept `-0`.
* A code that a recode sends to `.a`, and a later one to `.b`, is
  labelled only under `.a`, where the value goes; unless a statement
  between them can bring the code back.
* `INPUT` reading a variable that `INPUT()` made is now an error, as
  the other order was; the variable kept the `INPUT()` value though the
  warning said it read the last columns.
* A record that `IF ... THEN DELETE` drops because a field that is not
  a number read as `.` warns. With `IF X = . THEN DELETE`, a record
  whose `X` was `?` was dropped without a word.
* A `PROC FORMAT LIBRARY=` in a block comment no longer sets the
  library of the live `PROC FORMAT` step it interrupts, which could hide
  the warning for a format defined in two libraries.

## Bug fixes

* A setup can no longer take R down when memory runs short: a long
  quoted text, a setup that is not UTF-8, or one whose lines end in CR
  alone is an error if its copy does not fit; an error message shows
  the start of a long text rather than copying all of it; and the
  message passed to R is no longer copied again.
* Variables that each drop one long value label with a recode list of
  their own copied that label once each, beyond the allowance for
  labels: 2,000 variables and a 4 MiB label copied 8 GB.
* On 32-bit systems, the work and label allowances, and the memory a
  long string field asks for, no longer wrap around for files of more
  than about 128 MiB.

* Each `DATA` statement after a string `LENGTH` of many names took time
  in proportion to those names: an 11 MB setup took 8.2 s, now 0.3 s.
* A string field too large for the memory left is an error. Copying it
  aborted, taking R down.
* A setup can no longer take minutes or gigabytes for its size:
  - a `FORMAT` naming many variables before `INPUT` defined them, or
    after a `LENGTH` named many, took time quadratic in their number;
  - a long `PROC FORMAT LIBRARY=` name was copied for each `VALUE`
    after it, and shown whole in the warning for a format defined in
    two libraries;
  - comparing a string that a statement set to text of many blanks
    with a short text read every blank of every record, beyond the
    work a read may take.
* An error converting `col_select`'s positions could leave a parsed
  setup unfreed.

* With `recodes = "tagged"`, many variables given one long VALUE list
  no longer take time quadratic in the setup's size: 200,000 labels
  shared by 100,000 variables took 6 seconds, even with `col_select`
  naming one column, and now take a tenth of one.
* A data file of more records than memory can index, such as tens of
  millions of empty lines or one-byte `RECFM=F` records, is an error
  rather than an abort that takes R down.
* A setup or data path that is swapped for a pipe after it is checked
  no longer blocks R while opening it (on macOS, FreeBSD, and Linux on
  x86, x86-64, ARM, ARM64 and RISC-V 64).

* Crafted files can no longer hang R or fill its memory:
  `read_fixed_width()` refuses a data or setup path that is not a
  regular file, such as a pipe or `/dev/zero`; refuses names longer
  than 32 characters, which a FORMAT or VALUE list could copy into
  gigabytes; stops listing warnings after 1,000; and refuses a `/*`
  comment that is not closed, which dropped the rest of the setup
  without a word.
* A data file of millions of short lines, or a setup of millions of
  short statements or empty comments, takes far less memory: about 24
  bytes per record rather than 50, and up to about 95 per byte of such
  a setup rather than up to 186. A setup of so many tokens that they do
  not fit in memory is an error rather than an abort that takes R down.
* A data or setup file whose bytes cannot be held in memory is an
  error rather than an abort that takes R down.
* Messages escape the characters that show as nothing or break a line
  (zero-width spaces and joiners, the line and paragraph separators,
  tag characters), as they did control characters.
* The CI and release workflows' token can only read the repository,
  except where the release publishes.
* `n_max = 0` and `col_select = character(0)` no longer hand R's empty
  vectors to Rust as slices, which was undefined behaviour.
* A name, number or quoted `LIBRARY=` too large to copy is an error
  rather than an abort that takes R down.
* Record selection by `IF ... THEN DELETE` and reading the columns now
  share one allowance of steps. Each was checked alone, so together
  they could take twice what a data file allows.
* A warning about a value label shows its label and key cut short.
  They were shown whole: a label of megabytes could abort R, and a key
  of thousands of tokens filled the warning.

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
