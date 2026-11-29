# Design: reading commented-out missing-value recodes

Status: implemented (draft 3, agreed after three rounds of review by Claude Sonnet 5.5,
Claude Fable 5.2 and GPT Astra 6.2; all three found nothing blocking in
draft 3). The "Changes" sections list what each review changed.

## Goal

`read_fixed_width()` gets an opt-in that reads the SAS missing-value
recodes a setup has commented out, such as

```sas
* USER-DEFINED MISSING VALUES RECODE TO SAS SYSMIS;
/*
IF (X = 9) THEN X = .;
IF (Y = 98 OR Y = 99) THEN Y = .;
*/
```

The default and every existing call stay as they are. The scope is the
datparser repository only.

## What exists today

(Unchanged from draft 1.) `statements()` drops `/* ... */` comments
and `* ... ;` comment statements. `commented_formats` lexes a whole block
comment between statements as code when its body is only a `PROC FORMAT`
step or one `FORMAT` statement. `parse_if()` runs `IF cond THEN v =
constant`. A **recode** is the form `Cond::recode_codes` accepts: an `OR`
of `v = number` on the target `v` alone, with the value `.` or `.A` to
`.Z`. Only recodes respond to `recodes`. Other `IF`s, ranges among them,
are `Step::Set`. `check_order()` errors on data-step orders it cannot
run. Steps run in setup order, and a value that is already missing is
not recoded again.

## asciiSetupReader 3.0.0 (observed)

`read_ascii_setup(missing_values = c("all", "active", "none"))`. **Its
default, `"all"`, applies commented rules**, and `"active"` leaves them
out. It takes them statement by statement after `INPUT`, from `/* */`
and `* ;` comments. It accepts `=`, `IN` lists, `>=`/`<=` ranges and
string blanks, provided the condition names only the target. A mixed
comment gives up its rules, and a rule that is both live and commented
counts once. With `use_value_labels = TRUE` it applies labels before
missing values, so a labelled code that a commented rule marks missing
still shows its label text. `.A` is a plain NA there. The evidence is
in `commented-recodes-evidence/`. Its data are realigned for the tests,
since in the first run several rows never matched.

**Inclusion versus representation.** For the forms datparser reads, the
opt-in decides which codes are missing, as asciiSetupReader's `"all"`
does. How they are represented is still up to `recodes`: `NA`, a haven
tagged NA, or the code. Value labels stay in the `labels` attribute.

## Public API

```r
read_fixed_width(file, setup, recodes = c("setup", "tagged", "none"),
                 col_select = NULL, skip = 0, n_max = Inf, factors = FALSE,
                 warn_extended_missing = TRUE, commented_formats = TRUE,
                 include_commented_recodes = FALSE)
```

`include_commented_recodes`: `TRUE` or `FALSE`, default `FALSE`,
checked with `rlang::is_bool` (so `NA` is an error). The name
does not start with `commented` or `recode`. Starting with either would
make existing partial-match calls, such as `commented = FALSE` (today
`commented_formats`) or `recode = "none"`, ambiguous and so errors.
`recodes` still says how a recode is represented. This option says
whether commented recodes are included.

Rust: `FixedWidthSetup::parse(setups, commented_formats)` keeps its
signature. The new `FixedWidthSetup::parse_with(setups, commented_formats,
commented_recodes)` holds the opt-in, which takes effect only when the
read's `recodes` is not `None`, as documented there. The C bridge gains
one int. R passes
`include_commented_recodes && recodes != "none"`. Under `"none"` no
commented statement is even classified, so values, labels, warnings and
errors are identical to `FALSE`.

## Which comments supply recodes

1. **Where.** A unit is either a `/* ... */` block comment that starts
   between statements (where `commented_formats` looks), or a `* ... ;`
   comment statement. A comment inside a statement stays a comment. A
   comment that `commented_formats` reads as code is read that way.
2. **Splitting.** A unit's text is split on raw `;`. A final piece
   without `;` counts as a statement, because the unit is lexed apart
   from the code around it. Each piece is lexed on its own, so a quote
   cannot pair across a `;` and swallow a rule. Empty pieces are dropped.
   Inside a block comment, a piece that starts with `*` is not a missing
   rule, so under 4 it makes the block inert. That keeps
   `/* * Example only; IF X = 9 THEN X = .; */` inert.
3. **Missing rules.** A piece is a *missing rule* when it lexes as `IF
   <cond> THEN name = <. | .A–.Z | ._ | '' | ' '>` and `<cond>` starts
   like SAS: any number of `(`, then a name, then a comparison operator
   (`= EQ ^= ~= NE < <= LT > >= GT GE LE`) or `IN`. `* If A was refused
   THEN A = .;` is therefore not a missing rule.
4. **Whole unit.** A unit supplies recodes only if every piece in it is
   a missing rule. Otherwise the whole unit stays a comment. If the unit
   holds at least one missing rule, it gets one warning, giving its line,
   its first other piece and how many rules were not read. If it holds
   none, it stays silent, so prose stays quiet. That covers prose, `DO`/`END`, `ELSE`, `DELETE`, `IF ...
   THEN v = 3`, `DATA`, `SET`, `FORMAT` and a piece that does not lex. It
   protects a rule written as an example or guarded by a commented `DO`.
   It also means a comment that mixes a rule with other SAS is not read,
   which differs from asciiSetupReader.
5. **Eligible place.** The unit is where the live reader runs an `IF`:
   in the DATA step (until a `PROC`; `RUN` does not end it for the live
   reader either), after an `INPUT` of *this* DATA step. A second
   `DATA` resets that. State carries across setup files, and each
   comment closes in its own file. Anywhere else the unit stays a
   comment, silently. Names resolve against the variables defined so
   far. This is deliberately stricter than the live reader, whose
   `saw_input` carries into a second DATA step; the live reader is not
   changed.
6. **Read.** A missing rule in an eligible unit is read as the live
   reader would read it uncommented, and goes in at its place in setup
   order. One with the live recode form, an `OR` of `v = number` or an
   `IN` list of numbers (`EQ`, `|`, parentheses and signed numbers
   allowed) on one numeric `v` that `INPUT` defines, with `THEN v = .`,
   `._` or `.A`-`.Z`, is a recode. Any other (a range, `AND`, a test of
   another variable, a string set to blank) is an assignment, as a live
   `IF` of that form is: it runs under `"setup"` and `"tagged"`, not
   under `"none"`, and never takes a letter of its own.
7. **Warned and skipped.** A missing rule in an eligible unit that the
   reader cannot run gets one warning (`SkippedStatement`), at its own
   file and line, naming the reason: a name that `INPUT` does not
   define, a number set to text, a condition the reader does not run
   (such as `NOT IN` or `IN (1:5)`), an order conflict (8), or letter
   capacity (8).
8. **No new errors.** The setup's live statements are checked by
   `check_order()` first, as today. Then each candidate commented recode
   is added in setup order and kept only if `check_order()` still passes
   with it. An example of a failure is a target that a later live
   condition, a record selection or `INPUT()` reads. A candidate that
   fails is skipped with the warning in 7. Each trial keeps `INPUT()`'s
   position among the assignments, so `check_order()` still sees where it
   stands. Under `"tagged"`, letter capacity is checked the same way. The
   live assignments must fit as today, or the read errors as today. Then
   each commented recode whose codes, or whose reserved letter, would
   take the variable past `.z` is skipped with a warning. A commented
   statement never reaches `parse_if()`'s error paths, so classifying it
   cannot fail.
9. **Duplicates and conflicts.** A code that a live recode of the same
   variable already names is dropped from the commented recode,
   silently, wherever the two stand. The live rule wins, as in
   asciiSetupReader, and under `"tagged"` no letter is wasted. Between
   commented recodes, the first mention of a code wins. A commented
   recode left with no codes is dropped. This is a deliberate exception
   to "as if uncommented": a commented `IF X = 9 THEN X = .A;` before a
   live `IF X = 9 THEN X = .;` gives `.`, the live rule's value. Example:
   a live recode of 9, then a live `IF X = . THEN X = 9;`, then a
   commented recode of 9 ends at 9, as the live statements alone give.
10. **No parser side effects.** Commented statements are handled outside
    the main statement loop. They do not reset `after_delete`, so `IF
    ... THEN DELETE; /* IF X = 9 THEN X = .; */ ELSE INPUT ...;` keeps
    working. They do not change the step flags, and they never give the
    live "skipped ..." warning.

Commented recodes that are read give no warning of their own, since the
caller asked for them.

## Composition

| | `FALSE` (default) | `TRUE` |
|---|---|---|
| `recodes = "setup"` | as today | each included code is recoded as written: for `.` it becomes `NA` and its value label goes; for `.A` it becomes tagged NA `a` and its label moves |
| `recodes = "tagged"` | as today | commented `.` codes join each variable's code order at their place in the setup. Live codes' letters can shift, which matches uncommenting the lines. A commented `.A` reserves its letter. A commented recode that would take a variable past `.z` is skipped with a warning (8); the "more codes than letters" error stays one of the live setup's |
| `recodes = "none"` | as today | identical to `FALSE`, warnings included |

- `commented_formats`: independent. A block comment that holds both
  formats and `IF`s is read by neither: it is not formats-only, and not
  all missing rules. The docs say so.
- Labels: as for live recodes. Under `"setup"` a code recoded to `.`
  loses its label, so the docs point to `"tagged"` to keep it.
  asciiSetupReader with labels on shows the label text instead.
- `factors = TRUE`: as for live recodes, including the
  `datparser_extended_missing` warning for tagged NAs.
- `col_select`, `skip`, `n_max`: unaffected.

## Tests

R, through `read_fixed_width()`, on synthetic setups written in the
test:

- **Default.** On a setup full of commented rules, including ones that
  the opt-in would warn on or skip for an order conflict, plus prose with
  an apostrophe, assert the known values: codes stay numbers, the labels,
  and no warnings. Then assert `identical()` between the default call and
  an explicit `FALSE`, attributes included.
- **Partial matching.** `commented = FALSE` still means
  `commented_formats`.
- **`"setup"`.** Values for a block, a one-line block, `* IF ...;`, a
  final piece without `;`, `.A` and negative codes, and labels removed
  or moved.
- **`"tagged"`.** Letters interleaved with a live recode, a letter shift,
  a commented `.A` reserving its letter, labels on the letters, and
  capacity: with the live codes using all the letters, a commented `.`
  code and a commented `.A` are each skipped with a warning, not an error.
- **`"none"`.** `identical()` to `FALSE`, including the warnings
  attribute, on a setup with a commented order breaker.
- **Inert.** Prose, a mixed comment (J stays, with the unit warning), `DO
  ... END` around a rule (unit warning), `/* * Example only; IF ... */`
  (unit warning), a mid-statement comment, a comment holding `FORMAT`
  plus `IF`, a rule before `INPUT`, a rule after a later `PROC`, a rule
  in a second DATA step before its `INPUT`, and paired apostrophes that
  would have swallowed a rule.
- **Matches uncommenting.** With the comment markers stripped from the
  supported rules, the opt-in equals the default read of the stripped
  setup. The fixture avoids rule 9's exception (a live and a commented
  rule on the same code), where the two differ by design. The default read of the commented setup equals the default read
  of the setup with those comments deleted.
- **Warned.** `IN`, a range, a cross-variable rule, an unknown name, a
  string blank, and an order conflict with a later live condition, each
  with its line.
- **State.** `DELETE; /* rule */ ELSE INPUT` is unbroken, a multi-file
  setup works, and a live and a commented rule on the same code apply
  once.
- **Formats and factors.** `commented_formats` on and off with the opt-in
  on, and `factors = TRUE` with `"tagged"`.
- **Oracle.** `compat/fixed_width/commented.sas` and `.dat`, with
  `compat/expected/commented_recodes.json` written by a script with
  asciiSetupReader. On strict recodes only, the opt-in's `is.na()`
  matches `"all"` and the default's values match `"active"`
  (`use_value_labels = FALSE`). Known divergences (`IN`, ranges, strings,
  the apostrophe case) are listed, not compared.

Rust tests in `rust-tests/` cover the classifier, line numbers, order
and capacity rules directly. `parse()` with two arguments is unchanged.

The trial `check_order()` is O(candidates x assignments), which is fine
for a few thousand rules.

## Changes from draft 1

- **Name**: `commented_recodes` became `include_commented_recodes`
  (Astra: partial matching breaks `commented = FALSE`).
- **Unit rule**: per statement became whole unit, all missing rules
  (Astra and Fable: `DO` guards and examples. Sonnet preferred per
  statement. This keeps its point that a unit full of rules gives up
  every rule it can read, warning on the rest).
- **Order conflicts**: skip with a warning after a trial
  `check_order()`, never an error (all three).
- **`"none"`**: candidates are not classified at all, so warnings are
  identical too (all three).
- **Lexing**: split on raw `;`, accept a final unterminated piece
  (Sonnet and Fable).
- **Missing-rule shape**: narrowed so prose that happens to say "if ...
  then" stays silent (Sonnet).
- **DATA-step bounds and parser state**: made explicit (all three).
- **Live wins over commented** on the same code (Fable. Astra's
  restore example still ends missing, since live statements run in
  order).
- **Tests**: identity tests with commented rules present, warnings
  attribute, letter shift, realigned oracle data (all three).
- **Not done**: Fable asked for a count of rule forms in the setups
  that motivate this. No such setups are available locally, and NSFG's
  may not be committed, so the scope stays the strict form, with
  warnings for the rest.

## Changes from draft 2

- A block comment that is rejected but holds missing rules now gives one
  warning (Sonnet, Fable).
- Eligibility follows the live reader: `RUN` does not end it, a `PROC`
  does, and a new `DATA` resets the step's `INPUT` (Fable, Astra).
- A starred line inside a block makes the block inert (Astra).
- Letter capacity under `"tagged"` is checked for commented recodes, and
  each one past it is skipped with a warning, not an error (Astra).
- `parse()` keeps its signature, and `parse_with()` is added (Astra).
- Rule 9 is stated as a deliberate exception: the first mention wins
  between commented recodes, and the restore example is corrected
  (Sonnet, Fable, Astra).
- Validation uses `rlang::is_bool`, so `NA` is an error (Sonnet).
- Tests: matching the uncommented setup, the capacity tests, the second
  DATA step and the starred-example case, and the evidence data
  realigned (all).

## After draft 3

All three reviewers found nothing blocking in draft 3. Their remaining
notes were applied in the implementation: the composition table now
says what happens at letter capacity, rule 5 says it is stricter than the
live reader, a rejected comment warns only where it is eligible, and the
`"none"` guarantee holds in Rust (`FixedWidth::read` drops commented
recodes and their warnings under `Recodes::None`), not only in R.

## After the first release of the option

The first implementation read only the strict recode form and skipped
`IN` lists, ranges, tests of another variable and string blanks with a
warning. Rules 6 and 7 now read every rule the live reader runs, and
`IN` lists became part of the live condition syntax, so a live
`IF X IN (98, 99) THEN X = .;` is a recode too. Rule 9 applies only to
recodes: a code that a live recode names is not dropped from a rule of
another form. asciiSetupReader 3.0.0 still differs in two ways: it sets
a blanked string to `NA`, where datparser gives `""`, and it skips a
rule that tests another variable, which datparser runs.
