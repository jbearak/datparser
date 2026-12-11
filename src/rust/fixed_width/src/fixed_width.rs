//! Fixed-width text data read through a SAS setup file, as CDC publishes
//! the National Survey of Family Growth from 1973 to 2017-2019: held in
//! memory as a [`FixedWidth`], which R's datparser builds its columns
//! from.
//!
//! The setup file is parsed for what such files hold: `PROC FORMAT`
//! value labels, `INFILE`'s record length, column `INPUT`, record-type
//! selection (`IF v < n THEN DELETE; ELSE INPUT ...`), `LABEL`, `FORMAT`,
//! and two forms of data-step assignment (`IF cond THEN v = constant`
//! and `v = INPUT(s, w.)`). Other statements are skipped with a warning,
//! except numeric `LENGTH`, which is skipped without one (ADR 0030)
//! unless a value read needs more bytes than it gives.
//! A setup may come as several files (2002), read in order as one, and
//! its `PROC FORMAT` and `FORMAT` may be commented out (2006 to 2019).
//! Plan 0009 and ADR 0018 give the rules and the reasons. Commented-out
//! missing-value recodes are read only when asked
//! ([`FixedWidthSetup::parse_with`]); `docs/plans/commented-recodes-design.md`
//! gives their rules.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::rc::Rc;

use crate::encoding::{push_windows_1252, to_windows_1252, utf8_in_other_bytes, windows_1252_len};
use crate::error::{Error, Result};
use crate::missing::{self, NOT_MISSING, SYSTEM, UNDERSCORE};
use crate::types::StorageType;
use crate::value_label::{ValueLabel, ValueLabelSet};

/// What to do with the setup's missing-value recodes: statements such as
/// `IF (X = 98 OR X = 99) THEN X = .;`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Recodes {
    /// Apply them as written: a code recoded to `.` is `.`, one recoded
    /// to `.A` is `.a`.
    #[default]
    Setup,
    /// Give each code recoded to `.` a letter of its own, per variable in
    /// the order the setup names them (`.a`, `.b`, ...), with the code's
    /// label on the letter.
    Tagged,
    /// Ignore them: the codes stay numbers.
    None,
}

impl Recodes {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "setup" => Some(Recodes::Setup),
            "tagged" => Some(Recodes::Tagged),
            "none" => Some(Recodes::None),
            _ => None,
        }
    }
}

/// What a [`FixedWidthWarning`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarningKind {
    /// A statement the reader does not run.
    SkippedStatement,
    /// A value label Stata cannot hold (a range, `OTHER`, a string key).
    SkippedValueLabel,
    /// A value label with stray quotes, read from its first quote to the
    /// last on its line.
    ValueLabelQuotes,
    /// `LABEL`, `FORMAT` or `IF` names a variable no `INPUT` defines.
    UnknownName,
    /// `INPUT` reads a name twice; the last spec gives the values.
    DuplicateName,
    /// `INPUT` reads two variables from overlapping columns, neither
    /// inside the other.
    OverlappingColumns,
    /// Fields that are not numbers, read as `.`.
    NotANumber,
    /// Records shorter than the last column `INPUT` reads.
    ShortRecords,
    /// No record was kept.
    NoRecords,
    /// String fields holding a NUL byte, which R ends the string at.
    NulInString,
    /// String fields of a UTF-8 data file whose columns cut a character.
    CutCharacter,
    /// A setup or data file that is not all UTF-8, read as Windows-1252,
    /// that holds UTF-8 characters, which read as other characters.
    NotAllUtf8,
}

/// Something the reader did that the caller should know about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedWidthWarning {
    pub kind: WarningKind,
    pub message: String,
}

/// A fixed-width file read through its setup, held in memory: the kept
/// records, and per variable its name, label, value labels, storage type
/// and values. R's datparser builds its columns from one directly
/// (ADR 0039).
pub struct FixedWidth<'d> {
    data: Cow<'d, [u8]>,
    program: Program,
    kept: Vec<Rec>,
    /// Per variable read, what its values need of a storage type, and
    /// whether any is `.a` to `.z`.
    stats: Vec<Stats>,
    /// Per string variable read, its values.
    strings: Vec<Option<Vec<String>>>,
    sets: Sets,
}

/// Values (records times columns) below which [`FixedWidth::read`] scans
/// on one thread: a thread costs more than such a file takes.
const SCAN_PARALLEL: usize = 1 << 20;

/// The most work [`FixedWidth::read`] does for a data file of `bytes`
/// bytes, counted as [`Program::costs`] counts it (about the bytes a
/// value takes in memory, and one for each comparison): 32 for each
/// byte, and at least 2^28. A record is at least one byte (its line
/// end), and a variable at least one column of it, so a setup whose
/// variables each read their own columns, as CDC's do, costs about eight
/// for each byte of data, plus a little for each recode. Without a
/// bound, a data file of a few megabytes of empty lines read through a
/// setup of many variables, or of conditions with long `OR` lists, or
/// of string variables over the same long columns, would take gigabytes
/// or minutes: every variable has a value in every record, blank past
/// the record's end.
/// Below `usize::MAX`, so a cost that saturated is over it: on a 32-bit
/// system 32 times a data file of 128 MiB is already `usize::MAX`.
fn work_allowance(bytes: usize) -> usize {
    (1usize << 28).max(bytes.saturating_mul(32)).min(usize::MAX - 1)
}

/// The most value-label bytes, as [`label_cost`] counts them, that the
/// columns read may carry together, for a setup of `bytes` bytes: four
/// for each byte of setup, and at least 64 MiB. Each column carries its
/// own copy of its labels, so without a bound one `VALUE` statement
/// applied by `FORMAT` to thousands of variables would make a setup of a
/// few hundred kilobytes take gigabytes.
fn label_allowance(bytes: usize) -> usize {
    (64usize << 20).max(bytes.saturating_mul(4)).min(usize::MAX - 1)
}

/// What a set of value labels costs to hand to R, per column that uses
/// it: its texts and a few words for each label.
fn label_cost(labels: &[ValueLabel]) -> usize {
    labels.iter().map(|l| 16 + l.text.len()).sum()
}

/// The highest column, and `LRECL`, a setup may give: no fixed-width
/// file has records of 4 GiB, and a bound keeps every sum of positions
/// within `usize`.
const MAX_COLUMN: usize = u32::MAX as usize;

/// The most nested parentheses a condition may have. Each level is a
/// call of the parser and of every walk of the condition, so deeper ones
/// would overflow the stack.
const MAX_DEPTH: usize = 64;

/// The most `OverlappingColumns` warnings a setup gives; past them, one
/// warning says there are more.
const MAX_OVERLAP_WARNINGS: usize = 100;

/// The longest name a setup may hold, in bytes: the limit SAS and Stata
/// set. Names are copied per variable and into warnings, so a longer one
/// would let a small setup take memory in proportion to its square.
const MAX_NAME: usize = 32;

/// The most warnings a read gives; past them, one warning says there are
/// more.
const MAX_WARNINGS: usize = 1000;

/// What [`scan_columns`] learns of one wanted variable.
struct ColumnScan {
    k: usize,
    stats: Stats,
    /// A string variable's values.
    strings: Option<Vec<String>>,
    /// Fields that are not numbers, and the record number of the first.
    bad: (usize, usize),
    /// String fields holding a NUL byte, and the record number of the
    /// first.
    nul: (usize, usize),
    /// String fields of a UTF-8 file that its columns cut inside a
    /// character, and the record number of the first.
    cut: (usize, usize),
    /// Numbers that need more bytes than the variable's `LENGTH`, and
    /// the record number of the first.
    inexact: (usize, usize),
}

/// Read the variables `cols` of every kept record, record by record (a
/// record's fields are near each other in memory).
fn scan_columns(program: &Program, data: &[u8], kept: &[Rec], utf8: bool, cols: &[usize]) -> Result<Vec<ColumnScan>> {
    let vars = &program.layout.vars;
    let mut out: Vec<ColumnScan> = Vec::with_capacity(cols.len());
    for &k in cols {
        let strings = if vars[k].is_str {
            let mut v = Vec::new();
            reserve(&mut v, kept.len())?;
            Some(v)
        } else {
            None
        };
        out.push(ColumnScan { k, stats: Stats::default(), strings, bad: (0, 0), nul: (0, 0), cut: (0, 0), inexact: (0, 0) });
    }
    for rec in kept {
        for c in &mut out {
            match &mut c.strings {
                Some(s) => {
                    let bytes = program.string(data, rec, c.k);
                    if bytes.contains(&0) {
                        if c.nul.0 == 0 {
                            c.nul.1 = rec.number;
                        }
                        c.nul.0 += 1;
                    }
                    if utf8 {
                        let (text, cut) = utf8_lossy(bytes, rec.number)?;
                        if cut {
                            if c.cut.0 == 0 {
                                c.cut.1 = rec.number;
                            }
                            c.cut.0 += 1;
                        }
                        s.push(text);
                    } else {
                        s.push(windows_1252_field(bytes, rec.number)?);
                    }
                }
                None => {
                    let (v, code, invalid) = program.number(data, rec, c.k);
                    if invalid {
                        if c.bad.0 == 0 {
                            c.bad.1 = rec.number;
                        }
                        c.bad.0 += 1;
                    }
                    if code == NOT_MISSING && !fits(v, vars[c.k].bytes) {
                        if c.inexact.0 == 0 {
                            c.inexact.1 = rec.number;
                        }
                        c.inexact.0 += 1;
                    }
                    c.stats.add(v, code);
                }
            }
        }
    }
    Ok(out)
}

/// `bytes` as UTF-8, each invalid sequence U+FFFD as in
/// `String::from_utf8_lossy`, and whether it had one. Its memory is asked
/// for first, so that a field too large for it is an error: `from_utf8_lossy`
/// aborts, taking R down.
fn utf8_lossy(bytes: &[u8], record: usize) -> Result<(String, bool)> {
    // Saturating: on a 32-bit system, a field of over 1.4 GB of bytes that
    // are not UTF-8 needs more than `usize` counts, and no room for
    // `usize::MAX` is ever found.
    let mut need = 0usize;
    let mut cut = false;
    for chunk in bytes.utf8_chunks() {
        need = need.saturating_add(chunk.valid().len());
        if !chunk.invalid().is_empty() {
            need = need.saturating_add('\u{FFFD}'.len_utf8());
            cut = true;
        }
    }
    let mut s = String::new();
    s.try_reserve_exact(need).map_err(|_| no_room_for_field(need, record))?;
    for chunk in bytes.utf8_chunks() {
        s.push_str(chunk.valid());
        if !chunk.invalid().is_empty() {
            s.push('\u{FFFD}');
        }
    }
    Ok((s, cut))
}

/// `bytes` decoded as Windows-1252, its memory asked for first, as in
/// [`utf8_lossy`].
fn windows_1252_field(bytes: &[u8], record: usize) -> Result<String> {
    let need = windows_1252_len(bytes);
    let mut s = String::new();
    s.try_reserve_exact(need).map_err(|_| no_room_for_field(need, record))?;
    push_windows_1252(bytes, &mut s);
    Ok(s)
}

fn no_room_for_field(bytes: usize, record: usize) -> Error {
    Error::invalid(format!("data line {record}: a string of {bytes} bytes does not fit in memory"))
}

/// A parsed setup: what [`FixedWidth::read`] reads data through. Parse
/// it once to learn the variables' names before choosing which to read.
pub struct FixedWidthSetup {
    layout: Layout,
    warnings: Vec<FixedWidthWarning>,
    /// The setup files' size, which bounds the value labels a read gives
    /// (`label_allowance`).
    bytes: usize,
}

impl FixedWidthSetup {
    /// Parse `setups`, the setup's files, read in order as one setup; a
    /// statement may not run from one file into the next. With several,
    /// errors and warnings name the file by its place in `setups`,
    /// counting from 1. With `commented_formats`, a block comment that
    /// holds only a `PROC FORMAT` step or a `FORMAT` statement is read as
    /// code: CDC comments them out of its 2006 to 2019 setups so that SAS
    /// runs without the format catalog.
    pub fn parse(setups: &[&[u8]], commented_formats: bool) -> Result<Self> {
        Self::parse_with(setups, commented_formats, false)
    }

    /// [`parse`](Self::parse), and with `commented_recodes`, also read the
    /// missing-value recodes the setup has commented out, such as
    /// `/* IF X = 9 THEN X = .; */`. A block comment between statements,
    /// or a `* ... ;` comment statement, in the DATA step after its
    /// `INPUT`, supplies them when every statement in it is a rule setting
    /// a variable to missing (`.`, `.A` to `.Z`, or a blank string). Such
    /// a rule is read as the live reader would read it uncommented: as a
    /// recode if it has the recode form (an `OR` or `IN` list of numbers
    /// tested on the numeric `v` it sets), and otherwise as an assignment,
    /// such as `IF X >= 97 THEN X = .;` or `IF Y = 1 THEN X = .;`. One
    /// whose names `INPUT` does not define, or whose condition the reader
    /// does not run, is skipped with a warning. A comment that also holds
    /// anything else stays a comment. A live recode of the same code wins.
    /// A commented rule never makes the setup fail: one the
    /// data-step order or (with [`Recodes::Tagged`]) the letters `.a` to
    /// `.z` cannot take is skipped with a warning. A read with
    /// [`Recodes::None`] uses none of them and gives none of their
    /// warnings, as if `commented_recodes` were false.
    pub fn parse_with(setups: &[&[u8]], commented_formats: bool, commented_recodes: bool) -> Result<Self> {
        if setups.is_empty() {
            return Err(Error::invalid("no setup file was given"));
        }
        let mut warnings = Vec::new();
        for (k, s) in setups.iter().enumerate() {
            if let Some(line) = utf8_in_other_bytes(s.strip_prefix(BOM).unwrap_or(s)) {
                let loc = Loc { file: (setups.len() > 1).then_some(k + 1), line };
                let message = format!("setup {loc}: not all UTF-8, so read as Windows-1252: UTF-8 text from here on is garbled");
                warn(&mut warnings, WarningKind::NotAllUtf8, message);
            }
        }
        let texts: Vec<Cow<str>> = setups.iter().map(|s| text(s).and_then(lines_by_cr)).collect::<Result<_>>()?;
        let layout = parse_setup(&texts, commented_formats, commented_recodes, &mut warnings)?;
        let bytes = setups.iter().map(|s| s.len()).sum();
        Ok(FixedWidthSetup { layout, warnings, bytes })
    }

    /// The names of the variables the setup defines, in order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.layout.vars.iter().map(|v| v.name.as_str())
    }
}

impl<'d> FixedWidth<'d> {
    /// Read `data` through `setup`. `columns` are the indices of the
    /// variables whose values are wanted; `None` for all. Only those are
    /// read, and only they are warned about; the others'
    /// [`storage`](Self::storage), [`number`](Self::number) and
    /// [`string`](Self::string) must not be asked for. The warnings
    /// include the setup's.
    pub fn read(
        setup: FixedWidthSetup,
        data: Cow<'d, [u8]>,
        recodes: Recodes,
        columns: Option<&[usize]>,
    ) -> Result<(Self, Vec<FixedWidthWarning>)> {
        let FixedWidthSetup { mut layout, mut warnings, bytes: setup_bytes } = setup;
        let comment_warnings = std::mem::take(&mut layout.comment_warnings);
        if recodes == Recodes::None {
            let keep: Vec<bool> = layout.assigns.iter().map(|a| a.comment.is_none()).collect();
            layout.retain_assigns(&keep);
        } else {
            // Each list stops at the cap on its own; together they get
            // one cap and one message saying there are more.
            let more = !comment_warnings.is_empty() && warnings.len() + comment_warnings.len() > MAX_WARNINGS;
            warnings.extend(comment_warnings);
            if more {
                warnings.truncate(MAX_WARNINGS);
                warn(&mut warnings, WarningKind::SkippedStatement, String::new());
            }
        }
        // What the data say, apart from the setup's warnings, so that a
        // setup with many cannot crowd them out.
        let mut data_warnings = Vec::new();
        let n = layout.vars.len();
        let wanted: Vec<bool> = match columns {
            None => vec![true; n],
            Some(cols) => {
                let mut w = vec![false; n];
                for &c in cols {
                    *w.get_mut(c).ok_or_else(|| Error::invalid(format!("there is no column {}", c + 1)))? = true;
                }
                w
            }
        };
        let records = split_records(&data, &layout)?;
        let utf8 = std::str::from_utf8(&data).is_ok();
        if !utf8 {
            layout.encode_text(&mut warnings)?;
            if let Some(line) = utf8_in_other_bytes(data.strip_prefix(BOM).unwrap_or(&data)) {
                let message = format!("data line {line}: not all UTF-8, so read as Windows-1252: UTF-8 text from here on is garbled");
                warn(&mut data_warnings, WarningKind::NotAllUtf8, message);
            }
        }
        layout.fit_text(utf8, &mut warnings);
        let program = Program::new(layout, recodes, &mut warnings)?;
        // What the read will cost: record selection on every record, then
        // each wanted variable of each kept record.
        let allowance = work_allowance(data.len());
        let too_much = |what: &str| {
            Error::invalid(format!(
                "{what} would take more than {allowance} steps, the most read_fixed_width takes for a data file of {} bytes; \
                 read fewer columns",
                data.len()
            ))
        };
        // Selection and reading share the allowance: each checked alone,
        // together they took twice what it allows.
        let mut select_cost = 0usize;
        if !program.layout.deletes.is_empty() {
            let all = Lengths::new(&records);
            select_cost = program.layout.deletes.iter().fold(0usize, |sum, c| sum.saturating_add(program.cond_cost(c, &all, None)));
            if select_cost > allowance {
                return Err(too_much("selecting the records"));
            }
        }
        // String fields of a lone `.` that a condition compares as it
        // would not compare a blank: SAS's column input reads them as
        // blank, so its rows or values may differ.
        // Those of the columns asked for, and of every record selection.
        let mut dot_vars = Vec::new();
        // A column `INPUT(S, w.)` makes reads `S`.
        let mut needed = wanted.clone();
        for v in program.layout.vars.iter().zip(&wanted).filter(|(_, &w)| w).map(|(v, _)| v) {
            if let Some((src, _)) = v.from {
                needed[src] = true;
            }
        }
        let sets = program.steps.iter().zip(&needed).filter(|(_, &w)| w).flat_map(|(s, _)| s).filter_map(|s| match s {
            Step::Set { cond, .. } => Some(cond),
            Step::Recode(_) => None,
        });
        for c in program.layout.deletes.iter().chain(sets) {
            c.dot_vars(&mut dot_vars);
        }
        dot_vars.sort_unstable();
        dot_vars.dedup();
        let dot_vars: Vec<(usize, (usize, usize))> = dot_vars.into_iter().filter_map(|k| program.layout.vars[k].cols.map(|c| (k, c))).collect();
        if !dot_vars.is_empty() {
            // Each field is trimmed, which reads its bytes.
            let all = Lengths::new(&records);
            for &(k, _) in &dot_vars {
                select_cost = select_cost.saturating_add(all.rows()).saturating_add(program.field_bytes(k, &all));
            }
            if select_cost > allowance {
                return Err(too_much("selecting the records"));
            }
        }
        let mut dots = vec![(0usize, 0usize); dot_vars.len()];
        for r in &records {
            for (d, &(_, cols)) in dots.iter_mut().zip(&dot_vars) {
                if field(&data, r, cols) == b"." {
                    if d.0 == 0 {
                        d.1 = r.number;
                    }
                    d.0 += 1;
                }
            }
        }
        for (&(count, first), &(k, _)) in dots.iter().zip(&dot_vars) {
            if count > 0 {
                // First what to look for, as R shows 100 characters.
                let message = format!(
                    "{}: {count} fields are a lone `.`, kept here, blank in SAS, and an IF compares them \
                     (the first in record {first} of the data file); SAS may keep other records or give other values",
                    program.layout.vars[k].name
                );
                warn(&mut data_warnings, WarningKind::SkippedStatement, message);
            }
        }
        // The column a record must reach: for one kept, the last any
        // variable reads; for one dropped, the last read before the
        // DELETE that drops it. SAS's default FLOWOVER reads a short
        // record's missing fields from the next line.
        let lrecl_cut = |c: usize| program.layout.lrecl.map_or(c, |l| c.min(l));
        // Dropped records short of what INPUT read, and the furthest
        // column one of them was read to.
        let (mut short_dropped, mut dropped_col) = (0usize, 0usize);
        // Dropped records whose selection read a field that is not a
        // number, as `.`, and the first.
        let (mut bad_dropped, mut first_bad) = (0usize, 0usize);
        let kept: Vec<Rec> = records
            .into_iter()
            .filter(|r| match program.dropped_by(&data, r) {
                (None, _) => true,
                (Some(i), bad) => {
                    if bad {
                        if bad_dropped == 0 {
                            first_bad = r.number;
                        }
                        bad_dropped += 1;
                    }
                    if r.end - r.start < lrecl_cut(program.layout.delete_reads[i]) {
                        short_dropped += 1;
                        dropped_col = dropped_col.max(lrecl_cut(program.layout.delete_reads[i]));
                    }
                    false
                }
            })
            .collect();
        let costs = program.costs(&Lengths::new(&kept));
        let cost = (0..n).filter(|&k| wanted[k]).fold(select_cost, |sum, k| sum.saturating_add(costs[k]));
        if cost > allowance {
            return Err(too_much(&format!("reading {} records of the columns asked for", kept.len())));
        }
        if kept.is_empty() {
            warn(&mut data_warnings, WarningKind::NoRecords, "no record of the data file was kept".into());
        }
        if bad_dropped > 0 {
            warn(
                &mut data_warnings,
                WarningKind::NotANumber,
                format!(
                    "{bad_dropped} records were deleted by `IF ... THEN DELETE` on a value that is not a number, read as `.` \
                     (the first is record {first_bad} of the data file)"
                ),
            );
        }
        let layout = &program.layout;
        let last_col = layout.vars.iter().filter_map(|v| v.cols.map(|(_, e)| e)).max().unwrap_or(0);
        let last_col = lrecl_cut(last_col);
        let short_kept = kept.iter().filter(|r| r.end - r.start < last_col).count();
        let short = short_kept + short_dropped;
        // The furthest column a short record was read to.
        let last_col = if short_kept > 0 { last_col.max(dropped_col) } else { dropped_col };
        if short > 0 {
            warn(
                &mut data_warnings,
                WarningKind::ShortRecords,
                format!(
                    "{short} records are shorter than the columns INPUT reads from them, up to column {last_col}; \
                     is this the data file the setup describes?"
                ),
            );
        }

        // One pass, record by record, for the numeric types, the invalid
        // fields and the string values: on several threads, each taking
        // a run of the wanted columns, unless the file is small.
        let mut stats = vec![Stats::default(); n];
        let mut strings: Vec<Option<Vec<String>>> = vec![None; n];
        let mut bad: Vec<(usize, usize)> = vec![(0, 0); n];
        let mut nul: Vec<(usize, usize)> = vec![(0, 0); n];
        let mut cut: Vec<(usize, usize)> = vec![(0, 0); n];
        let mut inexact: Vec<(usize, usize)> = vec![(0, 0); n];
        let cols: Vec<usize> = (0..n).filter(|&k| wanted[k]).collect();
        let small = kept.len().saturating_mul(cols.len()) < SCAN_PARALLEL && !crate::threads::small_for_tests();
        let workers = if small { 1 } else { crate::threads::resolve(0).min(cols.len()).max(1) };
        let scan = |cols: &[usize]| scan_columns(&program, &data, &kept, utf8, cols);
        let scans: Vec<ColumnScan> = if workers == 1 {
            scan(&cols)?
        } else {
            let size = cols.len().div_ceil(workers);
            let parts: Vec<Result<Vec<ColumnScan>>> = std::thread::scope(|scope| {
                let handles: Vec<_> = cols.chunks(size).map(|c| scope.spawn(move || scan(c))).collect();
                handles.into_iter().map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
            });
            let mut scans = Vec::with_capacity(cols.len());
            for part in parts {
                scans.extend(part?);
            }
            scans
        };
        for c in scans {
            stats[c.k] = c.stats;
            strings[c.k] = c.strings;
            bad[c.k] = c.bad;
            nul[c.k] = c.nul;
            cut[c.k] = c.cut;
            inexact[c.k] = c.inexact;
        }
        for (k, &(count, first)) in bad.iter().enumerate() {
            if count > 0 {
                warn(
                    &mut data_warnings,
                    WarningKind::NotANumber,
                    format!("{}: {count} values are not numbers and read as `.` (the first in record {first} of the data file)", layout.vars[k].name),
                );
            }
        }
        for (k, &(count, first)) in nul.iter().enumerate() {
            if count > 0 {
                warn(
                    &mut data_warnings,
                    WarningKind::NulInString,
                    format!("{}: {count} values hold a NUL byte, where R's strings end (the first in record {first} of the data file)", layout.vars[k].name),
                );
            }
        }
        for (k, &(count, first)) in cut.iter().enumerate() {
            if count > 0 {
                warn(
                    &mut data_warnings,
                    WarningKind::CutCharacter,
                    format!(
                        "{}: {count} values have a character cut by the field's columns, shown as U+FFFD (the first in record {first} of the data file)",
                        layout.vars[k].name
                    ),
                );
            }
        }
        for (k, &(count, first)) in inexact.iter().enumerate() {
            if count > 0 {
                let var = &layout.vars[k];
                warn(
                    &mut data_warnings,
                    WarningKind::SkippedStatement,
                    format!(
                        "{}: {count} values need more than the {} bytes LENGTH gives it, so SAS would store them less precisely; \
                         they are read in full (the first in record {first} of the data file)",
                        var.name, var.bytes
                    ),
                );
            }
        }
        let sets = program.value_label_sets(&wanted, label_allowance(setup_bytes))?;
        Ok((FixedWidth { data, program, kept, stats, strings, sets }, data_first(data_warnings, warnings)))
    }

    /// The number of records kept.
    pub fn nrows(&self) -> usize {
        self.kept.len()
    }

    /// The number of variables the setup defines.
    pub fn ncols(&self) -> usize {
        self.program.layout.vars.len()
    }

    pub fn name(&self, k: usize) -> &str {
        &self.program.layout.vars[k].name
    }

    /// The variable label, or empty.
    pub fn label(&self, k: usize) -> &str {
        &self.program.layout.vars[k].label
    }

    pub fn is_string(&self, k: usize) -> bool {
        self.program.layout.vars[k].is_str
    }

    /// The smallest storage type that holds a numeric variable's values:
    /// byte, int or long when each is a whole number within its range,
    /// double otherwise.
    pub fn storage(&self, k: usize) -> StorageType {
        if self.is_string(k) {
            StorageType::Str
        } else {
            self.stats[k].storage()
        }
    }

    /// Whether any value of a numeric variable is `.a` to `.z`.
    pub fn has_letters(&self, k: usize) -> bool {
        self.stats[k].letters
    }

    /// A numeric variable's value labels, `.a` to `.z` among them, or
    /// `None`.
    pub fn value_labels(&self, k: usize) -> Option<&ValueLabelSet> {
        self.sets.of[k].map(|i| &self.sets.sets[i])
    }

    /// A numeric variable's value in a row (from 0) and its missing code:
    /// 0, or 1 to 27 for `.` to `.z`.
    pub fn number(&self, row: usize, k: usize) -> (f64, u8) {
        let (v, c, _) = self.program.number(&self.data, &self.kept[row], k);
        (v, c)
    }

    /// A string variable's value in a row (from 0).
    pub fn string(&self, row: usize, k: usize) -> &str {
        &self.strings[k].as_ref().expect("a string column that was read")[row]
    }
}

fn warn(warnings: &mut Vec<FixedWidthWarning>, kind: WarningKind, message: String) {
    match warnings.len().cmp(&MAX_WARNINGS) {
        std::cmp::Ordering::Less => warnings.push(FixedWidthWarning { kind, message }),
        std::cmp::Ordering::Equal => warnings.push(FixedWidthWarning {
            kind,
            message: format!("there are more warnings; only the first {MAX_WARNINGS} are listed"),
        }),
        std::cmp::Ordering::Greater => {}
    }
}

/// The warnings in the order they are shown: those about the data (bad
/// values, short records), then value labels with stray quotes, then the
/// rest, under one cap of [`MAX_WARNINGS`]. Each list may already end in
/// its own line saying there are more.
fn data_first(data: Vec<FixedWidthWarning>, setup: Vec<FixedWidthWarning>) -> Vec<FixedWidthWarning> {
    // The kind of a list's line saying there are more, kept for the
    // line that ends the whole. The setup's warnings keep up to half the
    // places, so that a data file with many cannot crowd them out either.
    let mut more = None;
    let data_cap = MAX_WARNINGS - setup.len().min(MAX_WARNINGS / 2);
    let mut cut = |mut ws: Vec<FixedWidthWarning>, cap: usize| {
        if ws.len() > cap {
            more = more.or(Some(ws[cap].kind));
            ws.truncate(cap);
        }
        ws
    };
    let (data, setup) = (cut(data, data_cap), cut(setup, MAX_WARNINGS));
    let (quotes, rest): (Vec<_>, Vec<_>) = setup.into_iter().partition(|w| w.kind == WarningKind::ValueLabelQuotes);
    let mut out = Vec::new();
    for w in data.into_iter().chain(quotes).chain(rest) {
        warn(&mut out, w.kind, w.message);
    }
    if let (Some(kind), MAX_WARNINGS) = (more, out.len()) {
        warn(&mut out, kind, String::new());
    }
    out
}

/// The UTF-8 byte order mark, which some editors write at the start of
/// a file.
const BOM: &[u8] = b"\xef\xbb\xbf";

/// A file's text: UTF-8 when it all is, windows-1252 otherwise. A UTF-8
/// byte order mark at the start is not part of it. Its memory is asked
/// for first: a copy that did not fit aborted, taking R down.
fn text(bytes: &[u8]) -> Result<Cow<'_, str>> {
    let bytes = bytes.strip_prefix(BOM).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => Ok(Cow::Borrowed(s)),
        Err(_) => {
            let mut s = String::new();
            s.try_reserve_exact(windows_1252_len(bytes)).map_err(|_| Error::invalid(NO_ROOM))?;
            push_windows_1252(bytes, &mut s);
            Ok(Cow::Owned(s))
        }
    }
}

/// A text whose lines end in CR alone, as old Mac files' do, with each
/// CR made LF, so that its lines are counted and a label's stray quotes
/// stop at its line's end; any other text as it is. The length is kept.
fn lines_by_cr(s: Cow<'_, str>) -> Result<Cow<'_, str>> {
    if !s.contains('\r') || s.contains('\n') {
        return Ok(s);
    }
    let mut owned = match s {
        Cow::Owned(o) => o,
        Cow::Borrowed(b) => {
            let mut o = String::new();
            o.try_reserve_exact(b.len()).map_err(|_| Error::invalid(NO_ROOM))?;
            o.push_str(b);
            o
        }
    };
    // CR and LF are ASCII, so the text stays UTF-8.
    let mut bytes = std::mem::take(&mut owned).into_bytes();
    for b in &mut bytes {
        if *b == b'\r' {
            *b = b'\n';
        }
    }
    Ok(Cow::Owned(String::from_utf8(bytes).expect("CR made LF is still UTF-8")))
}

// ---------------------------------------------------------------------
// Tokens and statements

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    /// A name or keyword.
    Word(String),
    /// A number as written, such as `98`, `4.` or `1.5`.
    Num(String),
    /// A quoted string, quotes removed.
    Str(String),
    /// `.` (1) or `.a` to `.z` (2 to 27).
    Missing(u8),
    /// Punctuation: `=`, `<=`, `(`, `$`, `@`, ...
    Sym(String),
}

impl Tok {
    fn is_word(&self, w: &str) -> bool {
        matches!(self, Tok::Word(s) if s.eq_ignore_ascii_case(w))
    }

    fn is_sym(&self, s: &str) -> bool {
        matches!(self, Tok::Sym(t) if t == s)
    }

    fn show(&self) -> String {
        match self {
            Tok::Word(s) | Tok::Num(s) | Tok::Sym(s) => s.clone(),
            Tok::Str(s) => format!("'{s}'"),
            Tok::Missing(UNDERSCORE) => "._".into(),
            Tok::Missing(c) => missing::name(*c).unwrap_or_default(),
        }
    }

    /// [`Tok::show`] cut to 80 characters, for a message: a token may be
    /// megabytes long, and copying it whole into an error could abort.
    fn shown(&self) -> String {
        match self {
            Tok::Word(s) | Tok::Num(s) | Tok::Sym(s) => excerpt(s),
            Tok::Str(s) => format!("'{}'", excerpt(s)),
            Tok::Missing(_) => self.show(),
        }
    }
}

/// `tok` as [`Tok::show`] shows it, a word in upper case if `upper`,
/// pushed onto `out` once there is room for it.
/// How many quoted names a file name written as a list holds, such as
/// `("a.dat" 'b.dat')`, which SAS reads as those files: 0 unless the
/// whole name, blanks trimmed, is in parentheses and holds only quoted
/// names, so a path that merely starts with `(` is one file.
/// Also returns the first name, without its quotes.
fn quoted_list(s: &str) -> (usize, &str) {
    let Some(inner) = s.trim().strip_prefix('(').and_then(|x| x.strip_suffix(')')) else { return (0, "") };
    let mut rest = inner.trim_start();
    let (mut n, mut first) = (0, "");
    while let Some(q) = rest.chars().next() {
        if q != '"' && q != '\'' {
            return (0, "");
        }
        let Some(end) = rest[1..].find(q) else { return (0, "") };
        if n == 0 {
            first = &rest[1..end + 1];
        }
        n += 1;
        rest = rest[end + 2..].trim_start();
        rest = rest.strip_prefix(',').unwrap_or(rest).trim_start();
    }
    (n, first)
}

/// How many files a list in parentheses names, from just inside its `(`
/// to its `)`: each quoted name one, and each fileref, `('a.dat' b)`, one
/// or, if a `FILENAME` gives it a list, two.
fn list_members(t: &[Tok], concatenated: &HashSet<String>) -> usize {
    t.iter()
        .take_while(|x| !x.is_sym(")"))
        .map(|x| match x {
            Tok::Str(_) => 1,
            Tok::Word(w) if concatenated.contains(&w.to_ascii_uppercase()) => 2,
            Tok::Word(_) => 1,
            _ => 0,
        })
        .sum()
}

/// Whether a file name holds `*` or `?`, which SAS matches against the
/// files there, as a shell does. No Windows path can hold them.
fn wildcard(s: &str) -> bool {
    s.contains(['*', '?'])
}

fn push_name(out: &mut String, tok: &Tok, upper: bool) -> Result<()> {
    let (quote, text) = match tok {
        Tok::Word(s) | Tok::Num(s) | Tok::Sym(s) => ("", s.as_str()),
        Tok::Str(s) => ("'", s.as_str()),
        Tok::Missing(_) => {
            let m = tok.show();
            out.try_reserve(m.len()).map_err(|_| Error::invalid(NO_ROOM))?;
            out.push_str(&m);
            return Ok(());
        }
    };
    out.try_reserve(text.len() + 2 * quote.len()).map_err(|_| Error::invalid(NO_ROOM))?;
    out.push_str(quote);
    if upper && matches!(tok, Tok::Word(_)) {
        out.extend(text.chars().map(|c| c.to_ascii_uppercase()));
    } else {
        out.push_str(text);
    }
    out.push_str(quote);
    Ok(())
}

/// `toks` shown joined by `sep`, cut to 80 characters with `...`.
/// Only the tokens that can show are read: a statement of millions would
/// otherwise be written out whole to show 80 characters. A token is cut
/// too, as one may be megabytes long.
fn toks_shown(toks: &[Tok], sep: &str) -> String {
    let mut s = String::new();
    let mut n = 0;
    for (i, t) in toks.iter().enumerate() {
        if n > 80 {
            break;
        }
        if i > 0 {
            for c in sep.chars().take(81 - n.min(81)) {
                s.push(c);
                n += 1;
            }
        }
        let (quote, text): (&str, Cow<str>) = match t {
            Tok::Word(w) | Tok::Num(w) | Tok::Sym(w) => ("", Cow::Borrowed(w)),
            Tok::Str(w) => ("'", Cow::Borrowed(w)),
            Tok::Missing(_) => ("", Cow::Owned(t.show())),
        };
        for c in quote.chars().chain(text.chars()).chain(quote.chars()).take(81 - n.min(81)) {
            s.push(c);
            n += 1;
        }
    }
    if n > 80 {
        s = s.chars().take(77).collect::<String>() + "...";
    }
    s
}

/// `s` cut to 80 characters, with `...` if it was cut, for a message.
fn excerpt(s: &str) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(80).collect();
    if chars.next().is_some() {
        head + "..."
    } else {
        head
    }
}

/// A place in the setup: its file's place among several (from 1), and the
/// line (from 1).
#[derive(Debug, Clone, Copy)]
struct Loc {
    file: Option<usize>,
    line: usize,
}

impl fmt::Display for Loc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.file {
            Some(file) => write!(f, "file {file} line {}", self.line),
            None => write!(f, "line {}", self.line),
        }
    }
}

/// Where a token is in its file's text: bytes `start..end`, on `line`.
#[derive(Debug, Clone, Copy)]
struct Span {
    start: usize,
    end: usize,
    line: usize,
}

struct Statement {
    /// Where the statement's first token is.
    loc: Loc,
    toks: Vec<Tok>,
    /// Each token's place, in step with `toks`.
    spans: Vec<Span>,
    /// For a statement read from a block comment that
    /// `commented_formats` reads as code, where the comment ends.
    comment: Option<usize>,
}

impl Statement {
    fn show(&self) -> String {
        format!("{}: {}", self.loc, self.code())
    }

    /// Its tokens, cut short, with the `;`.
    fn code(&self) -> String {
        format!("{};", toks_shown(&self.toks, " "))
    }

    fn error(&self, what: &str) -> Error {
        Error::invalid(format!("setup {}: {what}", self.loc))
    }

    /// The text of the setup file the statement is in.
    fn src<'s>(&self, texts: &'s [Cow<str>]) -> &'s str {
        &texts[self.loc.file.map_or(0, |f| f - 1)]
    }
}

/// A comment that may hold commented-out missing-value recodes: a block
/// comment between statements or a `* ... ;` comment statement, split on
/// `;` into pieces lexed one by one. `None` stands for a piece that did
/// not lex.
struct Unit {
    loc: Loc,
    pieces: Vec<Option<Statement>>,
}

/// What [`statements`] gives: a statement, or (with `commented_recodes`)
/// a comment that may hold recodes, in setup order.
enum Item {
    Statement(Statement),
    Comment(Unit),
}

/// Split SAS source into statements of tokens: comments dropped, quoted
/// strings kept whole, statements ended by `;` outside quotes. `file` is
/// the file's place among several setup files. With `commented_formats`,
/// a block comment between statements that [`commented_format`] accepts
/// is read as code. With `commented_recodes`, every other block comment
/// between statements, and every `* ... ;` comment statement, is kept as
/// an [`Item::Comment`].
/// With `long_names` false, a name longer than [`MAX_NAME`] is an error.
fn statements(src: &str, file: Option<usize>, commented_formats: bool, commented_recodes: bool, long_names: bool) -> Result<Vec<Item>> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut toks: Vec<Tok> = Vec::new();
    let mut spans: Vec<Span> = Vec::new();
    let mut start_line = 0;
    let mut line = 1;
    let mut i = 0;
    // Where the block comment being read as code ends.
    let mut close: Option<usize> = None;
    while i < b.len() {
        let c = b[i];
        if close == Some(i) {
            close = None;
            i += 2;
        } else if c == b'\n' {
            line += 1;
            i += 1;
        } else if c.is_ascii_whitespace() {
            i += 1;
        } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
            let body = i + 2;
            let Some(end) = (body..b.len()).find(|&j| b[j] == b'*' && b.get(j + 1) == Some(&b'/')) else {
                return Err(Error::invalid(format!("setup {}: a /* comment is not closed", Loc { file, line })));
            };
            let between = toks.is_empty() && close.is_none();
            if commented_formats && between && commented_format(&src[body..end])? {
                close = Some(end);
                i = body;
            } else {
                if commented_recodes && between {
                    push_comment(&mut out, comment_unit(src, body, end, file, line)?)?;
                }
                line += b[i..end].iter().filter(|&&c| c == b'\n').count();
                if close == Some(end) {
                    close = None;
                }
                i = end + 2;
            }
        } else if c == b'*' && toks.is_empty() {
            // A comment statement, up to the next `;`.
            let first = (i, line);
            while i < b.len() && b[i] != b';' {
                line += (b[i] == b'\n') as usize;
                i += 1;
            }
            // SAS runs macro statements inside a `*` comment, so one may
            // start a macro definition, which parse_setup rejects. Only
            // for code: `long_names` is false only when the setup is
            // read as code, not when a comment's text is classified.
            if !long_names && close.is_none() && opens_macro(&b[first.0..i]) {
                return Err(Error::invalid(format!(
                    "setup {}: %MACRO: macro definitions are not supported",
                    Loc { file, line: first.1 }
                )));
            }
            if commented_recodes && close.is_none() && i < b.len() {
                push_comment(&mut out, comment_unit(src, first.0 + 1, i, file, first.1)?)?;
            }
            i += 1;
        } else if c == b';' {
            if !toks.is_empty() {
                let loc = Loc { file, line: start_line };
                // Trimmed, as a setup of many short statements would
                // otherwise hold several times their size in spare room.
                let (mut t, mut sp) = (std::mem::take(&mut toks), std::mem::take(&mut spans));
                t.shrink_to_fit();
                sp.shrink_to_fit();
                room(&mut out)?;
                out.push(Item::Statement(Statement { loc, toks: t, spans: sp, comment: close }));
            }
            i += 1;
        } else {
            if toks.is_empty() {
                start_line = line;
            }
            let (tok, next) = token(b, i, Loc { file, line })?;
            if let Tok::Word(w) = &tok {
                if w.len() > MAX_NAME && !long_names {
                    return Err(Error::invalid(format!(
                        "setup {}: the name {}... is longer than {MAX_NAME} characters, the most SAS allows",
                        Loc { file, line },
                        &w[..MAX_NAME]
                    )));
                }
            }
            room(&mut spans)?;
            room(&mut toks)?;
            spans.push(Span { start: i, end: next, line });
            line += b[i..next].iter().filter(|&&c| c == b'\n').count();
            toks.push(tok);
            i = next;
        }
    }
    if !toks.is_empty() {
        room(&mut out)?;
        out.push(Item::Statement(Statement { loc: Loc { file, line: start_line }, toks, spans, comment: None }));
    }
    Ok(out)
}

/// Whether `text` holds `%MACRO` (`%` and the word MACRO, in any case,
/// perhaps with blanks between).
fn opens_macro(text: &[u8]) -> bool {
    text.iter().enumerate().filter(|(_, &c)| c == b'%').any(|(i, _)| {
        let rest = text[i + 1..].trim_ascii_start();
        rest.len() >= 5 && rest[..5].eq_ignore_ascii_case(b"MACRO") && !rest.get(5).is_some_and(|&c| c.is_ascii_alphanumeric() || c == b'_')
    })
}

/// Keep a comment that may hold recodes: one with no statements in it
/// holds none, and a setup of many such comments would otherwise take
/// memory far beyond its size.
fn push_comment(out: &mut Vec<Item>, unit: Unit) -> Result<()> {
    if !unit.pieces.is_empty() {
        room(out)?;
        out.push(Item::Comment(unit));
    }
    Ok(())
}

/// Room in `v` for one more, or an error: a setup of tens of megabytes
/// of tokens would otherwise ask for more memory than there is and abort
/// R. A one-byte token takes up to about 95 bytes, so a setup of them
/// takes up to about that many times its size.
fn room<T>(v: &mut Vec<T>) -> Result<()> {
    if v.len() == v.capacity() {
        v.try_reserve(1).map_err(|_| Error::invalid(NO_ROOM))?;
    }
    Ok(())
}

/// The error of [`room`].
const NO_ROOM: &str = "the setup file's statements do not fit in memory";

/// The statements of `src`, with no comment read as code.
fn plain_statements(src: &str) -> Result<Vec<Statement>> {
    // Only to tell what a comment holds: a long name is an error when the
    // statements are read as code.
    let mut out = Vec::new();
    for item in statements(src, None, false, false, true)? {
        if let Item::Statement(st) = item {
            room(&mut out)?;
            out.push(st);
        }
    }
    Ok(out)
}

/// Where the comment piece starting at `b[a]` ends: the first `;` before
/// `end`, outside a quoted string that closes on its own line if the
/// piece starts with `IF`, so that `IF S = ';' THEN X = .;` is one rule.
/// A quote that does not close there is prose, such as an apostrophe, and
/// a `;` after it still ends the piece; so does one in the quotes of a
/// piece of prose, which cannot hide a rule's neighbours.
fn piece_end(b: &[u8], a: usize, end: usize) -> usize {
    let first = (a..end).find(|&j| !b[j].is_ascii_whitespace()).unwrap_or(end);
    let rule = b[first..end].get(..2).is_some_and(|w| w.eq_ignore_ascii_case(b"IF"))
        && !b.get(first + 2).is_some_and(|&c| c.is_ascii_alphanumeric() || c == b'_');
    if !rule {
        return (a..end).find(|&j| b[j] == b';').unwrap_or(end);
    }
    let mut j = a;
    while j < end {
        match b[j] {
            b';' => return j,
            q @ (b'\'' | b'"') => {
                let mut k = j + 1;
                let close = loop {
                    match b.get(k) {
                        Some(&c) if k < end && c == q && b.get(k + 1) == Some(&q) && k + 1 < end => k += 2,
                        Some(&c) if k < end && c == q => break Some(k),
                        Some(&c) if k < end && c != b'\n' => k += 1,
                        _ => break None,
                    }
                };
                j = close.map_or(j + 1, |k| k + 1);
            }
            _ => j += 1,
        }
    }
    end
}

/// The comment `src[start..end]`, which begins on `line`, split on `;`
/// outside quotes that close on their line (so that a quote cannot run
/// past a line's end) into pieces each lexed on its own. A final piece without `;` counts: the comment is lexed apart
/// from the code around it. Empty pieces are left out.
fn comment_unit(src: &str, start: usize, end: usize, file: Option<usize>, line: usize) -> Result<Unit> {
    let b = &src.as_bytes()[..end];
    let mut pieces = Vec::new();
    let mut line_at = line;
    let mut a = start;
    while a < end {
        let stop = piece_end(b, a, end);
        let mut toks = Vec::new();
        let mut spans = Vec::new();
        let mut l = line_at;
        let mut first_line = l;
        let mut i = a;
        let mut ok = true;
        while i < stop {
            let c = b[i];
            if c == b'\n' {
                l += 1;
                i += 1;
            } else if c.is_ascii_whitespace() {
                i += 1;
            } else {
                if toks.is_empty() {
                    first_line = l;
                }
                match token(&b[..stop], i, Loc { file, line: l }) {
                    Ok((tok, next)) => {
                        room(&mut spans)?;
                        room(&mut toks)?;
                        spans.push(Span { start: i, end: next, line: l });
                        l += b[i..next].iter().filter(|&&c| c == b'\n').count();
                        toks.push(tok);
                        i = next;
                    }
                    // Running out of memory is an error, not a piece
                    // that is not code.
                    Err(e) if e.message == NO_ROOM => return Err(e),
                    Err(_) => {
                        ok = false;
                        break;
                    }
                }
            }
        }
        room(&mut pieces)?;
        if !ok {
            pieces.push(None);
        } else if !toks.is_empty() {
            toks.shrink_to_fit();
            spans.shrink_to_fit();
            pieces.push(Some(Statement { loc: Loc { file, line: first_line }, toks, spans, comment: None }));
        }
        line_at += b[a..stop].iter().filter(|&&c| c == b'\n').count();
        a = stop + 1;
    }
    Ok(Unit { loc: Loc { file, line }, pieces })
}

/// Whether a block comment's text, ignoring whitespace, is a `PROC FORMAT`
/// step (`PROC FORMAT;`, `VALUE` statements, and an optional `RUN;` or
/// `QUIT;`) or one `FORMAT` statement. A comment that only mentions them
/// is not. Running out of memory is an error, not a comment.
fn commented_format(body: &str) -> Result<bool> {
    if !body.trim_end().ends_with(';') {
        return Ok(false);
    }
    // Only a comment whose first statement starts `PROC FORMAT` or
    // `FORMAT` is tokenized whole: a long one of prose could otherwise
    // not fit in memory.
    if !format_start(body.as_bytes()) {
        return Ok(false);
    }
    let stmts = match plain_statements(body) {
        Ok(stmts) => stmts,
        Err(e) if e.message == NO_ROOM => return Err(e),
        Err(_) => return Ok(false),
    };
    let format = match stmts.as_slice() {
        [proc, rest @ ..] if proc.toks[0].is_word("PROC") && proc.toks.get(1).is_some_and(|t| t.is_word("FORMAT")) && format_options(&proc.toks[2..]) => {
            let values = match rest {
                [values @ .., last] if last.toks.len() == 1 && (last.toks[0].is_word("RUN") || last.toks[0].is_word("QUIT")) => values,
                _ => rest,
            };
            !values.is_empty() && values.iter().all(|s| s.toks[0].is_word("VALUE"))
        }
        [format] if format.toks[0].is_word("FORMAT") => {
            // Every name is given a format, and one a format of the
            // setup's: prose such as `FORMAT X f. is an example;` leaves
            // names without one.
            // One with no `yn.` is read only if it names variables already
            // defined (see `parse_setup`): a word too long for a SAS name there is
            // prose, not an error.
            let long = format.toks.iter().any(|t| matches!(t, Tok::Word(w) if w.len() > MAX_NAME));
            let (mut any, mut value, mut bare) = (false, false, false);
            // A format with no name before it, `X yn8.2 retired.`, is
            // prose too.
            format_pairs(format, |_, f| match f {
                Pair::Value(_) => (any, value) = (true, true),
                // `yn8.2` may be the setup's too: see [`decimal_comment`].
                Pair::Decimal(_) => any = true,
                Pair::Other(_) | Pair::Text => {}
                Pair::None => bare = true,
            })
            .is_ok_and(|loose| !loose)
                && any
                && !bare
                && (value || !long)
        }
        _ => false,
    };
    Ok(format)
}

/// Whether `t`, the rest of a `PROC FORMAT` statement, is only its
/// options: `LIBRARY=lib.cat`, `CNTLOUT=work.f`, `FMTLIB` and the like.
/// Prose, `PROC FORMAT is shown here for reference;`, is not.
fn format_options(t: &[Tok]) -> bool {
    const FLAGS: [&str; 3] = ["FMTLIB", "PAGE", "NOREPLACE"];
    const VALUED: [&str; 6] = ["LIBRARY", "LIB", "CNTLIN", "CNTLOUT", "MAXLABLEN", "MAXSELEN"];
    let mut i = 0;
    while i < t.len() {
        if FLAGS.iter().any(|f| t[i].is_word(f)) {
            i += 1;
            continue;
        }
        if !(VALUED.iter().any(|v| t[i].is_word(v)) && t.get(i + 1).is_some_and(|x| x.is_sym("="))) {
            return false;
        }
        let data_set = t[i].is_word("CNTLIN") || t[i].is_word("CNTLOUT");
        let number = t[i].is_word("MAXLABLEN") || t[i].is_word("MAXSELEN");
        i += 2;
        let fits = match t.get(i) {
            Some(Tok::Num(_)) => true,
            Some(Tok::Word(_) | Tok::Str(_)) => !number,
            _ => false,
        };
        if !fits {
            return false;
        }
        i += 1;
        // A number is the whole value.
        if number {
            continue;
        }
        // `lib.cat` lexes as `lib`, `.` and `cat`; `lib.a` as `lib` and `.a`.
        match (t.get(i), t.get(i + 1)) {
            (Some(Tok::Missing(SYSTEM)), Some(Tok::Word(_))) => i += 2,
            (Some(Tok::Missing(c)), _) if *c != SYSTEM => i += 1,
            _ => {}
        }
        // A data set's options, `CNTLIN=f(WHERE=(...))`, each `name=`.
        if data_set && t.get(i).is_some_and(|x| x.is_sym("(")) {
            if !(matches!(t.get(i + 1), Some(Tok::Word(_))) && t.get(i + 2).is_some_and(|x| x.is_sym("="))) {
                return false;
            }
            let mut depth = 0usize;
            while i < t.len() {
                if t[i].is_sym("(") {
                    depth += 1;
                } else if t[i].is_sym(")") {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                i += 1;
            }
            if depth != 0 {
                return false;
            }
            i += 1;
        }
    }
    true
}

/// Whether the first statement of `b`, as [`statements`] splits it
/// (past empty statements and `* ... ;` comments), starts `PROC FORMAT`
/// or `FORMAT`. Nothing is copied.
fn format_start(b: &[u8]) -> bool {
    let word_char = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let skip_space = |mut i: usize| {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        i
    };
    let word = |i: usize| {
        let end = if b.get(i).is_some_and(|&c| c.is_ascii_alphabetic() || c == b'_') {
            (i..b.len()).find(|&j| !word_char(b[j])).unwrap_or(b.len())
        } else {
            i
        };
        (&b[i..end], end)
    };
    let mut i = skip_space(0);
    while let Some(&c) = b.get(i) {
        match c {
            b';' => i = skip_space(i + 1),
            b'*' => i = skip_space((i..b.len()).find(|&j| b[j] == b';').map_or(b.len(), |j| j + 1)),
            _ => break,
        }
    }
    let (first, next) = word(i);
    if first.eq_ignore_ascii_case(b"FORMAT") {
        return true;
    }
    first.eq_ignore_ascii_case(b"PROC") && word(skip_space(next)).0.eq_ignore_ascii_case(b"FORMAT")
}

/// The token starting at `b[i]` and the index after it.
/// A copy of the ASCII word or number `b`, once there is room for it: a
/// name of many megabytes that did not fit aborted, taking R down.
fn owned_ascii(b: &[u8]) -> Result<String> {
    let mut s = String::new();
    s.try_reserve_exact(b.len()).map_err(|_| Error::invalid(NO_ROOM))?;
    s.push_str(std::str::from_utf8(b).expect("a word or number is ASCII"));
    Ok(s)
}

fn token(b: &[u8], i: usize, loc: Loc) -> Result<(Tok, usize)> {
    let c = b[i];
    let word_char = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    if c == b'\'' || c == b'"' {
        // Where it ends, first, so that its memory is asked for before it
        // is copied: a long one that did not fit aborted, taking R down.
        let mut j = i + 1;
        loop {
            match b.get(j) {
                None => return Err(Error::invalid(format!("setup {loc}: a quoted string is not closed"))),
                Some(&q) if q == c && b.get(j + 1) == Some(&c) => j += 2,
                Some(&q) if q == c => break,
                Some(_) => j += 1,
            }
        }
        let mut s = Vec::new();
        s.try_reserve_exact(j - i - 1).map_err(|_| Error::invalid(NO_ROOM))?;
        let mut j = i + 1;
        loop {
            match b.get(j) {
                None => return Err(Error::invalid(format!("setup {loc}: a quoted string is not closed"))),
                Some(&q) if q == c && b.get(j + 1) == Some(&c) => {
                    s.push(c);
                    j += 2;
                }
                Some(&q) if q == c => break,
                Some(&x) => {
                    s.push(x);
                    j += 1;
                }
            }
        }
        // The source is valid UTF-8 and quotes are ASCII, so this is too,
        // and is moved, not copied.
        let s = String::from_utf8(s).expect("a quoted string of UTF-8 text is UTF-8");
        return Ok((Tok::Str(s), j + 1));
    }
    if c.is_ascii_alphabetic() || c == b'_' {
        let mut j = i;
        while j < b.len() && word_char(b[j]) {
            j += 1;
        }
        return Ok((Tok::Word(owned_ascii(&b[i..j])?), j));
    }
    if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
        let mut j = i;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if b.get(j) == Some(&b'.') {
            j += 1;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
        }
        if matches!(b.get(j), Some(b'e' | b'E')) && b.get(j + 1).is_some_and(|d| d.is_ascii_digit() || *d == b'-' || *d == b'+') {
            j += 2;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
        }
        return Ok((Tok::Num(owned_ascii(&b[i..j])?), j));
    }
    if c == b'.' {
        // `.A` but not `.ABC`; `.` alone (also ending a format name).
        if let Some(&l) = b.get(i + 1) {
            if (l.is_ascii_alphabetic() || l == b'_') && !b.get(i + 2).is_some_and(|&x| word_char(x)) {
                let code = if l == b'_' { UNDERSCORE } else { l.to_ascii_lowercase() - b'a' + 2 };
                return Ok((Tok::Missing(code), i + 2));
            }
        }
        return Ok((Tok::Missing(SYSTEM), i + 1));
    }
    for op in ["<=", ">=", "^=", "~=", "=<", "=>"] {
        if b[i..].starts_with(op.as_bytes()) {
            return Ok((Tok::Sym(op.into()), i + 2));
        }
    }
    // The character's length from its first byte: the source is valid
    // UTF-8. Decoding from `b[i..]` would check the rest of the file each
    // time, which made a 1.5 MB setup take half a second.
    let len = match c {
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xff => 4,
        _ => 1,
    }
    .min(b.len() - i);
    Ok((Tok::Sym(String::from_utf8_lossy(&b[i..i + len]).into_owned()), i + len))
}

// ---------------------------------------------------------------------
// The setup's layout

impl Const {
    /// Text as Windows-1252, as [`Layout::encode_text`] encodes it.
    fn encode_text(&mut self) -> Result<()> {
        if let Const::Str(s) = self {
            // Text is UTF-8 until it is encoded, and is encoded once.
            let text = String::from_utf8_lossy(s);
            *s = to_windows_1252(&text).ok_or_else(|| {
                let shown: String = text.chars().take(40).collect();
                Error::invalid(format!(
                    "the setup's text '{shown}' has a character that Windows-1252, the data file's encoding, has not: \
                     no field could hold it"
                ))
            })?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Const {
    Num(f64),
    Missing(u8),
    /// Text, as UTF-8 until [`Layout::encode_text`] makes it the data
    /// file's encoding.
    Str(Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Op {
    /// Whether the comparison holds, given how its two sides order.
    fn holds(self, ord: std::cmp::Ordering) -> bool {
        use std::cmp::Ordering::*;
        match self {
            Op::Eq => ord == Equal,
            Op::Ne => ord != Equal,
            Op::Lt => ord == Less,
            Op::Le => ord != Greater,
            Op::Gt => ord == Greater,
            Op::Ge => ord != Less,
        }
    }
}

/// A condition. `AND` and `OR` hold all their operands in one list, so
/// that a long `OR` or `IN` list is not a deep tree: only parentheses
/// nest, at most [`MAX_DEPTH`] deep.
#[derive(Debug, Clone)]
enum Cond {
    Cmp { var: usize, op: Op, value: Const },
    And(Vec<Cond>),
    Or(Vec<Cond>),
}

impl Cond {
    fn vars(&self, out: &mut Vec<usize>) {
        match self {
            Cond::Cmp { var, .. } => out.push(*var),
            Cond::And(cs) | Cond::Or(cs) => cs.iter().for_each(|c| c.vars(out)),
        }
    }

    /// The string variables a comparison of which holds for a field of
    /// `.` and not for a blank one, or the other way: SAS's column input
    /// reads a lone `.` as blank, and this reader keeps it.
    fn dot_vars(&self, out: &mut Vec<usize>) {
        match self {
            Cond::Cmp { var, op, value: Const::Str(t) } => {
                if op.holds(padded_cmp(b".", t)) != op.holds(padded_cmp(b"", t)) {
                    out.push(*var);
                }
            }
            Cond::Cmp { .. } => {}
            Cond::And(cs) | Cond::Or(cs) => cs.iter().for_each(|c| c.dot_vars(out)),
        }
    }

    /// The codes of `X = a OR X = b ...` on `target`, or `None`.
    fn recode_codes(&self, target: usize, out: &mut Vec<f64>) -> bool {
        match self {
            Cond::Cmp { var, op: Op::Eq, value: Const::Num(v) } if *var == target => {
                out.push(*v);
                true
            }
            Cond::Or(cs) => cs.iter().all(|c| c.recode_codes(target, out)),
            _ => false,
        }
    }

    /// Each text compared, as [`Layout::encode_text`] encodes it.
    fn encode_text(&mut self) -> Result<()> {
        match self {
            Cond::Cmp { value, .. } => value.encode_text(),
            Cond::And(cs) | Cond::Or(cs) => cs.iter_mut().try_for_each(Cond::encode_text),
        }
    }

    /// `cs` joined by `OR`, or the one condition.
    fn or(mut cs: Vec<Cond>) -> Cond {
        if cs.len() == 1 {
            cs.pop().unwrap()
        } else {
            Cond::Or(cs)
        }
    }
}

struct Var {
    name: String,
    is_str: bool,
    /// The columns of its last `INPUT` spec, from 1; `None` for a
    /// variable made by `INPUT(...)`.
    cols: Option<(usize, usize)>,
    /// For a variable made by `name = INPUT(src, w.)`: `src` and `w`.
    from: Option<(usize, usize)>,
    label: String,
    format: Option<String>,
    /// The bytes a numeric `LENGTH` gives a number, 3 to 8.
    bytes: u8,
}

/// `IF cond THEN target = value`, in setup order.
struct Assign {
    loc: Loc,
    target: usize,
    cond: Cond,
    value: Const,
    /// For a recode read from a comment (`commented_recodes`), the
    /// statement as warnings show it.
    comment: Option<String>,
}

#[derive(Default)]
struct Layout {
    vars: Vec<Var>,
    /// `VALUE` sets by lower-case name, with their name as written.
    formats: HashMap<String, (String, Vec<ValueLabel>)>,
    /// Every `VALUE` name, lower case, string formats included.
    format_names: HashSet<String>,
    lrecl: Option<usize>,
    fixed: bool,
    /// An `INFILE` has set `fixed` and `lrecl`.
    infile: bool,
    /// The file the first `INFILE` names: its quoted path, or its
    /// fileref in upper case.
    infile_name: String,
    /// Filerefs, in upper case, that a `FILENAME` gives a list of files:
    /// SAS reads them one after another.
    concatenated: HashSet<String>,
    /// Conditions under which a record is dropped.
    deletes: Vec<Cond>,
    /// Per condition in `deletes`, the last column an `INPUT` before it
    /// reads: a record it drops must reach that far.
    delete_reads: Vec<usize>,
    /// The last column the `INPUT`s parsed so far read.
    reach: usize,
    assigns: Vec<Assign>,
    /// Variables made by `INPUT(...)`, with the number of `assigns`
    /// before their statement.
    made: Vec<(usize, usize)>,
    /// Variable index by lower-case name.
    by_name: HashMap<String, usize>,
    /// Warnings about commented recodes, given only by a read that uses
    /// recodes.
    comment_warnings: Vec<FixedWidthWarning>,
}

impl Layout {
    /// The texts the setup compares and assigns, encoded as Windows-1252
    /// for a data file that is not UTF-8: its fields are compared byte
    /// by byte, and read as Windows-1252. A text with a character that
    /// Windows-1252 has not is an error: as any bytes, it could match
    /// a field of other characters. A commented recode with one is
    /// skipped with a warning, as a commented rule never makes a read
    /// fail.
    fn encode_text(&mut self, warnings: &mut Vec<FixedWidthWarning>) -> Result<()> {
        for c in &mut self.deletes {
            c.encode_text()?;
        }
        let mut keep = vec![true; self.assigns.len()];
        for (i, a) in self.assigns.iter_mut().enumerate() {
            match (a.cond.encode_text().and_then(|()| a.value.encode_text()), &a.comment) {
                (Ok(()), _) => {}
                (Err(e), None) => return Err(e),
                (Err(_), Some(comment)) => {
                    keep[i] = false;
                    let message = format!("skipped commented {comment} (its text has a character that Windows-1252, the data file's encoding, has not)");
                    warn(warnings, WarningKind::SkippedStatement, message);
                }
            }
        }
        if keep.contains(&false) {
            self.retain_assigns(&keep);
        }
        Ok(())
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.by_name.get(&name.to_ascii_lowercase()).copied()
    }

    /// Cut each text assigned to a string to the string's length, its
    /// columns' count, as SAS does: after `S = 'AB'` a one-column `S` is
    /// `'A'`. Text from a UTF-8 file is cut before a character that
    /// would not fit whole.
    /// A text cut to end in a tab warns, as the tab is then dropped.
    fn fit_text(&mut self, utf8: bool, warnings: &mut Vec<FixedWidthWarning>) {
        for a in &mut self.assigns {
            let (Const::Str(s), Some((start, end))) = (&mut a.value, self.vars[a.target].cols) else { continue };
            let mut w = end - start + 1;
            if w >= s.len() {
                continue;
            }
            // A UTF-8 character's later bytes are 0b10xxxxxx.
            let cols = w;
            while utf8 && w > 0 && s[w] & 0xc0 == 0x80 {
                w -= 1;
            }
            // SAS keeps the character's first bytes, which are not text.
            if w < cols {
                let message = format!("{}: IF assigns a text that the string's {cols} columns cut inside a character, which is dropped", a.loc);
                warn(warnings, WarningKind::CutCharacter, message);
            }
            s.truncate(w);
            if a.comment.is_none() && s.iter().rev().take_while(|c| c.is_ascii_whitespace()).any(|&c| c != b' ') {
                let message = format!("{}: IF assigns a text that the string's length cuts to end in a tab or other white space that is not a blank, which is then dropped; SAS keeps it", a.loc);
                warn(warnings, WarningKind::SkippedStatement, message);
            }
        }
    }

    /// Keep the assignments whose `keep` is true, and `made`'s counts in
    /// step with them.
    fn retain_assigns(&mut self, keep: &[bool]) {
        // kept[i]: how many of the first `i` are kept.
        let kept: Vec<usize> = std::iter::once(0)
            .chain(keep.iter().scan(0, |n, &k| {
                *n += k as usize;
                Some(*n)
            }))
            .collect();
        for m in &mut self.made {
            m.1 = kept[m.1];
        }
        let mut keep = keep.iter();
        self.assigns.retain(|_| *keep.next().unwrap());
    }
}

fn parse_setup(
    texts: &[Cow<str>],
    commented_formats: bool,
    commented_recodes: bool,
    warnings: &mut Vec<FixedWidthWarning>,
) -> Result<Layout> {
    let several = texts.len() > 1;
    let mut items = Vec::new();
    for (k, src) in texts.iter().enumerate() {
        let more = statements(src, several.then_some(k + 1), commented_formats, commented_recodes, false)?;
        // The first file's list is taken whole, not copied.
        if items.is_empty() {
            items = more;
        } else {
            items.try_reserve(more.len()).map_err(|_| Error::invalid(NO_ROOM))?;
            items.extend(more);
        }
    }
    let mut layout = Layout::default();
    let mut in_format = false;
    let mut in_data = false;
    // In a PROC step other than PROC FORMAT, whose statements are skipped.
    let mut in_other_proc = false;
    // A DATA step came earlier. CDC's 2002 setups put FORMAT after the
    // RUN of a PROC FORMAT step that follows the DATA step, so LABEL and
    // FORMAT outside any step apply to the DATA step's variables.
    let mut saw_data = false;
    let mut saw_input = false;
    // This DATA step has an INPUT: where a commented recode may be read.
    let mut step_input = false;
    // The previous statement was `IF ... THEN DELETE`, so `ELSE` may follow.
    let mut after_delete = false;
    // This DATA step's last INPUT ends with `@`, holding its record.
    let mut held = false;
    let mut labels: Vec<(Loc, String, String)> = Vec::new();
    let mut label_statements: Vec<&Statement> = Vec::new();
    // Each FORMAT pair, with the number of variables INPUT defined
    // before it and of `lengths` before it: `_NUMERIC_` and the like are
    // those variables.
    let mut formats: Vec<FormatPair> = Vec::new();
    // Names a numeric LENGTH, a FORMAT or a LABEL in the DATA step gave
    // before INPUT defined them, with the number of variables defined then and
    // the statement: SAS makes them columns, in that place.
    let mut lengths: Vec<Named> = Vec::new();
    // The names in `lengths`, in lower case: searching `lengths` itself
    // for each FORMAT name took time quadratic in the setup's size.
    let mut length_seen: HashSet<String> = HashSet::new();
    // The names in `length_seen` that only a LABEL has named so far: a
    // character FORMAT after it still sets the string's length.
    let mut label_only: HashSet<String> = HashSet::new();
    // Where `OPTIONS LRECL=` first appears.
    let mut options_lrecl: Option<Loc> = None;
    // The names a string's LENGTH in the step gave, in lower case: a
    // FORMAT after it does not set their length.
    let mut text_lengths: HashSet<String> = HashSet::new();
    // The names this DATA step's LENGTH gives a number's length before
    // INPUT defines them, in lower case, and where: SAS makes each a
    // number, and an INPUT reading it as a string is an error there.
    let mut step_numbers: HashMap<String, Loc> = HashMap::new();
    // The names this DATA step's INPUT read, in lower case.
    let mut step_read: HashSet<String> = HashSet::new();
    // Whether such a LENGTH names a list such as `S1-S3`, whose names
    // are not all in `text_lengths`.
    let mut text_length_lists = false;
    // The bytes each numeric LENGTH gives, by lower-case name; `None`
    // for DEFAULT=.
    let mut sizes: Vec<(Option<String>, usize)> = Vec::new();
    // The library of this PROC FORMAT step (`LIBRARY=`), in upper case,
    // and that of each format defined. Shared, not copied: a long
    // library name copied for each of many formats took gigabytes.
    let mut library: Rc<String> = Rc::new("WORK.FORMATS".into());
    let mut libraries: HashMap<String, Rc<String>> = HashMap::new();
    let mut all_libraries: HashSet<Rc<String>> = HashSet::from([Rc::clone(&library)]);
    let mut duplicates: Vec<String> = Vec::new();
    // The variables in `duplicates`.
    let mut seen: HashSet<usize> = HashSet::new();
    // The step's state before a block comment read as code: what follows
    // the comment is in the step it interrupted, as SAS, which never
    // reads it, would have it.
    // The library too: a commented `PROC FORMAT LIBRARY=...` names none.
    let mut before_comment: Option<([bool; 6], Rc<String>)> = None;
    // The block comment being read as code, by its file and where it
    // ends.
    let mut block: Option<(Option<usize>, usize)> = None;
    for item in &items {
        let comment = match item {
            Item::Statement(st) => st.comment.map(|end| (st.loc.file, end)),
            Item::Comment(_) => None,
        };
        if comment != block {
            if let Some((state, lib)) = before_comment.take() {
                [in_format, in_data, in_other_proc, step_input, after_delete, held] = state;
                library = lib;
            }
            if comment.is_some() {
                before_comment =
                    Some(([in_format, in_data, in_other_proc, step_input, after_delete, held], Rc::clone(&library)));
            }
            block = comment;
        }
        let st = match item {
            Item::Statement(st) => st,
            // A comment changes no state, so `ELSE INPUT` still follows
            // its `IF ... THEN DELETE` across one.
            Item::Comment(unit) => {
                if in_data && step_input {
                    commented_unit(unit, &texts[unit.loc.file.map_or(0, |f| f - 1)], &mut layout);
                }
                continue;
            }
        };
        // SAS reserves no statement's word: `RUN = ...`, `TITLE = ...`
        // and the like assign a variable of that name, so a statement
        // whose second token is `=` has no head.
        let head = match &st.toks[0] {
            Tok::Word(w) if !st.toks.get(1).is_some_and(|t| t.is_sym("=")) => w.to_ascii_uppercase(),
            _ => String::new(),
        };
        // A macro definition's statements run only where it is called,
        // and where it ends depends on macro comments and quoting that
        // the reader does not follow: it is not read.
        // Even in a `%* ...;` macro comment: where one ends depends on
        // block comments and quotes the reader does not follow.
        if st.toks.windows(2).any(|w| w[0].is_sym("%") && w[1].is_word("MACRO")) {
            return Err(st.error("%MACRO: macro definitions are not supported"));
        }
        let was_after_delete = std::mem::take(&mut after_delete);
        // Statements whose texts are read: labels, value labels and the
        // texts IF compares and assigns.
        if matches!(head.as_str(), "LABEL" | "VALUE" | "IF") || head.is_empty() {
            macro_in_quotes(st, st.src(texts), warnings);
        }
        match head.as_str() {
            // FILENAME's record options would apply to an INFILE naming
            // its fileref; only INFILE's are read.
            "FILENAME" => {
                // The first word after FILENAME is the fileref.
                let option = |w: &[Tok]| (w[0].is_word("RECFM") || w[0].is_word("LRECL")) && w[1].is_sym("=");
                if st.toks.get(2..).is_some_and(|t| t.windows(2).any(option)) {
                    let message = format!("{}: FILENAME's RECFM and LRECL are ignored; records are read as INFILE gives them", st.loc);
                    warn(warnings, WarningKind::SkippedStatement, message);
                }
                let option = |w: &[Tok]| (w[0].is_word("ENCODING") || w[0].is_word("TERMSTR")) && w[1].is_sym("=");
                if st.toks.get(2..).is_some_and(|t| t.windows(2).any(option)) {
                    let message = format!(
                        "{}: FILENAME's ENCODING and TERMSTR are ignored; the data is read as UTF-8 if it is valid UTF-8, and as Windows-1252 if not, \
                         and records end at LF or CRLF, or at CR in a file with no LF",
                        st.loc
                    );
                    warn(warnings, WarningKind::SkippedStatement, message);
                }
                // `FILENAME f ('a.dat' 'b.dat')`: an INFILE naming `f`
                // reads both files, one after the other.
                // A later FILENAME for `f` replaces the list. A device type,
                // `FILENAME f DISK ('a.dat' 'b.dat')`, may come before it.
                // `FILENAME f LIST` only shows it.
                if let (Some(Tok::Word(fileref)), false) = (st.toks.get(1), st.toks.get(2).is_some_and(|x| x.is_word("LIST"))) {
                    let open = if matches!(st.toks.get(2), Some(Tok::Word(_))) { 3 } else { 2 };
                    // A member may be a fileref too, `('a.dat' b)`, and
                    // one that names a list counts for its files.
                    let files = list_members(&st.toks[(open + 1).min(st.toks.len())..], &layout.concatenated);
                    // The list may also be one quoted string:
                    // `FILENAME f '("a.dat" "b.dat")'`.
                    // A wildcard, `FILENAME f 'dir/*.dat'` or `('dir/*.dat')`,
                    // names every file that matches; not in a URL's `?`.
                    let disk = open == 2 || st.toks[2].is_word("DISK");
                    let names = if st.toks.get(open).is_some_and(|x| x.is_sym("(")) { &st.toks[open + 1..] } else { st.toks.get(open..open + 1).unwrap_or(&[]) };
                    let wild = disk && names.iter().take_while(|x| !x.is_sym(")")).any(|x| matches!(x, Tok::Str(s) if wildcard(s)));
                    let quoted = matches!(st.toks.get(open), Some(Tok::Str(s)) if quoted_list(s).0 > 1);
                    if (st.toks.get(open).is_some_and(|x| x.is_sym("(")) && files > 1) || quoted || wild {
                        layout.concatenated.insert(fileref.to_ascii_uppercase());
                    } else {
                        layout.concatenated.remove(&fileref.to_ascii_uppercase());
                    }
                }
                continue;
            }
            // Options that choose which records are read would apply to
            // the INFILE: every record is read.
            "OPTIONS" => {
                let option = |w: &[Tok]| (w[0].is_word("OBS") || w[0].is_word("FIRSTOBS")) && w[1].is_sym("=");
                if st.toks.windows(2).any(option) {
                    let message = format!("{}: OPTIONS' OBS and FIRSTOBS are ignored; every record is read", st.loc);
                    warn(warnings, WarningKind::SkippedStatement, message);
                }
                // The record length of an INFILE that gives none: warned
                // about once every INFILE is read.
                if options_lrecl.is_none() && st.toks.windows(2).any(|w| w[0].is_word("LRECL") && w[1].is_sym("=")) {
                    options_lrecl = Some(st.loc);
                }
                continue;
            }
            "LIBNAME" | "TITLE" => continue,
            // A number's LENGTH sets only how many bytes SAS stores it in.
            // A string's (`LENGTH s $ 5`) can cut what INPUT reads, so it
            // is skipped with a warning below.
            "LENGTH" if !st.toks.iter().any(|t| t.is_sym("$")) => {
                if in_data {
                    let from = lengths.len();
                    length_names(st, &layout, &mut lengths);
                    number_lengths(st, &step_read, &mut step_numbers);
                    for n in &lengths[from..] {
                        let lower = n.1.to_ascii_lowercase();
                        label_only.remove(&lower);
                        length_seen.insert(lower);
                    }
                    length_bytes(st, &mut sizes);
                    // Only the names written get the length, so a value
                    // of a name inside a list that SAS would store less
                    // precisely is not warned about.
                    // `--` lexes as two `-`; only names are shown, as
                    // they are short.
                    let t = &st.toks;
                    let list = (1..t.len()).find_map(|i| {
                        let Tok::Word(a) = &t[i - 1] else { return None };
                        if !t[i].is_sym("-") {
                            return None;
                        }
                        let (sep, j) = if t.get(i + 1).is_some_and(|x| x.is_sym("-")) { ("--", i + 2) } else { ("-", i + 1) };
                        match t.get(j) {
                            Some(Tok::Word(b)) => Some(format!("{a}{sep}{b}")),
                            _ => None,
                        }
                    });
                    if let Some(list) = list {
                        let message = format!(
                            "{}: LENGTH {list}: the names inside the list are not given its length, so values SAS would store less precisely are not warned about",
                            st.loc
                        );
                        warn(warnings, WarningKind::SkippedStatement, message);
                    }
                }
                continue;
            }
            "RUN" | "QUIT" => {
                // The step's statements are read all the same.
                if st.toks.get(1).is_some_and(|t| t.is_word("CANCEL")) {
                    warn(warnings, WarningKind::SkippedStatement, format!("{}: RUN CANCEL is read as RUN; the step is not cancelled", st.loc));
                }
                in_format = false;
                in_other_proc = false;
                continue;
            }
            "PROC" => {
                in_format = st.toks.get(1).is_some_and(|t| t.is_word("FORMAT"));
                in_other_proc = !in_format;
                if in_format {
                    let at = st.toks.windows(3).position(|w| (w[0].is_word("LIBRARY") || w[0].is_word("LIB")) && w[1].is_sym("="));
                    // A libref alone is its catalog FORMATS: `work` is
                    // `WORK.FORMATS`, and `work.other` another catalog.
                    // Each piece asks for its room first: a name of
                    // megabytes that did not fit aborted.
                    let mut named = String::new();
                    match at.map(|i| &st.toks[i + 2..]) {
                        Some([l @ Tok::Word(_), dot @ Tok::Missing(SYSTEM), c @ Tok::Word(_), ..]) => {
                            for t in [l, dot, c] {
                                push_name(&mut named, t, true)?;
                            }
                        }
                        // `work.a` lexes as `work` and the missing value `.a` (`work._` as `._`).
                        Some([l @ Tok::Word(_), m @ Tok::Missing(c), ..]) if *c != SYSTEM => {
                            push_name(&mut named, l, true)?;
                            push_name(&mut named, m, true)?;
                            named.make_ascii_uppercase();
                        }
                        Some([l @ Tok::Word(_), ..]) => {
                            push_name(&mut named, l, true)?;
                            named.try_reserve(".FORMATS".len()).map_err(|_| Error::invalid(NO_ROOM))?;
                            named.push_str(".FORMATS");
                        }
                        Some([other, ..]) => push_name(&mut named, other, false)?,
                        _ => named.push_str("WORK.FORMATS"),
                    }
                    // Moved, not copied, into its `Rc`.
                    let named = Rc::new(named);
                    // One copy per library, so VALUE compares pointers
                    // rather than names that may be megabytes long.
                    library = match all_libraries.get(&named) {
                        Some(l) => Rc::clone(l),
                        None => {
                            all_libraries.insert(Rc::clone(&named));
                            named
                        }
                    };
                }
                // A data set's formats are not read, so the variables
                // given them have no value labels.
                if in_format && st.toks.windows(2).any(|w| w[0].is_word("CNTLIN") && w[1].is_sym("=")) {
                    let message = format!("{}: PROC FORMAT's CNTLIN= is ignored; the formats it defines give no value labels", st.loc);
                    warn(warnings, WarningKind::SkippedStatement, message);
                }
                in_data = false;
                step_input = false;
                if !in_format {
                    warn(warnings, WarningKind::SkippedStatement, format!("skipped {}", st.show()));
                }
                continue;
            }
            "DATA" => {
                // A second step's columns and IF statements join the
                // first's, where SAS would make a second data set.
                if saw_input {
                    warn(
                        warnings,
                        WarningKind::SkippedStatement,
                        format!("{}: a DATA step after an INPUT is read as part of the steps before it, as one data set", st.loc),
                    );
                }
                // Data set options, such as `DATA x(KEEP=A);`, would
                // change the columns; they are not read.
                if st.toks.iter().any(|t| t.is_sym("(")) {
                    warn(warnings, WarningKind::SkippedStatement, format!("{}: the data set options of DATA are ignored", st.loc));
                }
                in_format = false;
                in_other_proc = false;
                in_data = true;
                saw_data = true;
                // A string's LENGTH in another step sets no length here.
                // A new set: `clear` keeps the capacity, and emptying it
                // took time of the most names any step had given, for
                // every DATA statement after it.
                text_lengths = HashSet::new();
                text_length_lists = false;
                step_numbers = HashMap::new();
                step_read = HashSet::new();
                step_input = false;
                continue;
            }
            "VALUE" if in_format => {
                // SAS keeps each library's format and FMTSEARCH chooses;
                // here the last VALUE of a name replaces the others.
                if let Some(Tok::Word(name)) = st.toks.iter().skip(1).find(|t| !t.is_sym("$")) {
                    let dollar = if st.toks.get(1).is_some_and(|t| t.is_sym("$")) { "$" } else { "" };
                    let name = format!("{dollar}{}", name.to_ascii_lowercase());
                    if libraries.get(&name).is_some_and(|l| !Rc::ptr_eq(l, &library)) {
                        // The libraries cut, as one may be megabytes long.
                        let cut = |l: &str| {
                            let mut c = l.chars();
                            let head: String = c.by_ref().take(40).collect();
                            if c.next().is_some() { head + "..." } else { head }
                        };
                        let message = format!(
                            "{}: VALUE {name} is defined in LIBRARY={} after LIBRARY={}; the last definition is used, whatever FMTSEARCH says",
                            st.loc,
                            cut(&library),
                            cut(&libraries[&name])
                        );
                        warn(warnings, WarningKind::SkippedStatement, message);
                    }
                    libraries.insert(name, Rc::clone(&library));
                }
                parse_value(st, st.src(texts), &mut layout, warnings)?;
                continue;
            }
            _ => {}
        }
        // A commented FORMAT read for its decimal formats stays a comment
        // if none of them is the setup's, or if it names a variable not
        // yet defined: prose such as `X yn8.2 was added in SAS 9.4`. One
        // that also gives `yn.` is read as before unless it gives a format
        // with decimals too: then a name not yet defined keeps it a
        // comment as well, whether or not a VALUE defines the format yet.
        if head == "FORMAT" && st.comment.is_some() {
            let value = value_pair(st);
            let (mut setup, mut decimal, mut unknown) = (false, false, false);
            format_pairs(st, |n, f| {
                setup |= user_decimal(&layout.formats, &f);
                decimal |= matches!(f, Pair::Decimal(_) | Pair::Other(true));
                let list = ["_ALL_", "_NUMERIC_", "_CHARACTER_"].iter().any(|l| n.eq_ignore_ascii_case(l));
                unknown |= !list && layout.find(n).is_none();
            })?;
            let prose = if value { decimal && unknown } else { !setup || unknown };
            if prose {
                continue;
            }
        }
        let outside = saw_data && !in_format && !in_other_proc && matches!(head.as_str(), "LABEL" | "FORMAT");
        if !in_data && !outside {
            warn(warnings, WarningKind::SkippedStatement, format!("skipped {}", st.show()));
            continue;
        }
        match head.as_str() {
            // The lines after it are data, not statements.
            "DATALINES" | "DATALINES4" | "CARDS" | "CARDS4" | "LINES" | "LINES4" if in_data => {
                return Err(st.error(&format!("{head}: the setup holds inline data, which is not read; the reader reads a data file through its setup")));
            }
            "INFILE" => parse_infile(st, &mut layout, saw_input, warnings)?,
            "INPUT" => {
                if step_input && !held {
                    warn_unheld(st, warnings);
                }
                held = st.toks.last().is_some_and(|t| t.is_sym("@"));
                parse_input(st, &st.toks[1..], &mut layout, &mut duplicates, &mut seen)?;
                number_as_text(&st.toks[1..], &layout, &step_numbers, &mut step_read)?;
                saw_input = true;
                step_input = true;
            }
            "ELSE" if was_after_delete && st.toks.get(1).is_some_and(|t| t.is_word("INPUT")) => {
                if step_input && !held {
                    warn_unheld(st, warnings);
                }
                held = st.toks.last().is_some_and(|t| t.is_sym("@"));
                parse_input(st, &st.toks[2..], &mut layout, &mut duplicates, &mut seen)?;
                number_as_text(&st.toks[2..], &layout, &step_numbers, &mut step_read)?;
                step_input = true;
            }
            // Read once every INPUT is: telling a label with stray quotes
            // from labels without `=` takes the variables' names.
            "LABEL" => {
                // In the step, LABEL makes a column of a name not yet
                // defined, as LENGTH and FORMAT do, so `_NUMERIC_` and
                // the like in a FORMAT after it take it in. Its names are
                // read as if `name 'text'` pairs named variables, which
                // INPUT has yet to define: a word read so that INPUT
                // never defines is stray-quote text, and adds nothing.
                // An error is reported where the labels are read.
                if in_data {
                    let mut found = Vec::new();
                    let _ = parse_label(st, st.src(texts), &layout, true, &mut found);
                    for (_, name, _) in found {
                        let lower = name.to_ascii_lowercase();
                        if layout.find(&name).is_none() && length_seen.insert(lower.clone()) {
                            lengths.push((st.loc, name, layout.vars.len(), "LABEL"));
                            label_only.insert(lower);
                        }
                    }
                }
                label_statements.push(st);
            }
            // A string's LENGTH is skipped, but the bytes it gives
            // numbers count.
            "LENGTH" => {
                // The names it declares: not `LENGTH`, nor `DEFAULT=`.
                text_length_lists |= st.toks.iter().any(|t| t.is_sym("-") || t.is_sym("--"));
                number_lengths(st, &step_read, &mut step_numbers);
                for (i, t) in st.toks.iter().enumerate().skip(1) {
                    if let Tok::Word(w) = t {
                        if !st.toks.get(i + 1).is_some_and(|x| x.is_sym("=")) {
                            text_lengths.insert(w.to_ascii_lowercase());
                        }
                    }
                }
                length_bytes(st, &mut sizes);
                warn(warnings, WarningKind::SkippedStatement, format!("skipped {}", st.show()));
            }
            "FORMAT" => {
                let from = formats.len();
                let text = parse_format(st, (layout.vars.len(), lengths.len()), &layout.formats, &mut formats)?;
                // In the step, FORMAT makes a column of a name not yet
                // defined, as LENGTH does.
                if in_data {
                    for ((loc, name, ..), &is_text) in formats[from..].iter().zip(&text) {
                        let list = ["_ALL_", "_NUMERIC_", "_CHARACTER_"].iter().any(|l| name.eq_ignore_ascii_case(l));
                        let lower = name.to_ascii_lowercase();
                        if list || layout.find(name).is_some() {
                            continue;
                        }
                        let first = length_seen.insert(lower.clone());
                        if first {
                            lengths.push((*loc, name.clone(), layout.vars.len(), "FORMAT"));
                        }
                        // A LABEL before it sets no length: this FORMAT does.
                        if first || label_only.remove(&lower) {
                            // A character format that first defines a
                            // string sets its length in SAS: `$CHAR1.` makes
                            // `S` one byte, though INPUT reads two columns.
                            if is_text && !text_lengths.contains(&lower) && !text_length_lists {
                                let message = format!(
                                    "{loc}: FORMAT gives {name} a character format before INPUT or LENGTH defines it; SAS takes {name}'s length \
                                     from the format, which can cut its values, but here {name} is read from all its INPUT columns"
                                );
                                warn(warnings, WarningKind::SkippedStatement, message);
                            }
                        }
                    }
                }
            }
            "IF" if saw_input => match parse_if(st, &mut layout, warnings)? {
                IfKind::Delete => after_delete = true,
                IfKind::Assign | IfKind::Skipped => {}
            },
            _ if saw_input && st.toks.len() > 2 && matches!(st.toks[0], Tok::Word(_)) && st.toks[1].is_sym("=") => {
                parse_assign_input(st, &mut layout, warnings)?;
            }
            _ => warn(warnings, WarningKind::SkippedStatement, format!("skipped {}", st.show())),
        }
    }
    if layout.vars.is_empty() {
        return Err(Error::invalid("the setup file has no INPUT statement"));
    }
    for name in duplicates {
        warn(
            warnings,
            WarningKind::DuplicateName,
            format!("INPUT reads {name} more than once; it keeps its first position and the values of its last columns"),
        );
    }
    // SAS sets these in every step and never writes them to the data set.
    for v in layout.vars.iter().filter(|v| v.name.eq_ignore_ascii_case("_N_") || v.name.eq_ignore_ascii_case("_ERROR_")) {
        let message = format!("{} is an automatic variable, which SAS would not write to the data set; it is a column here", v.name);
        warn(warnings, WarningKind::SkippedStatement, message);
    }
    overlaps(&layout, warnings);
    if let (Some(loc), None) = (options_lrecl, layout.lrecl) {
        let message = format!("{loc}: OPTIONS' LRECL is ignored; with no LRECL on INFILE, every byte of a record is read");
        warn(warnings, WarningKind::SkippedStatement, message);
    }
    // Names INPUT never defines that a LENGTH, FORMAT or LABEL warned
    // about, in lower case: each is warned about once.
    let mut warned: HashSet<String> = HashSet::new();
    length_order(&layout, &lengths, &mut warned, warnings);
    // The last LENGTH to name a number decides; DEFAULT= gives the rest.
    let default = sizes.iter().rev().find(|s| s.0.is_none()).map(|s| s.1);
    let named: HashMap<&str, usize> = sizes.iter().filter_map(|(n, b)| n.as_deref().map(|n| (n, *b))).collect();
    for v in layout.vars.iter_mut().filter(|v| !v.is_str) {
        let b = named.get(v.name.to_ascii_lowercase().as_str()).copied().or(default).unwrap_or(8);
        // SAS stores numbers in 3 to 8 bytes outside the mainframe.
        v.bytes = if (3..8).contains(&b) { b as u8 } else { 8 };
    }
    // Records are cut at LRECL, so columns past it are always blank.
    if let Some(l) = layout.lrecl {
        let past = layout.vars.iter().filter_map(|v| v.cols.map(|(_, e)| e)).max().filter(|&e| e > l);
        if let Some(e) = past {
            warn(warnings, WarningKind::ShortRecords, format!("INPUT reads to column {e}, past LRECL={l}: columns past {l} are read as blank"));
        }
    }
    for st in label_statements {
        parse_label(st, st.src(texts), &layout, false, &mut labels)?;
    }
    for (loc, name, text) in labels {
        match layout.find(&name) {
            // A blank label takes the label away, as in SAS.
            Some(k) => layout.vars[k].label = if text.bytes().all(|b| b == b' ') { String::new() } else { text },
            None if !warned.insert(name.to_ascii_lowercase()) => {}
            None => warn(warnings, WarningKind::UnknownName, format!("{loc}: LABEL names {name}, which INPUT does not define")),
        }
    }
    // The last FORMAT to name a variable decides its labels, as in SAS.
    // Read from the last, a variable takes the first it meets, and each
    // list's variables are walked once: walking them for every
    // `FORMAT _ALL_;` took time quadratic in the setup's size.
    let mut decided = vec![false; layout.vars.len()];
    // Whether `_ALL_`, `_NUMERIC_` and `_CHARACTER_` were met.
    let mut lists = [false; 3];
    let mut unknown = Vec::new();
    // Per variable a LENGTH named before INPUT defined it, the first such
    // place in `lengths`.
    let mut length_at: HashMap<usize, usize> = HashMap::new();
    for (i, (_, name, _, _)) in lengths.iter().enumerate() {
        if let Some(k) = layout.find(name) {
            length_at.entry(k).or_insert(i);
        }
    }
    // Per variable a FORMAT named, the first such pair: that defines it
    // for the lists after it.
    let mut format_at: HashMap<usize, usize> = HashMap::new();
    for (i, (_, name, ..)) in formats.iter().enumerate() {
        if let Some(k) = layout.find(name) {
            format_at.entry(k).or_insert(i);
        }
    }
    for (at, (loc, name, mut fmt, (defined, named), decimal)) in formats.into_iter().enumerate().rev() {
        // A format's name cannot end in a digit, so `yn8.` is `yn` with a
        // width of 8, unless the setup defines `yn8` itself.
        if let Some(f) = fmt.as_mut().filter(|f| !layout.formats.contains_key(f.as_str())) {
            f.truncate(f.trim_end_matches(|c: char| c.is_ascii_digit()).len());
        }
        // One with decimals that no VALUE defines is a SAS format, such as
        // `COMMA8.2`, which gives no format.
        if decimal && fmt.as_ref().is_some_and(|f| !layout.formats.contains_key(f.as_str())) {
            fmt = None;
        }
        // SAS's lists of every variable, or every numeric or string one:
        // `FORMAT _ALL_;` takes every variable's labels away.
        let list = ["_ALL_", "_NUMERIC_", "_CHARACTER_"].iter().position(|l| name.eq_ignore_ascii_case(l));
        if let Some(which) = list {
            if lists[0] || lists[which] {
                continue;
            }
            lists[which] = true;
            for (k, (v, d)) in layout.vars.iter_mut().zip(&mut decided).enumerate() {
                let before = k < defined || length_at.get(&k).is_some_and(|&i| i < named) || format_at.get(&k).is_some_and(|&i| i < at);
                if before && !*d && (which == 0 || v.is_str == (which == 2)) {
                    (v.format, *d) = (fmt.clone(), true);
                }
            }
            continue;
        }
        match layout.find(&name) {
            Some(k) if decided[k] => {}
            Some(k) => (layout.vars[k].format, decided[k]) = (fmt, true),
            // A name that loses a format it never had loses nothing; one
            // already warned about is not warned about again.
            None if fmt.is_none() || !warned.insert(name.to_ascii_lowercase()) => {}
            None => unknown.push(format!("{loc}: FORMAT names {name}, which INPUT does not define")),
        }
    }
    for message in unknown.into_iter().rev() {
        warn(warnings, WarningKind::UnknownName, message);
    }
    nul_in_labels(&layout, warnings);
    admit_commented(&mut layout)?;
    Ok(layout)
}

/// Warn about the variables a `LENGTH`, `FORMAT` or `LABEL` names before
/// `INPUT` defines them: one `INPUT` never defines is a column of `.` in SAS, missing here; and
/// SAS orders the columns as they are first named, here as `INPUT`
/// defines them.
fn length_order(layout: &Layout, lengths: &[Named], warned: &mut HashSet<String>, warnings: &mut Vec<FixedWidthWarning>) {
    let mut placed = vec![false; layout.vars.len()];
    let mut sas: Vec<usize> = Vec::new();
    let mut next = 0;
    // Each name is warned about once. LABEL's are warned about where the
    // labels are read, which knows the words that are not names.
    for (loc, name, defined, what) in lengths {
        let Some(k) = layout.find(name) else {
            if *what != "LABEL" && warned.insert(name.to_ascii_lowercase()) {
                let message = format!("{loc}: {what} names {name}, which INPUT does not define; SAS would make it a column of missing values");
                warn(warnings, WarningKind::UnknownName, message);
            }
            continue;
        };
        while next < *defined {
            if !placed[next] {
                placed[next] = true;
                sas.push(next);
            }
            next += 1;
        }
        if !placed[k] {
            placed[k] = true;
            sas.push(k);
        }
    }
    // Only the variables LENGTH named can be out of place.
    if sas.iter().enumerate().any(|(i, &k)| i != k) {
        let message = "LENGTH, FORMAT or LABEL names variables before INPUT defines them, in another order: SAS orders the columns as they are first named; \
                       here they are in the order INPUT defines them"
            .to_string();
        warn(warnings, WarningKind::SkippedStatement, message);
    }
}

/// Warn about a double-quoted string that holds `%name` or `&name`: SAS
/// resolves a macro call or variable there, where it is read as written.
fn macro_in_quotes(st: &Statement, src: &str, warnings: &mut Vec<FixedWidthWarning>) {
    let name = |c: Option<&u8>| c.is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_');
    for (tok, span) in st.toks.iter().zip(&st.spans) {
        let Tok::Str(s) = tok else { continue };
        if src.as_bytes().get(span.start) != Some(&b'"') {
            continue;
        }
        let b = s.as_bytes();
        if let Some(at) = (0..b.len()).find(|&i| matches!(b[i], b'%' | b'&') && name(b.get(i + 1))) {
            let end = (at + 1..b.len()).find(|&i| !(b[i].is_ascii_alphanumeric() || b[i] == b'_')).unwrap_or(b.len()).min(at + 33);
            let message = format!(
                "{}: the double-quoted text holds {}, which SAS would resolve as a macro reference; it is read as written",
                st.loc,
                &s[at..end]
            );
            warn(warnings, WarningKind::SkippedStatement, message);
            return;
        }
    }
}

/// Warn when a text an IF compares or assigns ends in a tab or other
/// white space that is not a blank. The reader drops it, as it drops a
/// field's, so `S = 'A<tab>'` holds for the field `A `; SAS keeps it.
/// A text the string's length cuts to end in one warns in `fit_text`.
fn white_in_text(st: &Statement, warnings: &mut Vec<FixedWidthWarning>) {
    let ends_white = |s: &str| s.as_bytes().iter().rev().take_while(|c| c.is_ascii_whitespace()).any(|&c| c != b' ');
    if st.toks.iter().any(|t| matches!(t, Tok::Str(s) if ends_white(s))) {
        let message = format!(
            "{}: IF drops a quoted text's trailing tab or other white space that is not a blank, as it drops a field's; SAS keeps it",
            st.loc
        );
        warn(warnings, WarningKind::SkippedStatement, message);
    }
}

/// Warn that `INPUT` reads the record of an `INPUT` before it that did
/// not hold it with `@`, where SAS would read the next record.
fn warn_unheld(st: &Statement, warnings: &mut Vec<FixedWidthWarning>) {
    let message = format!("{}: this INPUT reads the same record as the one before, which has no trailing @; SAS would read the next record", st.loc);
    warn(warnings, WarningKind::SkippedStatement, message);
}

/// Warn about each label that holds a NUL byte: R's strings end there,
/// so the label would come out cut short without a word.
fn nul_in_labels(layout: &Layout, warnings: &mut Vec<FixedWidthWarning>) {
    let nul = |t: &str| t.contains('\0');
    for v in layout.vars.iter().filter(|v| nul(&v.label)) {
        warn(warnings, WarningKind::NulInString, format!("LABEL {}: its label holds a NUL byte, where R's strings end", v.name));
    }
    // Only the formats a variable uses.
    let used: HashSet<&str> = layout.vars.iter().filter_map(|v| v.format.as_deref()).collect();
    let mut formats: Vec<&(String, Vec<ValueLabel>)> =
        layout.formats.iter().filter(|(k, _)| used.contains(k.as_str())).map(|(_, f)| f).collect();
    formats.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, labels) in formats {
        for l in labels.iter().filter(|l| nul(&l.text)) {
            let code = if l.missing == 0 { number_text(l.value) } else { missing::name(l.missing).unwrap_or_default() };
            warn(warnings, WarningKind::NulInString, format!("VALUE {name}: the label of {code} holds a NUL byte, where R's strings end"));
        }
    }
}

/// Warn about each pair of variables whose last `INPUT` columns overlap
/// with neither inside the other, such as 1-4 and 4-7: a range
/// that runs into its neighbour's is likely a typo. One range inside
/// another is left alone, as setups do it on purpose: a record type read
/// before the variable at its column, or a recode laid over its parts. A
/// warning changes nothing read.
fn overlaps(layout: &Layout, warnings: &mut Vec<FixedWidthWarning>) {
    let mut spans: Vec<(usize, usize, &str)> =
        layout.vars.iter().filter_map(|v| v.cols.map(|(a, b)| (a, b, v.name.as_str()))).collect();
    spans.sort_by_key(|&(a, b, _)| (a, b));
    let ends = MaxTree::new(spans.iter().map(|s| s.1).collect());
    let mut shown = 0;
    for (i, &(a1, b1, n1)) in spans.iter().enumerate() {
        // Sorted by start, the spans that start after this one and by its
        // end are `lo..hi`; those of them that end after it straddle it.
        let lo = i + 1 + spans[i + 1..].partition_point(|s| s.0 <= a1);
        let hi = spans.partition_point(|s| s.0 <= b1);
        let mut from = lo;
        while let Some(j) = ends.first_above(from, hi, b1) {
            let (a2, b2, n2) = spans[j];
            if shown == MAX_OVERLAP_WARNINGS {
                warn(
                    warnings,
                    WarningKind::OverlappingColumns,
                    format!("INPUT reads more pairs of variables from overlapping columns; only the first {MAX_OVERLAP_WARNINGS} are listed"),
                );
                return;
            }
            warn(
                warnings,
                WarningKind::OverlappingColumns,
                format!("INPUT reads {n1} from {} and {n2} from {}; they share {}", cols(a1, b1), cols(a2, b2), cols(a2, b1)),
            );
            shown += 1;
            from = j + 1;
        }
    }
}

/// The largest of a list of numbers over any range of it, found in time
/// logarithmic in its length: a segment tree.
struct MaxTree {
    /// Leaves from `size`; each node above holds the larger of its two.
    tree: Vec<usize>,
    size: usize,
}

impl MaxTree {
    fn new(values: Vec<usize>) -> Self {
        let size = values.len().next_power_of_two();
        let mut tree = vec![0; 2 * size];
        tree[size..size + values.len()].copy_from_slice(&values);
        for i in (1..size).rev() {
            tree[i] = tree[2 * i].max(tree[2 * i + 1]);
        }
        MaxTree { tree, size }
    }

    /// The first index in `lo..hi` whose value is above `x`.
    fn first_above(&self, lo: usize, hi: usize, x: usize) -> Option<usize> {
        self.search(1, 0, self.size, lo, hi, x)
    }

    fn search(&self, node: usize, a: usize, b: usize, lo: usize, hi: usize, x: usize) -> Option<usize> {
        if b <= lo || hi <= a || self.tree[node] <= x {
            return None;
        }
        if b - a == 1 {
            return Some(a);
        }
        let mid = (a + b) / 2;
        self.search(2 * node, a, mid, lo, hi, x).or_else(|| self.search(2 * node + 1, mid, b, lo, hi, x))
    }
}

/// Columns `a`-`b` as warnings name them.
fn cols(a: usize, b: usize) -> String {
    if a == b { format!("column {a}") } else { format!("columns {a}-{b}") }
}

// ---------------------------------------------------------------------
// Commented-out recodes (`commented_recodes`)

/// Read the recodes of a comment in the DATA step after its `INPUT`. A
/// comment supplies them only if every piece of it is a missing rule
/// ([`missing_rule`]); one that also holds anything else (prose, `DO`,
/// `ELSE`, a starred line, other SAS) stays a comment, with a warning if
/// it held a rule. Each rule is read as the live reader reads it
/// ([`commented_rule`]) or skipped with a warning saying why.
fn commented_unit(unit: &Unit, src: &str, layout: &mut Layout) {
    let is_rule = |p: &Option<Statement>| p.as_ref().is_some_and(missing_rule);
    let rules = unit.pieces.iter().filter(|p| is_rule(p)).count();
    if rules == 0 {
        return;
    }
    if let Some(other) = unit.pieces.iter().find(|p| !is_rule(p)) {
        let other = match other {
            Some(st) => format!("`{}`", st.code()),
            None => "text that is not SAS".to_string(),
        };
        let n = if rules == 1 { "1 commented missing-value rule".to_string() } else { format!("{rules} commented missing-value rules") };
        let message = format!("{}: skipped {n}: their comment also holds {other}", unit.loc);
        warn(&mut layout.comment_warnings, WarningKind::SkippedStatement, message);
        return;
    }
    for st in unit.pieces.iter().flatten() {
        match commented_rule(st, layout) {
            Ok(a) => {
                // A text it compares warns as the live rule's does.
                macro_in_quotes(st, src, &mut layout.comment_warnings);
                white_in_text(st, &mut layout.comment_warnings);
                layout.assigns.push(a);
            }
            Err(why) => {
                let message = format!("skipped commented {} ({why})", st.show());
                warn(&mut layout.comment_warnings, WarningKind::SkippedStatement, message);
            }
        }
    }
}

/// Whether a commented statement is a missing rule: `IF cond THEN name =`
/// `.`, `.A` to `.Z`, `._` or a blank string, where `cond` starts as SAS
/// does (opening parentheses, a name, then a comparison or `IN`), so that
/// prose such as `If A was refused then A = .` is not one.
fn missing_rule(st: &Statement) -> bool {
    let t = &st.toks;
    if !t[0].is_word("IF") {
        return false;
    }
    let Some(then) = rule_then(t) else { return false };
    let missing = match &t[then + 1..] {
        [Tok::Word(_), eq, Tok::Missing(_)] => eq.is_sym("="),
        [Tok::Word(_), eq, Tok::Str(s)] => eq.is_sym("=") && s.trim_ascii().is_empty(),
        _ => false,
    };
    let mut i = 1;
    while t[i].is_sym("(") {
        i += 1;
    }
    missing
        && i + 1 < then
        && matches!(t[i], Tok::Word(_))
        && match &t[i + 1] {
            Tok::Sym(s) => matches!(s.as_str(), "=" | "^=" | "~=" | "<" | "<=" | ">" | ">=" | "=<" | "=>"),
            Tok::Word(w) => matches!(w.to_ascii_uppercase().as_str(), "EQ" | "NE" | "LT" | "LE" | "GT" | "GE" | "IN"),
            _ => false,
        }
}

/// Where a missing rule's THEN is: fourth from the end, before
/// `name = value`, as a variable may be named THEN.
fn rule_then(t: &[Tok]) -> Option<usize> {
    t.len().checked_sub(4).filter(|&i| t[i].is_word("THEN"))
}

/// A missing rule as the live reader runs it: a recode when it has the
/// recode form (an `OR` of `v = number` on the numeric `v` it sets), and
/// otherwise an `IF cond THEN v = missing` that runs under every
/// `recodes` mode but `"none"`; or why it is not read. Unlike
/// [`parse_if`], it never fails.
fn commented_rule(st: &Statement, layout: &Layout) -> std::result::Result<Assign, String> {
    let t = &st.toks;
    let then = rule_then(t).unwrap();
    let (Tok::Word(name), value) = (&t[then + 1], &t[then + 3]) else { unreachable!() };
    let Some(target) = layout.find(name) else {
        return Err(format!("it sets {name}, which INPUT does not define"));
    };
    let var = &layout.vars[target];
    let value = match value {
        Tok::Missing(_) if var.is_str => return Err(format!("it sets the string {} to a missing number", var.name)),
        Tok::Missing(c) => Const::Missing(*c),
        _ if var.is_str => Const::Str(Vec::new()),
        _ => return Err(format!("it sets the number {} to text", var.name)),
    };
    let mut p = CondParser::new(&t[1..then], layout);
    match p.or() {
        Ok(cond) if p.i == p.t.len() => Ok(Assign { loc: st.loc, target, cond, value, comment: Some(st.show()) }),
        _ => Err(match p.unknown {
            Some(n) => format!("it tests {n}, which INPUT does not define"),
            None => "the reader does not run its condition".to_string(),
        }),
    }
}

/// Settle the commented recodes after the setup is parsed. The live
/// statements are checked first, and fail as without them. A code a live
/// recode of the same variable names is dropped from a commented recode,
/// which goes if no code is left; codes an earlier commented one names go
/// in [`narrow_commented`], once `recodes = "tagged"` has kept the
/// commented recodes whose letters suffice. Then
/// each is kept only if the data-step order is still one the reader runs
/// with it, and skipped with a warning otherwise: a commented recode never
/// makes a setup fail.
fn admit_commented(layout: &mut Layout) -> Result<()> {
    let mut keep: Vec<bool> = layout.assigns.iter().map(|a| a.comment.is_none()).collect();
    check_order(layout, &keep)?;
    if keep.iter().all(|&k| k) {
        return Ok(());
    }
    let mut named: Vec<HashSet<u64>> = vec![HashSet::new(); layout.vars.len()];
    for a in layout.assigns.iter().filter(|a| a.comment.is_none()) {
        let mut codes = Vec::new();
        if matches!(a.value, Const::Missing(_)) && a.cond.recode_codes(a.target, &mut codes) {
            named[a.target].extend(codes.iter().map(|&x| code_key(x)));
        }
    }
    let mut order = OrderCheck::new(layout);
    for i in 0..keep.len() {
        let a = &mut layout.assigns[i];
        if a.comment.is_none() {
            order.pass(a);
            continue;
        }
        if !narrow(a, &named) {
            continue;
        }
        let a = &layout.assigns[i];
        if order.admits(layout, i, a) {
            keep[i] = true;
            order.pass(a);
        } else {
            let message = format!(
                "skipped commented {} (with it, the data-step order is one the reader does not run)",
                layout.assigns[i].comment.as_deref().unwrap()
            );
            warn(&mut layout.comment_warnings, WarningKind::SkippedStatement, message);
        }
    }
    layout.retain_assigns(&keep);
    Ok(())
}

/// Drop from the recode `a` the codes `named` holds for its variable:
/// false if none is left. A statement that is not a recode is left as it
/// is.
fn narrow(a: &mut Assign, named: &[HashSet<u64>]) -> bool {
    let mut codes = Vec::new();
    // `recode_codes` may fill `codes` part way before saying it is not one.
    if !(matches!(a.value, Const::Missing(_)) && a.cond.recode_codes(a.target, &mut codes)) {
        return true;
    }
    let fresh: Vec<f64> = codes.iter().copied().filter(|&x| !named[a.target].contains(&code_key(x))).collect();
    if fresh.len() < codes.len() && !fresh.is_empty() {
        a.cond = Cond::or(fresh.iter().map(|&x| Cond::Cmp { var: a.target, op: Op::Eq, value: Const::Num(x) }).collect());
    }
    !fresh.is_empty()
}

/// A live statement that sets a variable to a number may set it to a code
/// an earlier commented recode named: a later commented recode of that
/// code changes it again, so the code is no longer the earlier one's.
fn unname(a: &Assign, named: &mut [HashSet<u64>]) {
    if let Const::Num(x) = a.value {
        named[a.target].remove(&code_key(x));
    }
}

/// Drop from each commented recode the codes an earlier one names, and
/// the recode if none is left: the earlier one sets them first, unless a
/// live statement in between sets the variable to one again. Done once
/// the commented recodes are settled, so that one skipped for want of
/// letters claims none.
fn narrow_commented(layout: &mut Layout) {
    let mut named: Vec<HashSet<u64>> = vec![HashSet::new(); layout.vars.len()];
    let mut keep = vec![true; layout.assigns.len()];
    for (i, a) in layout.assigns.iter_mut().enumerate() {
        if a.comment.is_none() {
            unname(a, &mut named);
            continue;
        }
        keep[i] = narrow(a, &named);
        let mut codes = Vec::new();
        if keep[i] && matches!(a.value, Const::Missing(_)) && a.cond.recode_codes(a.target, &mut codes) {
            named[a.target].extend(codes.iter().map(|&x| code_key(x)));
        }
    }
    if keep.iter().any(|&k| !k) {
        layout.retain_assigns(&keep);
    }
}

/// `VALUE name key = 'text' ...`. `src` is the text of the statement's
/// file.
fn parse_value(st: &Statement, src: &str, layout: &mut Layout, warnings: &mut Vec<FixedWidthWarning>) -> Result<()> {
    let t = &st.toks;
    let (is_str, name, mut i) = match (t.get(1), t.get(2)) {
        (Some(Tok::Sym(s)), Some(Tok::Word(n))) if s == "$" => (true, n.clone(), 3),
        (Some(Tok::Word(n)), _) => (false, n.clone(), 2),
        _ => return Err(st.error("VALUE needs a format name")),
    };
    layout.format_names.insert(name.to_ascii_lowercase());
    if is_str {
        warn(warnings, WarningKind::SkippedValueLabel, format!("{}: skipped character format ${name}: Stata labels only numbers", st.loc));
        return Ok(());
    }
    // Options in parentheses, such as (MULTILABEL). A list left open,
    // or holding a label, would take the labels for options.
    let mut multilabel = false;
    if t.get(i).is_some_and(|x| x.is_sym("(")) {
        let open = i;
        while i < t.len() && !t[i].is_sym(")") {
            if matches!(t[i], Tok::Str(_)) {
                break;
            }
            i += 1;
        }
        if !t.get(i).is_some_and(|x| x.is_sym(")")) {
            return Err(st.error(&format!("VALUE {name}: its options in parentheses have no closing )")));
        }
        // Options that change only how a label is shown, and MULTILABEL,
        // read below; the first five others are named.
        let (mut ignored, mut more): (Vec<&str>, bool) = (Vec::new(), false);
        for j in open + 1..i {
            let Tok::Word(w) = &t[j] else { continue };
            if t[j - 1].is_sym("=") {
                continue;
            }
            if w.eq_ignore_ascii_case("MULTILABEL") {
                multilabel = true;
            } else if !["NOTSORTED", "DEFAULT", "MIN", "MAX"].iter().any(|k| w.eq_ignore_ascii_case(k))
                && !ignored.iter().any(|u| u.eq_ignore_ascii_case(w))
            {
                if ignored.len() < 5 {
                    ignored.push(w);
                } else {
                    more = true;
                }
            }
        }
        if !ignored.is_empty() {
            // FUZZ= labels values near a key, which here get no label.
            let names: Vec<String> = ignored.iter().map(|w| excerpt(w)).collect();
            let names = names.join(", ") + if more { " and others" } else { "" };
            let message = format!("{}: VALUE {name}: ignored its {names}: only a value equal to a key gets its label", st.loc);
            warn(warnings, WarningKind::SkippedValueLabel, message);
        }
        i += 1;
    }
    // A key given again replaces its label, which moves to the end: the
    // place of each key's label in `labels`. With MULTILABEL, SAS shows
    // the first label a value has, so a later one is dropped.
    let mut labels: Vec<Option<ValueLabel>> = Vec::new();
    let mut at: HashMap<(u8, u64), usize> = HashMap::new();
    while i < t.len() {
        let eq = (i..t.len()).find(|&j| t[j].is_sym("=")).ok_or_else(|| st.error(&format!("VALUE {name}: a value has no label")))?;
        let key = &t[i..eq];
        // Where a label read past stray quotes is, to warn if it is kept.
        let mut stray: Option<Loc> = None;
        let text = match t.get(eq + 1) {
            Some(Tok::Str(s)) => match stray_value_quotes(st, eq + 1, src) {
                Some(last) => {
                    stray = Some(Loc { file: st.loc.file, line: st.spans[eq + 1].line });
                    i = last + 1;
                    src[st.spans[eq + 1].start + 1..st.spans[last].end - 1].to_string()
                }
                None => {
                    i = eq + 2;
                    s.clone()
                }
            },
            _ => return Err(st.error(&format!("VALUE {name}: a label is not a quoted string"))),
        };
        let entry = match key {
            [Tok::Num(n)] => integer_key(n, false),
            [Tok::Sym(m), Tok::Num(n)] if m == "-" => integer_key(n, true),
            [Tok::Sym(p), Tok::Num(n)] if p == "+" => integer_key(n, false),
            [Tok::Missing(c)] if (SYSTEM + 1..=missing::LAST).contains(c) => Some(ValueLabel { value: f64::NAN, missing: *c, text: text.clone() }),
            _ => None,
        };
        match entry {
            Some(mut e) => {
                if let Some(loc) = stray {
                    // The key and label cut short: a key may be millions
                    // of tokens, and a label megabytes.
                    warn(
                        warnings,
                        WarningKind::ValueLabelQuotes,
                        format!(
                            "{loc}: VALUE {name}: the label of {} has stray quotes; read to the line's last quote: {}",
                            toks_shown(key, ""),
                            excerpt(&text)
                        ),
                    );
                }
                e.text = text;
                let key = if e.missing != 0 { (e.missing, 0) } else { (0, code_key(e.value)) };
                if multilabel && at.contains_key(&key) {
                    continue;
                }
                if let Some(old) = at.insert(key, labels.len()) {
                    labels[old] = None;
                }
                labels.push(Some(e));
            }
            None => {
                warn(
                    warnings,
                    WarningKind::SkippedValueLabel,
                    format!(
                        "{}: VALUE {name}: skipped the label of {}: Stata labels only whole numbers and .a to .z",
                        st.loc,
                        toks_shown(key, "")
                    ),
                );
            }
        }
    }
    layout.formats.insert(name.to_ascii_lowercase(), (name, labels.into_iter().flatten().collect()));
    Ok(())
}

fn integer_key(n: &str, negative: bool) -> Option<ValueLabel> {
    let v: f64 = n.parse().ok()?;
    let v = if negative { -v } else { v };
    (whole_as_written(n) && v.fract() == 0.0 && (-2_147_483_647.0..=2_147_483_620.0).contains(&v))
        .then(|| ValueLabel { value: v, missing: NOT_MISSING, text: String::new() })
}

/// Whether the number token `n` (`digits[.digits][e[+-]digits]`) is a
/// whole number as written: `0.99999999999999999` is not, though it
/// parses to 1.
fn whole_as_written(n: &str) -> bool {
    let (mantissa, exp) = n.split_once(['e', 'E']).unwrap_or((n, "0"));
    let Ok(exp) = exp.parse::<i64>() else { return false };
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    // The digits from this place on are after the decimal point.
    let point = (int.len() as i64).saturating_add(exp).max(0);
    int.bytes().chain(frac.bytes()).skip(usize::try_from(point).unwrap_or(usize::MAX)).all(|d| d == b'0')
}

fn parse_infile(st: &Statement, layout: &mut Layout, after_input: bool, warnings: &mut Vec<FixedWidthWarning>) -> Result<()> {
    let t = &st.toks;
    let (mut fixed, mut lrecl) = (false, None);
    // The file is the first token, with a member in parentheses after a
    // fileref, or a list in them, `INFILE (f)`: the options start after
    // it.
    let start = if t.get(1).is_some_and(|x| x.is_sym("(")) || t.get(2).is_some_and(|x| x.is_sym("(")) {
        (2..t.len()).find(|&j| t[j].is_sym(")")).map_or(t.len(), |j| j + 1)
    } else {
        2
    };
    for i in 1..t.len() {
        // Options that change which records, or which bytes of them,
        // hold the values: the reader reads every line by column.
        let changes = ["FIRSTOBS", "OBS", "DLM", "DLMSTR", "DELIMITER", "DSD"];
        // The first token names the file, which may be any word.
        if let Some(opt) = changes.iter().find(|o| i >= start && t[i].is_word(o)) {
            warn(warnings, WarningKind::SkippedStatement, format!("{}: INFILE's {opt} is ignored; every record is read, by column", st.loc));
        }
        let option = |o: &str| i >= start && t[i].is_word(o) && t.get(i + 1).is_some_and(|x| x.is_sym("="));
        if let Some(opt) = ["LINESIZE", "LS"].into_iter().find(|o| option(o)) {
            warn(warnings, WarningKind::SkippedStatement, format!("{}: INFILE's {opt} is ignored; every byte of a record is read", st.loc));
        }
        if option("ENCODING") {
            let message = format!("{}: INFILE's ENCODING is ignored; the data is read as UTF-8 if it is valid UTF-8, and as Windows-1252 if not", st.loc);
            warn(warnings, WarningKind::SkippedStatement, message);
        }
        if option("TERMSTR") {
            let message = format!("{}: INFILE's TERMSTR is ignored; records end at LF or CRLF, or at CR in a file with no LF", st.loc);
            warn(warnings, WarningKind::SkippedStatement, message);
        }
        // SAS moves what follows a tab to the next multiple of 8, plus 1.
        if i >= start && t[i].is_word("EXPANDTABS") {
            warn(warnings, WarningKind::SkippedStatement, format!("{}: INFILE's EXPANDTABS is ignored; a tab is read as one byte", st.loc));
        }
        if t[i].is_word("LRECL") && t.get(i + 1).is_some_and(|x| x.is_sym("=")) {
            match t.get(i + 2) {
                // `LRECL=1oops` lexes as 1 and a word, and `LRECL=1-2` as
                // 1, `-` and 2: only the statement's end or the next
                // option may follow the number.
                Some(Tok::Num(n)) if t.get(i + 3).is_none_or(|x| matches!(x, Tok::Word(_)) && st.spans[i + 3].start > st.spans[i + 2].end) => {
                    let l: usize = n.parse().map_err(|_| st.error("LRECL is not a whole number"))?;
                    // Records of no bytes would read every field as blank.
                    if l == 0 {
                        return Err(st.error("LRECL=0: a record must hold at least one byte"));
                    }
                    if l > MAX_COLUMN {
                        return Err(st.error(&format!("LRECL={l} is more than {MAX_COLUMN}")));
                    }
                    lrecl = Some(l);
                }
                _ => return Err(st.error("LRECL is not a whole number")),
            }
        }
        // SAS reads the file a variable names, record by record.
        if option("FILEVAR") {
            return Err(st.error("INFILE's FILEVAR= reads the files a variable names; one data file is read"));
        }
        if t[i].is_word("RECFM") && t.get(i + 1).is_some_and(|x| x.is_sym("=")) {
            fixed = t.get(i + 2).is_some_and(|x| x.is_word("F") || x.is_word("FB"));
            // A stream of bytes, without records: INPUT reads on where the
            // last one stopped.
            if t.get(i + 2).is_some_and(|x| x.is_word("N")) {
                return Err(st.error("RECFM=N reads the file as a stream of bytes; records are lines, or of LRECL bytes with RECFM=F"));
            }
            if !t.get(i + 2).is_some_and(|x| ["F", "FB", "V", "VB", "D"].iter().any(|r| x.is_word(r))) {
                let message = format!("{}: INFILE's RECFM={} is read as lines", st.loc, t.get(i + 2).map_or(String::new(), Tok::shown));
                warn(warnings, WarningKind::SkippedStatement, message);
            }
        }
    }
    // The options this reader knows: those read or warned about above,
    // and those that change nothing it reads.
    const KNOWN: [&str; 29] = [
        "LRECL", "RECFM", "FILEVAR", "FIRSTOBS", "OBS", "DLM", "DLMSTR", "DELIMITER", "DSD", "LINESIZE", "LS", "ENCODING", "TERMSTR",
        "EXPANDTABS", "MISSOVER", "TRUNCOVER", "PAD", "NOPAD", "FLOWOVER", "END", "EOF", "LENGTH", "COLUMN", "COL", "LINE", "BLKSIZE",
        "SHAREBUFFERS", "SHAREBUFS", "UNBUFFERED",
    ];
    // An option's value follows `=`, and `'09'x` ends in a word.
    let mut i = start;
    // The first five names are shown: a statement may hold millions.
    let (mut unknown, mut more): (Vec<&str>, bool) = (Vec::new(), false);
    while i < t.len() {
        if let Tok::Word(w) = &t[i] {
            let value = t[i - 1].is_sym("=") || (matches!(t[i - 1], Tok::Str(_)) && st.spans[i].start == st.spans[i - 1].end);
            if !value && !KNOWN.iter().any(|k| w.eq_ignore_ascii_case(k)) && !unknown.iter().any(|u| u.eq_ignore_ascii_case(w)) {
                if unknown.len() < 5 {
                    unknown.push(w);
                } else {
                    more = true;
                }
            }
        }
        i += 1;
    }
    if !unknown.is_empty() {
        let names: Vec<String> = unknown.iter().map(|w| excerpt(w)).collect();
        let names = names.join(", ") + if more { " and others" } else { "" };
        let message = format!("{}: INFILE's {names} ignored: options this reader does not read", st.loc);
        warn(warnings, WarningKind::SkippedStatement, message);
    }
    if fixed && lrecl.is_none() {
        return Err(st.error("RECFM=F needs LRECL"));
    }
    // `INFILE ('a.dat' 'b.dat')`, or the list in one quoted string: SAS
    // reads each file, one after the other.
    let listed = match t.get(1) {
        Some(x) if x.is_sym("(") => list_members(&t[2..], &layout.concatenated),
        Some(Tok::Str(s)) => quoted_list(s).0,
        _ => 0,
    };
    if listed > 1 {
        return Err(st.error("INFILE names a list of files, which SAS reads one after another; one data file is read"));
    }
    // `INFILE 'dir/*.dat'`, or a member `INFILE d('*.dat')`: SAS reads
    // every file that matches.
    let end = if t.get(1).is_some_and(|x| x.is_sym("(")) || t.get(2).is_some_and(|x| x.is_sym("(")) { (2..t.len()).find(|&j| t[j].is_sym(")")).unwrap_or(t.len()) } else { 2.min(t.len()) };
    if t[1..end].iter().any(|x| matches!(x, Tok::Str(s) if wildcard(s))) {
        return Err(st.error("INFILE names files by a wildcard, which SAS reads one after another; one data file is read"));
    }
    // Its memory is asked for first: a name may be megabytes long, and a
    // copy that did not fit aborted.
    let mut name = String::new();
    if t.get(1).is_some_and(|x| x.is_sym("(")) {
        // A list of one, `INFILE ('a.dat')`, names the file inside it:
        // `(` alone would make every such list the same file.
        for x in t[2..].iter().take_while(|x| !x.is_sym(")")) {
            push_name(&mut name, x, true)?;
        }
    } else if let Some(x) = t.get(1) {
        match x {
            // `INFILE '("a.dat")'` names `a.dat`, as `INFILE 'a.dat'` does.
            Tok::Str(s) if quoted_list(s).0 == 1 => {
                let member = quoted_list(s).1;
                name.try_reserve(member.len() + 2).map_err(|_| Error::invalid(NO_ROOM))?;
                name.push('\'');
                name.push_str(member);
                name.push('\'');
            }
            _ => push_name(&mut name, x, true)?,
        }
    }
    // A member of a fileref's directory: `INFILE src('one.dat')`.
    if t.get(1).is_some_and(|x| x.is_sym("(")) {
        // Named above.
    } else if t.get(2).is_some_and(|x| x.is_sym("(")) {
        for x in t[2..].iter() {
            push_name(&mut name, x, false)?;
            if x.is_sym(")") {
                break;
            }
        }
    } else if layout.concatenated.contains(&name) {
        return Err(st.error(&format!("FILENAME gives {} a list of files, which SAS reads one after another; one data file is read", excerpt(&name))));
    }
    // One data file is read, with one record layout: a second INFILE
    // without the first's options kept them, and read other records.
    if layout.infile {
        // SAS reads the next INPUT's values from the file this one names.
        if name != layout.infile_name {
            return Err(st.error(&format!(
                "this INFILE names {}, and an earlier INFILE {}; one data file is read",
                excerpt(&name),
                excerpt(&layout.infile_name)
            )));
        }
        if (fixed, lrecl) != (layout.fixed, layout.lrecl) {
            return Err(st.error("this INFILE's records differ from an earlier INFILE's (fixed-length or lines, or LRECL); one data file is read, with one record layout"));
        }
        return Ok(());
    }
    // Only options that change how records are read: RECFM=V, say, is
    // the default.
    if after_input && (fixed || lrecl.is_some()) {
        let message = format!("{}: INFILE comes after INPUT; its RECFM and LRECL apply to every record read", st.loc);
        warn(warnings, WarningKind::SkippedStatement, message);
    }
    (layout.infile, layout.fixed, layout.lrecl, layout.infile_name) = (true, fixed, lrecl, name);
    Ok(())
}

/// Column specs `name [$] start[-end]`, then an optional trailing `@`.
fn parse_input(st: &Statement, t: &[Tok], layout: &mut Layout, duplicates: &mut Vec<String>, seen: &mut HashSet<usize>) -> Result<()> {
    let mut i = 0;
    let unsupported = |i: usize| {
        let rest: Vec<String> = t[i..].iter().take(4).map(Tok::shown).collect();
        st.error(&format!(
            "INPUT form not supported at \"{}\": only column input (name [$] start-end) is read",
            rest.join(" ")
        ))
    };
    while i < t.len() {
        if t[i].is_sym("@") && i + 1 == t.len() {
            break;
        }
        let name = match &t[i] {
            Tok::Word(n) => n.clone(),
            _ => return Err(unsupported(i)),
        };
        i += 1;
        let is_str = t.get(i).is_some_and(|x| x.is_sym("$"));
        if is_str {
            i += 1;
        }
        let start = match t.get(i) {
            Some(Tok::Num(n)) => n.parse::<usize>().map_err(|_| unsupported(i))?,
            _ => return Err(unsupported(i - 1)),
        };
        i += 1;
        let mut end = start;
        if t.get(i).is_some_and(|x| x.is_sym("-")) {
            end = match t.get(i + 1) {
                Some(Tok::Num(n)) => n.parse::<usize>().map_err(|_| unsupported(i))?,
                _ => return Err(unsupported(i)),
            };
            i += 2;
        }
        if start == 0 || end < start {
            return Err(st.error(&format!("INPUT {name}: columns {start}-{end} are not a range")));
        }
        if end > MAX_COLUMN {
            return Err(st.error(&format!("INPUT {name}: column {end} is past {MAX_COLUMN}, the last a record may have")));
        }
        layout.reach = layout.reach.max(end);
        match layout.find(&name) {
            Some(k) => {
                let var = &mut layout.vars[k];
                if var.from.is_some() {
                    return Err(st.error(&format!("INPUT reads {name}, which an earlier INPUT(...) makes")));
                }
                if var.is_str != is_str {
                    return Err(st.error(&format!("INPUT reads {name} both as a string and as a number")));
                }
                var.cols = Some((start, end));
                if seen.insert(k) {
                    duplicates.push(var.name.clone());
                }
            }
            None => {
                layout.by_name.insert(name.to_ascii_lowercase(), layout.vars.len());
                layout.vars.push(Var { name, is_str, cols: Some((start, end)), from: None, label: String::new(), format: None, bytes: 8 });
            }
        }
    }
    Ok(())
}

/// `LABEL name [=] 'text' ...`. `src` is the text of the statement's file;
/// `layout` has the variables defined so far. With `pairs`, `name 'text'`
/// pairs are labels whether or not their names are defined.
fn parse_label(st: &Statement, src: &str, layout: &Layout, pairs: bool, out: &mut Vec<(Loc, String, String)>) -> Result<()> {
    let t = &st.toks;
    let mut i = 1;
    let mut plain_until = 0;
    while i < t.len() {
        let name = match &t[i] {
            Tok::Word(n) => n.clone(),
            other => return Err(st.error(&format!("LABEL: expected a name, not {}", other.shown()))),
        };
        i += 1;
        let eq = t.get(i).is_some_and(|x| x.is_sym("="));
        if eq {
            i += 1;
        }
        // Without `=`, the name is one of the line's `name 'text'` pairs.
        let pair = (!eq).then_some(name.as_str());
        match t.get(i) {
            Some(Tok::Str(s)) => match stray_quotes(st, i, layout, pair, pairs, &mut plain_until) {
                Some(last) => {
                    // The text between the first quote and the last, with
                    // no warning: it can change only a variable label
                    // (ADR 0030).
                    let text = &src[st.spans[i].start + 1..st.spans[last].end - 1];
                    out.push((st.loc, name, text.to_string()));
                    i = last;
                }
                None => out.push((st.loc, name, s.clone())),
            },
            _ => return Err(st.error(&format!("LABEL {name}: the label is not a quoted string"))),
        }
        i += 1;
    }
    Ok(())
}

/// For a label whose text has stray quotes, such as CDC's 2011-2013
/// `SALMX1 = "FLAG INDICATING WHETHER " SAME AS LAST MONTH" WAS ..."`,
/// the index of the string that ends it. The string at `i` is followed by
/// words and strings, the last a string, up to the next `name =`, the
/// statement's end or the end of the string's line. Words and strings
/// that are all `name 'text'` pairs, one or more naming a variable
/// already defined (counting `pair`, the label's own name when it has no
/// `=`), are labels without `=` instead (CDC's 1995 `STRTL069 'AG8 ...'`).
/// With `pairs`, such pairs are labels whatever they name.
///
/// A string before `plain_until` has no stray quotes. When the answer is
/// no, it is no for every later string before where the search stopped,
/// which this sets `plain_until` to: what follows each of them is the
/// same search's tail, so a line of many labels is searched once.
fn stray_quotes(st: &Statement, i: usize, layout: &Layout, pair: Option<&str>, pairs: bool, plain_until: &mut usize) -> Option<usize> {
    if i < *plain_until {
        return None;
    }
    let t = &st.toks;
    let line = st.spans[i].line;
    let mut j = i + 1;
    while j < t.len() && st.spans[j].line == line && !(matches!(t[j], Tok::Word(_)) && t.get(j + 1).is_some_and(|x| x.is_sym("="))) {
        if !matches!(t[j], Tok::Word(_) | Tok::Str(_)) {
            *plain_until = j;
            return None;
        }
        j += 1;
    }
    let rest = &t[i + 1..j];
    // Pairs of which one names a variable are labels: one name not
    // defined made the line one label, and the rest lost theirs. The
    // name not defined is warned about like any other.
    let labels = rest.len() % 2 == 0
        && rest.chunks(2).all(|p| matches!(p[0], Tok::Word(_)) && matches!(p[1], Tok::Str(_)))
        && (pairs
            || pair.is_some_and(|n| layout.find(n).is_some())
            || rest.chunks(2).any(|p| matches!(&p[0], Tok::Word(n) if layout.find(n).is_some())));
    if !matches!(rest.last(), Some(Tok::Str(_))) || labels {
        *plain_until = j;
        return None;
    }
    Some(j - 1)
}

/// For a value label whose text has stray quotes, such as
/// `20 = ""DAY AFTER" PILL"` (an opening quote doubled, the closing one
/// not), the index of the string that ends it. In SAS the string at `i`
/// is the whole label and a key follows, which needs `=`; here the rest
/// of the line has no `=` and ends with a string that closes on the
/// line, so it can only be more of the label.
fn stray_value_quotes(st: &Statement, i: usize, src: &str) -> Option<usize> {
    let t = &st.toks;
    let line = st.spans[i].line;
    let mut j = i + 1;
    while j < t.len() && st.spans[j].line == line && !t[j].is_sym("=") {
        j += 1;
    }
    let last = j - 1;
    let on_line = !src[st.spans[i].start..st.spans[last].end].contains('\n');
    (last > i && matches!(t[last], Tok::Str(_)) && on_line && t.get(j).is_none_or(|x| !x.is_sym("="))).then_some(last)
}

/// Whether a `FORMAT` read from a block comment gives only formats with
/// decimals, `/* FORMAT X yn8.2 Y COMMA8.2 Z 8.2; */`. Only its pairs
/// whose format a `VALUE` before it defines are read; the rest,
/// `COMMA8.2` or `8.2`, would take away labels a FORMAT gave. One that
/// also gives another format, `/* FORMAT X yn8.2 Y 8.; */`, is read
/// whole, as `/* FORMAT X yn8. Y 8.; */` is. Either kind stays a
/// comment if it names a variable not yet defined.
fn decimal_comment(st: &Statement) -> bool {
    let mut other = false;
    st.comment.is_some() && format_pairs(st, |_, f| other |= !matches!(f, Pair::Decimal(_) | Pair::Other(true))).is_ok() && !other
}

/// Whether a `FORMAT` gives a format that may be the setup's by name,
/// `yn.` or `yn8.`.
fn value_pair(st: &Statement) -> bool {
    let mut value = false;
    format_pairs(st, |_, f| value |= matches!(f, Pair::Value(_))).is_ok() && value
}

/// Whether `f` is a format with decimals, `yn8.2`, that a `VALUE`
/// defines, as `yn8` or `yn`.
fn user_decimal<V>(values: &HashMap<String, V>, f: &Pair) -> bool {
    let Pair::Decimal(f) = f else { return false };
    let f = f.to_ascii_lowercase();
    values.contains_key(&f) || values.contains_key(f.trim_end_matches(|c: char| c.is_ascii_digit()))
}

/// `FORMAT names fmt. names fmt. ...`. Formats are kept by lower-case
/// name; ones no `VALUE` defines are ignored later.
/// `FORMAT`'s pairs: each name with its format's name in lower case, or
/// `None` when it is given a SAS format or none, which takes away the
/// value labels an earlier `FORMAT` gave it.
/// Returns, per pair added, whether its format is a character format.
fn parse_format<V>(st: &Statement, defined: (usize, usize), values: &HashMap<String, V>, out: &mut Vec<FormatPair>) -> Result<Vec<bool>> {
    let only = decimal_comment(st);
    let mut text = Vec::new();
    format_pairs(st, |n, f| {
        if only && !user_decimal(values, &f) {
            return;
        }
        text.push(matches!(f, Pair::Text));
        let decimal = matches!(f, Pair::Decimal(_));
        let f = match f {
            // `yn8.2` is `yn`'s labels, as `yn8.` is.
            Pair::Value(f) | Pair::Decimal(f) => Some(f.to_ascii_lowercase()),
            Pair::Other(_) | Pair::Text | Pair::None => None,
        };
        out.push((st.loc, n.to_string(), f, defined, decimal))
    })?;
    Ok(text)
}

/// A name a numeric `LENGTH` or a `FORMAT` gives before `INPUT` defines
/// it: where, the name, the number of variables defined then, and the
/// statement.
type Named = (Loc, String, usize, &'static str);

/// A `FORMAT` pair: where, the name, its format, and the variables
/// defined before it (by INPUT, and by the `LENGTH` names before it), and
/// whether the format has decimals.
type FormatPair = (Loc, String, Option<String>, (usize, usize), bool);

/// The names a numeric `LENGTH name ... n ...` gives that no variable has
/// yet, each with the number of variables defined: SAS makes each a
/// column there, before those INPUT defines after it.
fn length_names(st: &Statement, layout: &Layout, out: &mut Vec<Named>) {
    let t = &st.toks;
    for i in 1..t.len() {
        if let Tok::Word(name) = &t[i] {
            // `DEFAULT=n` sets the length of numbers not named.
            if t.get(i + 1).is_some_and(|x| x.is_sym("=")) || layout.find(name).is_some() {
                continue;
            }
            out.push((st.loc, name.clone(), layout.vars.len(), "LENGTH"));
        }
    }
}

/// Add to `out` the names `LENGTH` gives a number's length, `S 8` in
/// `LENGTH R $ 1 S 8`, that this step's INPUT has not read (`read`).
fn number_lengths(st: &Statement, read: &HashSet<String>, out: &mut HashMap<String, Loc>) {
    let t = &st.toks;
    let (mut names, mut text) = (Vec::new(), false);
    let mut i = 1;
    while i < t.len() {
        match &t[i] {
            // `DEFAULT=n`.
            Tok::Word(_) if t.get(i + 1).is_some_and(|x| x.is_sym("=")) => i += 2,
            Tok::Word(w) => names.push(w),
            Tok::Sym(x) if x == "$" => text = true,
            Tok::Num(_) => {
                for n in names.drain(..).map(|n| n.to_ascii_lowercase()).filter(|n| !text && !read.contains(n)) {
                    out.entry(n).or_insert(st.loc);
                }
                text = false;
            }
            _ => {}
        }
        i += 1;
    }
}

/// Fails if the `INPUT` of `t` read as a string a name that this step's
/// `LENGTH` gave a number's length; adds the names it read to `read`.
fn number_as_text(t: &[Tok], layout: &Layout, numbers: &HashMap<String, Loc>, read: &mut HashSet<String>) -> Result<()> {
    // Column input: every word is a name.
    for name in t.iter().filter_map(|x| if let Tok::Word(w) = x { Some(w) } else { None }) {
        let lower = name.to_ascii_lowercase();
        if let (Some(loc), Some(k)) = (numbers.get(&lower), layout.find(name)) {
            if layout.vars[k].is_str {
                return Err(Error::invalid(format!("setup {loc}: LENGTH gives {name} the length of a number, and INPUT reads it as a string")));
            }
        }
        read.insert(lower);
    }
    Ok(())
}

/// The bytes a numeric `LENGTH a b 4 c 3 DEFAULT=5` gives each name, in
/// lower case, and `None` with `DEFAULT=`'s.
fn length_bytes(st: &Statement, out: &mut Vec<(Option<String>, usize)>) {
    let t = &st.toks;
    let mut names: Vec<String> = Vec::new();
    let mut i = 1;
    while i < t.len() {
        match &t[i] {
            Tok::Word(w) if w.eq_ignore_ascii_case("DEFAULT") && t.get(i + 1).is_some_and(|x| x.is_sym("=")) => {
                if let Some(Tok::Num(n)) = t.get(i + 2) {
                    out.extend(n.parse().ok().map(|b| (None, b)));
                }
                i += 3;
                continue;
            }
            Tok::Word(w) => names.push(w.to_ascii_lowercase()),
            Tok::Num(n) => {
                let b: Option<usize> = n.parse().ok();
                out.extend(names.drain(..).filter_map(|name| b.map(|b| (Some(name), b))));
            }
            _ => {}
        }
        i += 1;
    }
}

/// What `FORMAT` gives a name.
enum Pair<'t> {
    /// A format that may be the setup's own, by name: `f.`.
    Value(&'t str),
    /// A format with decimals, such as `COMMA8.2` or `yn8.2`: the setup's
    /// own if a `VALUE` defines it, by its name, a SAS format if not.
    Decimal(&'t str),
    /// A SAS format, such as `8.2` or `5.`, which carries no value labels
    /// here; true when it has decimals.
    Other(bool),
    /// A character format, such as `$f.` or `$CHAR1.`, which carries no
    /// value labels here either.
    Text,
    /// No format: the name is the last in the statement.
    None,
}

/// `FORMAT`'s pairs of a variable and the format it is given, each to
/// `each`, copying nothing: a comment is classified by this before its
/// names' lengths are checked. Returns whether a format has no name
/// before it, as in `FORMAT X f. g.;`.
fn format_pairs<'t>(st: &'t Statement, mut each: impl FnMut(&'t str, Pair<'t>)) -> Result<bool> {
    let t = &st.toks;
    let mut names: Vec<&str> = Vec::new();
    let mut loose = false;
    let mut i = 1;
    while i < t.len() {
        match (&t[i], t.get(i + 1)) {
            (Tok::Word(f), Some(Tok::Missing(SYSTEM))) => {
                loose |= names.is_empty();
                for n in names.drain(..) {
                    each(n, Pair::Value(f));
                }
                i += 2;
            }
            // `COMMA8.2`: a format with decimals, not a name `COMMA8` and a
            // format `.2`. It may be the setup's own: `yn8.2`.
            (Tok::Word(f), Some(Tok::Num(d))) if d.starts_with('.') && st.spans[i].end == st.spans[i + 1].start => {
                loose |= names.is_empty();
                for n in names.drain(..) {
                    each(n, Pair::Decimal(f));
                }
                i += 2;
            }
            (Tok::Sym(s), Some(Tok::Word(_))) if s == "$" => {
                loose |= names.is_empty();
                for n in names.drain(..) {
                    each(n, Pair::Text);
                }
                i += 3;
            }
            // A character format such as `$1.` or `$20.`.
            (Tok::Sym(s), Some(Tok::Num(_))) if s == "$" => {
                loose |= names.is_empty();
                for n in names.drain(..) {
                    each(n, Pair::Text);
                }
                i += 2 + t.get(i + 2).is_some_and(|x| matches!(x, Tok::Missing(SYSTEM))) as usize;
            }
            (Tok::Num(w), _) => {
                loose |= names.is_empty();
                // A SAS format such as 8.2 or 5.
                let decimals = w.split_once('.').is_some_and(|(_, d)| d.starts_with(|c: char| c.is_ascii_digit()));
                for n in names.drain(..) {
                    each(n, Pair::Other(decimals));
                }
                i += 1 + t.get(i + 1).is_some_and(|x| matches!(x, Tok::Missing(SYSTEM))) as usize;
            }
            (Tok::Word(n), _) => {
                names.push(n);
                i += 1;
            }
            (other, _) => return Err(st.error(&format!("FORMAT: unexpected {}", other.shown()))),
        }
    }
    for n in names {
        each(n, Pair::None);
    }
    Ok(loose)
}

enum IfKind {
    Delete,
    Assign,
    Skipped,
}

/// `IF cond THEN DELETE` or `IF cond THEN name = constant`.
fn parse_if(st: &Statement, layout: &mut Layout, warnings: &mut Vec<FixedWidthWarning>) -> Result<IfKind> {
    let t = &st.toks;
    let skip = |warnings: &mut Vec<FixedWidthWarning>| {
        warn(warnings, WarningKind::SkippedStatement, format!("skipped {}", st.show()));
        Ok(IfKind::Skipped)
    };
    // The condition is read first, and THEN is the word after it: a
    // variable may be named THEN.
    let mut p = CondParser::new(&t[1..], layout);
    let parsed = p.or();
    let then = 1 + p.i;
    let cond = match parsed {
        Ok(c) if t.get(then).is_some_and(|x| x.is_word("THEN")) => c,
        _ if !t.iter().any(|x| x.is_word("THEN")) => return skip(warnings),
        _ => {
            if let Some(name) = p.unknown {
                warn(warnings, WarningKind::UnknownName, format!("{}: IF names {name}, which INPUT does not define", st.loc));
            }
            return skip(warnings);
        }
    };
    let action = &t[then + 1..];
    if action.len() == 1 && action[0].is_word("DELETE") {
        white_in_text(st, warnings);
        layout.deletes.push(cond);
        layout.delete_reads.push(layout.reach);
        return Ok(IfKind::Delete);
    }
    let (name, value) = match action {
        [Tok::Word(n), eq, v] if eq.is_sym("=") => (n, constant(std::slice::from_ref(v))),
        [Tok::Word(n), eq, m, v] if eq.is_sym("=") => (n, constant(&[m.clone(), v.clone()])),
        _ => return skip(warnings),
    };
    let Some(value) = value else { return skip(warnings) };
    let Some(target) = layout.find(name) else {
        warn(warnings, WarningKind::UnknownName, format!("{}: IF assigns {name}, which INPUT does not define", st.loc));
        return skip(warnings);
    };
    let var = &layout.vars[target];
    match (&value, var.is_str) {
        (Const::Str(_), false) => return Err(st.error(&format!("IF assigns text to the number {}", var.name))),
        (Const::Num(_), true) => return Err(st.error(&format!("IF assigns a number to the string {}", var.name))),
        // A missing value is a number too: SAS would turn `.A` into text.
        (Const::Missing(_), true) => return Err(st.error(&format!("IF assigns a missing number to the string {}", var.name))),
        _ => {}
    }
    white_in_text(st, warnings);
    layout.assigns.push(Assign { loc: st.loc, target, cond, value, comment: None });
    Ok(IfKind::Assign)
}

/// A constant in a condition or an assignment. A number too large for a
/// double, such as `1e400`, is none, as a data field holding it is not a
/// number.
fn constant(t: &[Tok]) -> Option<Const> {
    let num = |n: &str| n.parse::<f64>().ok().filter(|v| v.is_finite());
    match t {
        [Tok::Num(n)] => num(n).map(Const::Num),
        [Tok::Sym(m), Tok::Num(n)] if m == "-" => num(n).map(|v| Const::Num(-v)),
        [Tok::Sym(m), Tok::Num(n)] if m == "+" => num(n).map(Const::Num),
        [Tok::Missing(c)] => Some(Const::Missing(*c)),
        [Tok::Str(s)] => Some(Const::Str(s.clone().into_bytes())),
        _ => None,
    }
}

struct CondParser<'a> {
    t: &'a [Tok],
    i: usize,
    layout: &'a Layout,
    unknown: Option<String>,
    /// The parentheses open around the token at `i`.
    depth: usize,
}

impl<'a> CondParser<'a> {
    fn new(t: &'a [Tok], layout: &'a Layout) -> Self {
        CondParser { t, i: 0, layout, unknown: None, depth: 0 }
    }

    fn or(&mut self) -> std::result::Result<Cond, ()> {
        let mut cs = vec![self.and()?];
        while self.t.get(self.i).is_some_and(|x| x.is_word("OR") || x.is_sym("|")) {
            self.i += 1;
            cs.push(self.and()?);
        }
        Ok(Cond::or(cs))
    }

    fn and(&mut self) -> std::result::Result<Cond, ()> {
        let mut cs = vec![self.atom()?];
        while self.t.get(self.i).is_some_and(|x| x.is_word("AND") || x.is_sym("&")) {
            self.i += 1;
            cs.push(self.atom()?);
        }
        Ok(if cs.len() == 1 { cs.pop().unwrap() } else { Cond::And(cs) })
    }

    fn atom(&mut self) -> std::result::Result<Cond, ()> {
        if self.t.get(self.i).is_some_and(|x| x.is_sym("(")) {
            if self.depth == MAX_DEPTH {
                return Err(());
            }
            self.i += 1;
            self.depth += 1;
            let c = self.or()?;
            self.depth -= 1;
            if !self.t.get(self.i).is_some_and(|x| x.is_sym(")")) {
                return Err(());
            }
            self.i += 1;
            return Ok(c);
        }
        let Some(Tok::Word(name)) = self.t.get(self.i) else { return Err(()) };
        let Some(var) = self.layout.find(name) else {
            self.unknown = Some(name.clone());
            return Err(());
        };
        if self.t.get(self.i + 1).is_some_and(|x| x.is_word("IN")) {
            self.i += 2;
            return self.in_list(var);
        }
        let op = match self.t.get(self.i + 1) {
            Some(Tok::Sym(s)) => match s.as_str() {
                "=" => Op::Eq,
                "^=" | "~=" => Op::Ne,
                "<" => Op::Lt,
                "<=" | "=<" => Op::Le,
                ">" => Op::Gt,
                ">=" | "=>" => Op::Ge,
                _ => return Err(()),
            },
            Some(Tok::Word(w)) => match w.to_ascii_uppercase().as_str() {
                "EQ" => Op::Eq,
                "NE" => Op::Ne,
                "LT" => Op::Lt,
                "LE" => Op::Le,
                "GT" => Op::Gt,
                "GE" => Op::Ge,
                _ => return Err(()),
            },
            _ => return Err(()),
        };
        self.i += 2;
        let value = self.value(var)?;
        Ok(Cond::Cmp { var, op, value })
    }

    /// The list of `var IN (a, b ...)`, read as `var = a OR var = b ...`.
    /// The commas may be left out, except before a signed number, so that
    /// `IN (1-2)` is not read as `IN (1, -2)`. `NOT IN` and ranges such as
    /// `1:5` are not read.
    fn in_list(&mut self, var: usize) -> std::result::Result<Cond, ()> {
        if !self.t.get(self.i).is_some_and(|x| x.is_sym("(")) {
            return Err(());
        }
        self.i += 1;
        let mut cs = vec![Cond::Cmp { var, op: Op::Eq, value: self.value(var)? }];
        loop {
            match self.t.get(self.i) {
                Some(x) if x.is_sym(")") => {
                    self.i += 1;
                    return Ok(Cond::or(cs));
                }
                Some(x) if x.is_sym(",") => self.i += 1,
                Some(x) if x.is_sym("-") || x.is_sym("+") => return Err(()),
                _ => {}
            }
            cs.push(Cond::Cmp { var, op: Op::Eq, value: self.value(var)? });
        }
    }

    /// A constant compared with `var`: a number for a number, a string
    /// for a string.
    fn value(&mut self, var: usize) -> std::result::Result<Const, ()> {
        let len = if self.t.get(self.i).is_some_and(|x| x.is_sym("-") || x.is_sym("+")) { 2 } else { 1 };
        let mut value = self.t.get(self.i..self.i + len).and_then(constant).ok_or(())?;
        self.i += len;
        if matches!(value, Const::Str(_)) != self.layout.vars[var].is_str {
            return Err(());
        }
        // A field is compared without its trailing blanks, and so is the
        // text it is compared with: cut them once, not on every record.
        if let Const::Str(s) = &mut value {
            // ASCII blanks only, as a field's are: a no-break space or
            // other Unicode blank in the text is compared like any byte.
            s.truncate(s.trim_ascii_end().len());
        }
        Ok(value)
    }
}

/// `name = INPUT(src, w.)`, which makes a new numeric variable.
fn parse_assign_input(st: &Statement, layout: &mut Layout, warnings: &mut Vec<FixedWidthWarning>) -> Result<()> {
    let t = &st.toks;
    let parsed = match t.as_slice() {
        [Tok::Word(name), eq, f, open, Tok::Word(src), comma, Tok::Num(w), close]
            if eq.is_sym("=") && f.is_word("INPUT") && open.is_sym("(") && comma.is_sym(",") && close.is_sym(")") =>
        {
            // SAS's w. informat reads 1 to 32 characters.
            match w.strip_suffix('.').filter(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit())) {
                Some(w) => match w.parse::<usize>() {
                    Ok(width) if (1..=32).contains(&width) => Some((name, src, width)),
                    _ => return Err(st.error(&format!("INPUT(): a width of {} is not 1 to 32, the widths SAS reads a number in", excerpt(w)))),
                },
                None => None,
            }
        }
        _ => None,
    };
    let Some((name, src, width)) = parsed else {
        warn(warnings, WarningKind::SkippedStatement, format!("skipped {}", st.show()));
        return Ok(());
    };
    let Some(src) = layout.find(src) else {
        warn(warnings, WarningKind::UnknownName, format!("{}: INPUT() reads {src}, which INPUT does not define", st.loc));
        warn(warnings, WarningKind::SkippedStatement, format!("skipped {}", st.show()));
        return Ok(());
    };
    if !layout.vars[src].is_str {
        return Err(st.error("INPUT() of a number is not supported"));
    }
    if layout.find(name).is_some() {
        return Err(st.error(&format!("{name} = INPUT(...) assigns a variable that already exists")));
    }
    let made = layout.vars.len();
    layout.by_name.insert(name.to_ascii_lowercase(), made);
    layout.vars.push(Var { name: name.clone(), is_str: false, cols: None, from: Some((src, width)), label: String::new(), format: None, bytes: 8 });
    layout.made.push((made, layout.assigns.len()));
    Ok(())
}

/// A code as a key: equal codes (`0` and `-0` among them) have equal
/// keys.
fn code_key(x: f64) -> u64 {
    (x + 0.0).to_bits()
}

/// [`check_order`] for one commented statement at a time, in setup
/// order, given that the statements kept so far pass it: whether keeping
/// statement `i` too still does. Only live statements follow `i`
/// (commented ones are decided in order), so it fails only if `i`'s
/// condition reads a variable made by `INPUT()` or assigned by a kept
/// statement before it, or if `i` assigns a variable that a later live
/// statement's condition reads, that `INPUT()` reads after `i`, or that
/// a record selection reads.
struct OrderCheck {
    /// Targets of the statements kept before the one being decided.
    assigned: HashSet<usize>,
    /// Per variable, the last live statement whose condition reads it and
    /// that assigns another variable.
    last_reader: HashMap<usize, usize>,
    /// Per variable `INPUT()` reads, the fewest statements before one
    /// such `INPUT()`.
    first_made: HashMap<usize, usize>,
    /// Variables a record selection reads.
    selected: HashSet<usize>,
}

impl OrderCheck {
    fn new(layout: &Layout) -> Self {
        let mut last_reader = HashMap::new();
        for (j, a) in layout.assigns.iter().enumerate().filter(|(_, a)| a.comment.is_none()) {
            let mut vars = Vec::new();
            a.cond.vars(&mut vars);
            for v in vars.into_iter().filter(|&v| v != a.target) {
                last_reader.insert(v, j);
            }
        }
        let mut first_made: HashMap<usize, usize> = HashMap::new();
        for &(made, before) in &layout.made {
            let e = first_made.entry(layout.vars[made].from.unwrap().0).or_insert(before);
            *e = (*e).min(before);
        }
        let mut selected = Vec::new();
        layout.deletes.iter().for_each(|c| c.vars(&mut selected));
        OrderCheck { assigned: HashSet::new(), last_reader, first_made, selected: selected.into_iter().collect() }
    }

    /// Note a kept statement, in setup order.
    fn pass(&mut self, a: &Assign) {
        self.assigned.insert(a.target);
    }

    fn admits(&self, layout: &Layout, i: usize, a: &Assign) -> bool {
        let mut vars = Vec::new();
        a.cond.vars(&mut vars);
        let reads_ok = vars.iter().all(|&v| layout.vars[v].from.is_none() && (v == a.target || !self.assigned.contains(&v)));
        let t = a.target;
        reads_ok
            && self.last_reader.get(&t).is_none_or(|&j| j < i)
            && self.first_made.get(&t).is_none_or(|&b| b > i)
            && !self.selected.contains(&t)
    }
}

/// The order rule of plan 0009: a condition names only `INPUT`
/// variables no earlier statement assigns (apart from the target), and
/// `INPUT(src)` comes after every statement assigning `src`.
fn check_order(layout: &Layout, keep: &[bool]) -> Result<()> {
    let kept = |from: usize| layout.assigns[from..].iter().zip(&keep[from..]).filter(|(_, &k)| k).map(|(a, _)| a);
    let mut assigned: HashSet<usize> = HashSet::new();
    // Per variable, the index of the last kept statement assigning it.
    let mut last: HashMap<usize, usize> = HashMap::new();
    for (i, a) in layout.assigns.iter().enumerate().filter(|&(i, _)| keep[i]) {
        last.insert(a.target, i);
    }
    for a in kept(0) {
        let mut vars = Vec::new();
        a.cond.vars(&mut vars);
        for v in vars {
            let var = &layout.vars[v];
            if var.from.is_some() || (v != a.target && assigned.contains(&v)) {
                return Err(Error::invalid(format!(
                    "setup {}: unsupported data-step order: the condition reads {}, which an earlier statement makes or assigns",
                    a.loc, var.name
                )));
            }
        }
        assigned.insert(a.target);
    }
    for &(made, before) in &layout.made {
        let src = layout.vars[made].from.unwrap().0;
        if last.get(&src).is_none_or(|&i| i < before) {
            continue;
        }
        if let Some(a) = kept(before).find(|a| a.target == src) {
            return Err(Error::invalid(format!(
                "setup {}: unsupported data-step order: {} is assigned after INPUT() reads it",
                a.loc, layout.vars[src].name
            )));
        }
    }
    for c in &layout.deletes {
        let mut vars = Vec::new();
        c.vars(&mut vars);
        if let Some(&v) = vars.iter().find(|v| assigned.contains(v) || layout.vars[**v].from.is_some()) {
            return Err(Error::invalid(format!(
                "setup: unsupported data-step order: a record selection reads {}, which a statement makes or assigns",
                layout.vars[v].name
            )));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------
// Records

/// The lengths of a list of records, to count the bytes a field holds
/// over all of them without reading each: each distinct length, sorted,
/// with how many records have it. Distinct lengths that sum to at most
/// the file's size number at most about the square root of twice it, so
/// this stays small however many records there are.
struct Lengths {
    /// Each distinct length, ascending.
    lens: Vec<usize>,
    /// `below[i]`: how many records are shorter than `lens[i]`, and
    /// `below[lens.len()]` how many there are in all.
    below: Vec<usize>,
    /// `sum[i]`: the sum of the lengths shorter than `lens[i]`.
    sum: Vec<usize>,
}

impl Lengths {
    fn new(recs: &[Rec]) -> Self {
        // Short lengths are counted in a table, long ones (of which there
        // are few, as they add up to at most the file) in a map.
        const SHORT: usize = 1 << 16;
        let mut short = vec![0usize; recs.iter().map(|r| r.end - r.start + 1).max().unwrap_or(0).min(SHORT)];
        let mut long: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
        for r in recs {
            let l = r.end - r.start;
            match short.get_mut(l) {
                Some(c) => *c += 1,
                None => *long.entry(l).or_default() += 1,
            }
        }
        let pairs: Vec<(usize, usize)> =
            short.into_iter().enumerate().filter(|&(_, c)| c > 0).chain(long).collect();
        let mut below = Vec::with_capacity(pairs.len() + 1);
        let mut sum = Vec::with_capacity(pairs.len() + 1);
        let (mut n, mut t) = (0usize, 0usize);
        for &(l, c) in &pairs {
            below.push(n);
            sum.push(t);
            n += c;
            t = t.saturating_add(l.saturating_mul(c));
        }
        below.push(n);
        sum.push(t);
        Lengths { lens: pairs.into_iter().map(|(l, _)| l).collect(), below, sum }
    }

    fn rows(&self) -> usize {
        self.below[self.lens.len()]
    }

    /// The sum over the records of the smaller of their length and `x`.
    fn upto(&self, x: usize) -> usize {
        let i = self.lens.partition_point(|&l| l < x);
        self.sum[i].saturating_add((self.rows() - self.below[i]).saturating_mul(x))
    }

    /// The bytes columns `a` to `b` hold over the records.
    fn bytes(&self, a: usize, b: usize) -> usize {
        self.upto(b) - self.upto(a - 1)
    }
}

/// A record: a byte range of the data file.
struct Rec {
    start: usize,
    end: usize,
    /// Its number in the data file, from 1.
    number: usize,
}

/// Room in `v` for `n` more items, or an error if memory cannot hold
/// them: a file of many short records takes 24 bytes of index for each,
/// and failing to allocate them would abort R.
fn reserve<T>(v: &mut Vec<T>, n: usize) -> Result<()> {
    v.try_reserve_exact(n).map_err(|_| Error::invalid(format!("the {n} records of the data file do not fit in memory")))
}

/// The data file's records. A UTF-8 byte order mark at the start is not
/// part of the first. Records end at LF or CRLF, or at CR in a file that
/// has no LF (as old Mac editors wrote them), which would otherwise be
/// one record.
fn split_records(data: &[u8], layout: &Layout) -> Result<Vec<Rec>> {
    let mut out = Vec::new();
    let first = if data.starts_with(BOM) { BOM.len() } else { 0 };
    if layout.fixed {
        let l = layout.lrecl.unwrap_or(1);
        let len = data.len() - first;
        if len % l != 0 {
            return Err(Error::invalid(format!(
                "the data file's {len} bytes are not whole records of LRECL={l}: {} bytes are left over",
                len % l
            )));
        }
        reserve(&mut out, len / l)?;
        out.extend((0..len / l).map(|i| Rec { start: first + i * l, end: first + (i + 1) * l, number: i + 1 }));
        return Ok(out);
    }
    let eol = if !data.contains(&b'\n') && data.contains(&b'\r') { b'\r' } else { b'\n' };
    // Sized exactly: a file of short lines has a record for every few
    // bytes, and growing the list by doubling would hold up to three
    // times its size at once.
    let ends = data[first..].iter().filter(|&&c| c == eol).count();
    reserve(&mut out, ends + usize::from(!data[first..].ends_with(&[eol])))?;
    let mut start = first;
    while start < data.len() {
        let nl = data[start..].iter().position(|&c| c == eol).map_or(data.len(), |p| start + p);
        let mut end = nl;
        if end > start && data[end - 1] == b'\r' {
            end -= 1;
        }
        if let Some(l) = layout.lrecl {
            end = end.min(start.saturating_add(l));
        }
        out.push(Rec { start, end, number: out.len() + 1 });
        start = nl + 1;
    }
    Ok(out)
}

/// A field's bytes, blanks trimmed; columns past the record are blank.
fn field<'d>(data: &'d [u8], rec: &Rec, (start, end): (usize, usize)) -> &'d [u8] {
    let a = (rec.start.saturating_add(start - 1)).min(rec.end);
    let b = (rec.start.saturating_add(end)).min(rec.end);
    data[a..b].trim_ascii()
}

/// Whether SAS stores `v` exactly in `bytes` bytes: it keeps the first
/// bytes of the double, so the rest must be zero.
fn fits(v: f64, bytes: u8) -> bool {
    let dropped = 8 * u32::from(8 - bytes.min(8));
    dropped == 0 || v.to_bits() & ((1u64 << dropped) - 1) == 0
}

/// `a` against `b` as SAS compares texts: the shorter padded with blanks.
fn padded_cmp(a: &[u8], b: &[u8]) -> std::cmp::Ordering {
    let n = a.len().min(b.len());
    a[..n].cmp(&b[..n]).then_with(|| {
        let blank = |tail: &[u8]| tail.iter().find(|&&c| c != b' ').map_or(std::cmp::Ordering::Equal, |&c| c.cmp(&b' '));
        if a.len() > n {
            blank(&a[n..])
        } else {
            blank(&b[n..]).reverse()
        }
    })
}

/// The most blanks in a row in `s`.
fn longest_blank_run(s: &[u8]) -> usize {
    s.split(|&c| c != b' ').map(<[u8]>::len).max().unwrap_or(0)
}

/// A numeric field: value, missing code, and whether it was not a number.
fn parse_number(s: &[u8]) -> (f64, u8, bool) {
    if s.is_empty() || s == b"." {
        return (0.0, SYSTEM, false);
    }
    // Most fields are a few digits. Up to 15 digits the integer is below
    // 2^53, so converting it is exact and equals what `parse` gives;
    // anything else (a sign, a point, an exponent) takes `parse` below.
    if s.len() <= 15 && s.iter().all(u8::is_ascii_digit) {
        let n = s.iter().fold(0u64, |n, &d| n * 10 + u64::from(d - b'0'));
        return (n as f64, NOT_MISSING, false);
    }
    let ok = s.iter().all(|c| c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.' | b'e' | b'E'));
    match std::str::from_utf8(s).ok().filter(|_| ok).and_then(|s| s.parse::<f64>().ok()) {
        Some(v) if v.is_finite() => (v, NOT_MISSING, false),
        _ => (0.0, SYSTEM, true),
    }
}

// ---------------------------------------------------------------------
// Values

/// A value during evaluation.
#[derive(Clone, Copy)]
enum Val<'a> {
    Num(f64, u8),
    Str(&'a [u8]),
}

/// One statement assigning a variable, as the chosen `recodes` mode
/// runs it.
enum Step {
    /// `IF cond THEN v = value`.
    Set { cond: Cond, value: Const },
    /// A recode: the codes and the missing code each becomes.
    Recode(Recode),
}

/// A recode's codes, and the missing code each becomes. A long list is
/// also kept sorted, to find a value in it without reading it all.
struct Recode {
    codes: Vec<(f64, u8)>,
    /// The setup recodes to `.`, and `codes` hold the letters
    /// `recodes = "tagged"` gives instead: later statements see `.`.
    tagged: bool,
    /// By [`code_key`]'s value, the first of each code; empty for a
    /// short list.
    sorted: Vec<(f64, u8)>,
}

impl Recode {
    fn new(codes: Vec<(f64, u8)>, tagged: bool) -> Self {
        let mut sorted = Vec::new();
        if codes.len() > 8 {
            sorted = codes.iter().map(|&(x, m)| (x + 0.0, m)).collect();
            // Stable, so that the first of equal codes stays first.
            sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
            sorted.dedup_by(|b, a| a.0.total_cmp(&b.0).is_eq());
        }
        Recode { codes, tagged, sorted }
    }

    /// The missing code `v` becomes, if it is one of the codes.
    fn find(&self, v: f64) -> Option<u8> {
        if self.sorted.is_empty() {
            return self.codes.iter().find(|&&(x, _)| x == v).map(|&(_, m)| m);
        }
        let v = v + 0.0;
        self.sorted.binary_search_by(|(x, _)| x.total_cmp(&v)).ok().map(|i| self.sorted[i].1)
    }
}

struct Program {
    layout: Layout,
    /// Per variable, its steps in order.
    steps: Vec<Vec<Step>>,
    /// Per variable, the longest text its statements assign it.
    assigned: Vec<usize>,
}

impl Program {
    fn new(mut layout: Layout, recodes: Recodes, warnings: &mut Vec<FixedWidthWarning>) -> Result<Self> {
        let n = layout.vars.len();
        let mut steps: Vec<Vec<Step>> = (0..n).map(|_| Vec::new()).collect();
        // Letters `Tagged` gives each variable, by code.
        let mut letters: Vec<Vec<(f64, u8)>> = vec![Vec::new(); n];
        if recodes == Recodes::Tagged {
            // Letters the variable's format labels are reserved too: a
            // code given one would take that label's text as well.
            // Each format's labels are read once, not once per variable
            // given it: many variables sharing a long VALUE list took
            // time quadratic in the setup's size.
            let mut by_format: HashMap<&str, HashSet<u8>> = HashMap::new();
            let mut written: Vec<HashSet<u8>> = layout
                .vars
                .iter()
                .map(|v| {
                    let Some((f, (_, l))) = v.format.as_ref().and_then(|f| layout.formats.get_key_value(f)) else {
                        return HashSet::new();
                    };
                    by_format
                        .entry(f.as_str())
                        .or_insert_with(|| l.iter().map(|l| l.missing).filter(|&m| m > SYSTEM).collect())
                        .clone()
                })
                .collect();
            let mut order: Vec<Vec<f64>> = vec![Vec::new(); n];
            // What an assignment adds to `written` and `order`.
            let add = |a: &Assign, written: &mut HashSet<u8>, order: &mut Vec<f64>| {
                let mut codes = Vec::new();
                if let Const::Missing(c) = a.value {
                    // Every letter the setup assigns the variable is
                    // reserved, by a recode or any other statement.
                    if c != SYSTEM {
                        written.insert(c);
                    } else if a.cond.recode_codes(a.target, &mut codes) {
                        // Past 26 codes the letters cannot suffice, so
                        // more need not be counted (or searched).
                        for code in codes {
                            if order.len() > missing::LAST as usize {
                                break;
                            }
                            if !order.contains(&code) {
                                order.push(code);
                            }
                        }
                    }
                }
            };
            for a in layout.assigns.iter().filter(|a| a.comment.is_none()) {
                add(a, &mut written[a.target], &mut order[a.target]);
            }
            // The live statements must fit (below); then each commented
            // recode is kept only if the variable's letters still suffice
            // with it. Its codes take their place in setup order.
            let letters_free = |w: &HashSet<u8>| (2..=missing::LAST).filter(|c| !w.contains(c)).count();
            let commented = layout.assigns.iter().any(|a| a.comment.is_some());
            let fits = commented && (0..n).all(|k| order[k].len() <= letters_free(&written[k]));
            let mut keep: Vec<bool> = vec![true; layout.assigns.len()];
            if fits {
                // Per variable, the codes the commented recodes kept so far
                // name: a later one loses them, and with them any letter
                // it would reserve, only once that earlier one is kept.
                let mut named: Vec<HashSet<u64>> = vec![HashSet::new(); n];
                for i in 0..layout.assigns.len() {
                    if layout.assigns[i].comment.is_none() {
                        unname(&layout.assigns[i], &mut named);
                        continue;
                    }
                    if !narrow(&mut layout.assigns[i], &named) {
                        keep[i] = false;
                        continue;
                    }
                    let a = &layout.assigns[i];
                    let (mut w, mut o) = (written[a.target].clone(), order[a.target].clone());
                    add(a, &mut w, &mut o);
                    if o.len() <= letters_free(&w) {
                        (written[a.target], order[a.target]) = (w, o);
                        let mut codes = Vec::new();
                        if matches!(a.value, Const::Missing(_)) && a.cond.recode_codes(a.target, &mut codes) {
                            named[a.target].extend(codes.iter().map(|&x| code_key(x)));
                        }
                    } else {
                        keep[i] = false;
                        let message = format!(
                            "skipped commented {} (with it, {} needs more of the letters .a to .z than are left)",
                            a.comment.as_deref().unwrap(),
                            layout.vars[a.target].name
                        );
                        warn(warnings, WarningKind::SkippedStatement, message);
                    }
                }
                layout.retain_assigns(&keep);
                // The codes in setup order, live and commented together.
                order = vec![Vec::new(); n];
                for a in &layout.assigns {
                    add(a, &mut HashSet::new(), &mut order[a.target]);
                }
            }
            for k in 0..n {
                let mut free = (2..=missing::LAST).filter(|c| !written[k].contains(c));
                for &code in &order[k] {
                    let Some(letter) = free.next() else {
                        return Err(Error::invalid(format!(
                            "{} recodes more codes to `.` than there are letters .a to .z; use recodes = \"setup\"",
                            layout.vars[k].name
                        )));
                    };
                    letters[k].push((code, letter));
                }
            }
        }
        if layout.assigns.iter().any(|a| a.comment.is_some()) {
            narrow_commented(&mut layout);
        }
        for a in &layout.assigns {
            let mut codes = Vec::new();
            let recode = match a.value {
                Const::Missing(c) if a.cond.recode_codes(a.target, &mut codes) => Some(c),
                _ => None,
            };
            let step = match (recode, recodes) {
                (Some(_), Recodes::None) => continue,
                (Some(c), Recodes::Tagged) if c == SYSTEM => Step::Recode(Recode::new(
                    codes.iter().map(|&x| (x, letters[a.target].iter().find(|l| l.0 == x).map_or(SYSTEM, |l| l.1))).collect(),
                    true,
                )),
                (Some(c), _) => Step::Recode(Recode::new(codes.iter().map(|&x| (x, c)).collect(), false)),
                (None, _) => Step::Set { cond: a.cond.clone(), value: a.value.clone() },
            };
            steps[a.target].push(step);
        }
        let assigned = steps
            .iter()
            .map(|s| {
                s.iter()
                    .map(|step| match step {
                        Step::Set { value: Const::Str(t), .. } => t.len(),
                        _ => 0,
                    })
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        Ok(Program { layout, steps, assigned })
    }

    /// Per variable, what reading it from every record of `lens` costs:
    /// about the bytes its values take (8 a number, R's double; for a
    /// string, 32 and its text), and the bytes its field and those its
    /// statements' comparisons read (a comparison counts one more, a
    /// recode one). A variable made by `INPUT()` also costs what its
    /// string does.
    fn costs(&self, lens: &Lengths) -> Vec<usize> {
        let vars = &self.layout.vars;
        let rows = lens.rows();
        let own: Vec<usize> = (0..vars.len())
            .map(|k| {
                let field = self.field_bytes(k, lens);
                let cell = if vars[k].is_str { rows.saturating_mul(32).saturating_add(field) } else { rows.saturating_mul(8) };
                self.steps[k].iter().fold(cell.saturating_add(field), |sum, step| {
                    sum.saturating_add(match step {
                        Step::Set { cond, value } => self.cond_cost(cond, lens, Some(k)).saturating_add(match value {
                            Const::Str(s) => rows.saturating_mul(s.len()),
                            _ => 0,
                        }),
                        Step::Recode(_) => rows,
                    })
                })
            })
            .collect();
        (0..vars.len()).map(|k| vars[k].from.map_or(own[k], |(src, _)| own[k].saturating_add(own[src]))).collect()
    }

    /// The bytes variable `k`'s field holds over the records of `lens`.
    fn field_bytes(&self, k: usize, lens: &Lengths) -> usize {
        self.layout.vars[k].cols.map_or(0, |(a, b)| lens.bytes(a, b))
    }

    /// What testing `cond`, a condition of a statement assigning
    /// `target` (or a record selection), on every record of `lens` costs:
    /// per comparison, one for each record and the bytes of its field,
    /// and for text compared with `target`, which an earlier statement
    /// may have assigned, the longest text assigned on each record: a
    /// comparison with shorter text reads the rest of the assigned text
    /// to its next non-blank ([`padded_cmp`]), so text of many blanks
    /// cost that many on each record. Any other variable a condition
    /// reads is its field ([`check_order`]).
    fn cond_cost(&self, cond: &Cond, lens: &Lengths, target: Option<usize>) -> usize {
        match cond {
            Cond::Cmp { var, value, .. } => {
                let text = match value {
                    Const::Str(_) if target == Some(*var) => lens.rows().saturating_mul(self.assigned[*var]),
                    _ => 0,
                };
                // A value shorter than the text is compared with blanks to
                // the text's next non-blank ([`padded_cmp`]).
                let text = match value {
                    Const::Str(s) => text.saturating_add(lens.rows().saturating_mul(longest_blank_run(s))),
                    _ => text,
                };
                lens.rows().saturating_add(self.field_bytes(*var, lens)).saturating_add(text)
            }
            Cond::And(cs) | Cond::Or(cs) => cs.iter().fold(0usize, |sum, c| sum.saturating_add(self.cond_cost(c, lens, target))),
        }
    }

    /// The first `IF ... THEN DELETE` that drops a record, if any, and
    /// whether a comparison of that statement read a field that is not a
    /// number.
    fn dropped_by(&self, data: &[u8], rec: &Rec) -> (Option<usize>, bool) {
        for (i, c) in self.layout.deletes.iter().enumerate() {
            let mut bad = false;
            if self.test_reading(data, rec, c, None, &mut bad) {
                return (Some(i), bad);
            }
        }
        (None, false)
    }

    /// The raw value of variable `k`: its field, or its `INPUT(...)`;
    /// and whether that was not a number.
    fn base<'d>(&'d self, data: &'d [u8], rec: &Rec, k: usize) -> (Val<'d>, bool) {
        let var = &self.layout.vars[k];
        if let Some((src, width)) = var.from {
            let s = self.string(data, rec, src);
            let (v, c, bad) = parse_number(s[..s.len().min(width)].trim_ascii());
            return (Val::Num(v, c), bad);
        }
        let f = field(data, rec, var.cols.unwrap());
        if var.is_str {
            (Val::Str(f), false)
        } else {
            let (v, c, bad) = parse_number(f);
            (Val::Num(v, c), bad)
        }
    }

    /// String variable `k`'s value after its statements.
    fn string<'d>(&'d self, data: &'d [u8], rec: &Rec, k: usize) -> &'d [u8] {
        let var = &self.layout.vars[k];
        let mut v = field(data, rec, var.cols.unwrap());
        for step in &self.steps[k] {
            if let Step::Set { cond, value } = step {
                if self.test(data, rec, cond, Some((k, Val::Str(v)))) {
                    v = match value {
                        // Leading blanks stay, as the text it is compared with keeps them.
                        Const::Str(s) => s.trim_ascii_end(),
                        _ => b"",
                    };
                }
            }
        }
        v
    }

    /// Variable `k`'s number after its statements, and whether its field
    /// was not a number.
    fn number(&self, data: &[u8], rec: &Rec, k: usize) -> (f64, u8, bool) {
        let (base, bad) = self.base(data, rec, k);
        let Val::Num(mut v, mut c) = base else { return (0.0, SYSTEM, false) };
        // The letter a tagged recode gave, while the value is still the
        // `.` the setup wrote: statements compare `.`, as they would
        // read with recodes = "setup", and the letter is what comes out.
        let mut tag = None;
        for step in &self.steps[k] {
            match step {
                Step::Set { cond, value } => {
                    if self.test(data, rec, cond, Some((k, Val::Num(v, c)))) {
                        let was = c;
                        (v, c) = match value {
                            Const::Num(x) => (*x, NOT_MISSING),
                            Const::Missing(m) => (0.0, *m),
                            Const::Str(_) => (v, c),
                        };
                        // Setting `.` to `.` changes nothing, letter included.
                        if !(was == SYSTEM && c == SYSTEM) {
                            tag = None;
                        }
                    }
                }
                Step::Recode(recode) => {
                    if c == NOT_MISSING {
                        if let Some(m) = recode.find(v) {
                            if recode.tagged {
                                (v, c, tag) = (0.0, SYSTEM, Some(m));
                            } else {
                                (v, c) = (0.0, m);
                            }
                        }
                    }
                }
            }
        }
        // `._` is `.` once read: R and Stata have no `._`.
        let c = tag.unwrap_or(c);
        (v, if c == UNDERSCORE { SYSTEM } else { c }, bad)
    }

    /// Whether `cond` holds; `current` is the target's value so far.
    fn test(&self, data: &[u8], rec: &Rec, cond: &Cond, current: Option<(usize, Val)>) -> bool {
        self.test_reading(data, rec, cond, current, &mut false)
    }

    /// [`Self::test`], setting `bad` if a comparison it made read a field
    /// that is not a number.
    fn test_reading(&self, data: &[u8], rec: &Rec, cond: &Cond, current: Option<(usize, Val)>, bad: &mut bool) -> bool {
        match cond {
            Cond::And(cs) => cs.iter().all(|c| self.test_reading(data, rec, c, current, bad)),
            Cond::Or(cs) => cs.iter().any(|c| self.test_reading(data, rec, c, current, bad)),
            Cond::Cmp { var, op, value } => {
                let v = match current {
                    Some((k, v)) if k == *var => v,
                    _ => {
                        let (v, b) = self.base(data, rec, *var);
                        *bad |= b;
                        v
                    }
                };
                let ord = match (v, value) {
                    (Val::Str(s), Const::Str(t)) => padded_cmp(s, t),
                    (Val::Num(x, c), Const::Num(y)) => order((x, c), (*y, NOT_MISSING)),
                    (Val::Num(x, c), Const::Missing(m)) => order((x, c), (0.0, *m)),
                    _ => return false,
                };
                op.holds(ord)
            }
        }
    }

    /// The value-label sets of the variables `wanted`, and each one's set
    /// (plan 0009). Fails if their columns would carry more than
    /// `allowance` bytes of labels, as [`label_cost`] counts them.
    fn value_label_sets(&self, wanted: &[bool], allowance: usize) -> Result<Sets> {
        let layout = &self.layout;
        let mut reserved: HashSet<String> = layout.format_names.clone();
        let mut by_content: HashMap<(String, Vec<LabelKey>), usize> = HashMap::new();
        let mut taken: HashSet<String> = HashSet::new();
        // Per lower-case cut base name and width of suffix, the first
        // suffix not yet tried.
        let mut next_suffix: HashMap<(String, usize), usize> = HashMap::new();
        // The set of a format with a list of recoded codes: variables that
        // share both share a set, so it is made once.
        let mut memo: HashMap<SetKey, Option<usize>> = HashMap::new();
        let mut sets: Vec<ValueLabelSet> = Vec::new();
        let mut costs: Vec<usize> = Vec::new();
        let mut of = vec![None; layout.vars.len()];
        let mut spent = 0usize;
        for (k, var) in layout.vars.iter().enumerate() {
            if !wanted[k] || var.is_str {
                continue;
            }
            let format = var.format.as_ref().and_then(|f| layout.formats.get(f).map(|o| (f, o)));
            // The codes recoded, each once: a record that one recode sends
            // to a letter (or `.`) is not changed by a later one, unless a
            // statement in between sets the variable to that code again.
            let mut recoded: Vec<(f64, u8)> = Vec::new();
            let mut done: HashSet<u64> = HashSet::new();
            for step in &self.steps[k] {
                match step {
                    Step::Recode(r) => recoded.extend(r.codes.iter().filter(|&&(x, _)| done.insert(code_key(x)))),
                    Step::Set { value: Const::Num(v), .. } => {
                        done.remove(&code_key(*v));
                    }
                    Step::Set { .. } => {}
                }
            }
            // Codes a statement after their recode sets again: a record
            // can still hold them, so they keep their own label too.
            let mut again: Vec<u64> = recoded.iter().map(|&(x, _)| code_key(x)).filter(|c| !done.contains(c)).collect();
            again.sort_unstable();
            again.dedup();
            let key = format.map(|(f, _)| (f.clone(), recoded.iter().map(|&(x, m)| (code_key(x), m)).collect::<Vec<_>>(), again.clone()));
            if let Some(&set) = key.as_ref().and_then(|key| memo.get(key)) {
                of[k] = set;
            } else {
                let original = format.map(|(_, o)| o);
                let base = match original {
                    Some((name, _)) => name.clone(),
                    None => var.name.clone(),
                };
                let labels = derived_labels(original.map_or(&[][..], |o| o.1.as_slice()), &recoded, &again);
                let set = if labels.is_empty() {
                    None
                } else {
                    let content: Vec<LabelKey> = labels.iter().map(LabelKey::of).collect();
                    let lower = base.to_ascii_lowercase();
                    let content_key = (lower.clone(), content);
                    if let Some(&set) = by_content.get(&content_key) {
                        Some(set)
                    } else {
                        let name = if !taken.contains(&lower) && (original.is_some() || !reserved.contains(&lower)) {
                            base.clone()
                        } else {
                            // A name is the base cut to fit, `_`, and a
                            // number. Per cut base and width of suffix, the
                            // names below `next_suffix` were taken or
                            // reserved, and still are, so they are not
                            // tried again.
                            let mut i = 2;
                            loop {
                                let suffix = format!("_{i}");
                                let prefix = base.chars().take(32 - suffix.len()).collect::<String>();
                                let key = (prefix.to_ascii_lowercase(), suffix.len());
                                match next_suffix.get(&key) {
                                    Some(&next) if next > i => i = next,
                                    _ => {
                                        let n = prefix + &suffix;
                                        let n_lower = n.to_ascii_lowercase();
                                        i += 1;
                                        next_suffix.insert(key, i);
                                        if !taken.contains(&n_lower) && !reserved.contains(&n_lower) {
                                            break n;
                                        }
                                    }
                                }
                            }
                        };
                        taken.insert(name.to_ascii_lowercase());
                        reserved.insert(name.to_ascii_lowercase());
                        by_content.insert(content_key, sets.len());
                        costs.push(label_cost(&labels));
                        sets.push(ValueLabelSet { name, labels });
                        Some(sets.len() - 1)
                    }
                };
                if let Some(key) = key {
                    memo.insert(key, set);
                }
                of[k] = set;
            }
            if let Some(set) = of[k] {
                spent = spent.saturating_add(costs[set]);
                if spent > allowance {
                    return Err(Error::invalid(format!(
                        "the columns read would carry more than {allowance} bytes of value labels; \
                         read fewer columns, or fewer that share a long VALUE list"
                    )));
                }
            }
        }
        Ok(Sets { sets, of })
    }
}

/// A format's name (lower case), a list of recoded codes (by
/// [`code_key`]) with the letters they become, and those of them a later
/// statement sets again: what a variable's set follows from.
type SetKey = (String, Vec<(u64, u8)>, Vec<u64>);

/// Codes a recode sends to one letter: the letter, each code with its
/// text, and the codes' keys.
type Moved = (u8, Vec<(f64, String)>, HashSet<u64>);

/// A variable's value labels: those of its format, `original`, with each
/// code a recode sends to a letter moved to that letter (its text joined
/// with others sent there), and each sent to `.` dropped. A code in
/// `again`, which a later statement sets again, keeps its label as well.
///
/// Only the labels kept are copied: [`label_cost`] charges those, and
/// copying the dropped ones too let many variables that each drop one
/// long label copy it once each.
fn derived_labels(original: &[ValueLabel], recoded: &[(f64, u8)], again: &[u64]) -> Vec<ValueLabel> {
    if recoded.is_empty() {
        return original.to_vec();
    }
    let mut texts: HashMap<u64, &str> = HashMap::new();
    for l in original.iter().filter(|l| l.missing == 0) {
        texts.entry(code_key(l.value)).or_insert(&l.text);
    }
    // Per letter: the codes sent to it with their texts, and their keys.
    let mut moved: Vec<Moved> = Vec::new();
    for &(x, m) in recoded {
        if m == SYSTEM || m == UNDERSCORE {
            continue;
        }
        let text = || texts.get(&code_key(x)).map_or_else(|| number_text(x), |t| t.to_string());
        match moved.iter_mut().find(|e| e.0 == m) {
            Some(e) => {
                if e.2.insert(code_key(x)) {
                    e.1.push((x, text()));
                }
            }
            None => moved.push((m, vec![(x, text())], HashSet::from([code_key(x)]))),
        }
    }
    let recoded_keys: HashSet<u64> = recoded.iter().map(|&(x, _)| code_key(x)).collect();
    let again: HashSet<u64> = again.iter().copied().collect();
    let mut labels: Vec<ValueLabel> = original
        .iter()
        .filter(|l| l.missing != 0 || !recoded_keys.contains(&code_key(l.value)) || again.contains(&code_key(l.value)))
        .cloned()
        .collect();
    for (m, mut texts, _) in moved {
        texts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut text: Vec<String> = labels.iter().filter(|l| l.missing == m).map(|l| l.text.clone()).collect();
        text.extend(texts.into_iter().map(|t| t.1));
        labels.retain(|l| l.missing != m);
        labels.push(ValueLabel { value: f64::NAN, missing: m, text: text.join(" / ") });
    }
    labels
}

struct Sets {
    sets: Vec<ValueLabelSet>,
    /// Per variable, its set in `sets`.
    of: Vec<Option<usize>>,
}

/// A value label, comparable.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct LabelKey(u64, u8, String);

impl LabelKey {
    fn of(l: &ValueLabel) -> Self {
        LabelKey(if l.missing == 0 { l.value.to_bits() } else { 0 }, l.missing, l.text.clone())
    }
}

fn number_text(x: f64) -> String {
    // Every digit of a whole number, however large (`{}` would round
    // past 2^53 to the shortest text that reads back), and 0 for -0.
    if x.fract() == 0.0 {
        format!("{:.0}", x + 0.0)
    } else {
        format!("{x}")
    }
}

/// SAS's order: every missing value is below every number, and `._` is
/// below `.`, which is below `.a` to `.z`.
fn order(a: (f64, u8), b: (f64, u8)) -> std::cmp::Ordering {
    let rank = |c: u8| if c == UNDERSCORE { 0 } else { c };
    match (a.1, b.1) {
        // `+ 0.0` makes -0 equal to 0, as in recodes.
        (0, 0) => (a.0 + 0.0).total_cmp(&(b.0 + 0.0)),
        (0, _) => std::cmp::Ordering::Greater,
        (_, 0) => std::cmp::Ordering::Less,
        (x, y) => rank(x).cmp(&rank(y)),
    }
}

/// Per numeric variable: what the values need of a storage type.
#[derive(Debug, Clone, Copy)]
struct Stats {
    any: bool,
    /// Whether any value is `.a` to `.z`.
    letters: bool,
    integer: bool,
    min: f64,
    max: f64,
}

impl Default for Stats {
    fn default() -> Self {
        Stats { any: false, letters: false, integer: true, min: 0.0, max: 0.0 }
    }
}

impl Stats {
    fn add(&mut self, v: f64, code: u8) {
        if code != NOT_MISSING {
            self.letters |= code > SYSTEM;
            return;
        }
        if !self.any {
            (self.min, self.max) = (v, v);
            self.any = true;
        }
        self.integer &= v.fract() == 0.0;
        self.min = self.min.min(v);
        self.max = self.max.max(v);
    }

    fn storage(&self) -> StorageType {
        let within = |lo: f64, hi: f64| self.min >= lo && self.max <= hi;
        if !self.any {
            StorageType::Byte
        } else if !self.integer {
            StorageType::Double
        } else if within(-127.0, 100.0) {
            StorageType::Byte
        } else if within(-32_767.0, 32_740.0) {
            StorageType::Int
        } else if within(-2_147_483_647.0, 2_147_483_620.0) {
            StorageType::Long
        } else {
            StorageType::Double
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saturated_cost_is_over_the_allowance() {
        assert!(usize::MAX > work_allowance(usize::MAX));
        assert!(usize::MAX > label_allowance(usize::MAX));
    }

    #[test]
    fn tokens() {
        let s = plain_statements("/* c */ * x; y ;\r\nVALUE a -1='it''s; ok' 2=\"b\";\nFORMAT v fmt. w 8.2;").unwrap();
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].toks, vec![Tok::Word("y".into())]);
        assert_eq!(s[1].toks, vec![Tok::Word("VALUE".into()), Tok::Word("a".into()), Tok::Sym("-".into()), Tok::Num("1".into()), Tok::Sym("=".into()), Tok::Str("it's; ok".into()), Tok::Num("2".into()), Tok::Sym("=".into()), Tok::Str("b".into())]);
        assert_eq!(s[1].loc.line, 2);
        assert_eq!(s[2].toks[2], Tok::Word("fmt".into()));
        assert_eq!(s[2].toks[3], Tok::Missing(SYSTEM));
        assert_eq!(s[2].toks[5], Tok::Num("8.2".into()));
    }

    #[test]
    fn missing_tokens() {
        let s = plain_statements("x = .A; y = .; z = .5;").unwrap();
        assert_eq!(s[0].toks[2], Tok::Missing(2));
        assert_eq!(s[1].toks[2], Tok::Missing(SYSTEM));
        assert_eq!(s[2].toks[2], Tok::Num(".5".into()));
    }

    #[test]
    fn numbers() {
        assert_eq!(parse_number(b""), (0.0, SYSTEM, false));
        assert_eq!(parse_number(b"."), (0.0, SYSTEM, false));
        assert_eq!(parse_number(b"-12"), (-12.0, NOT_MISSING, false));
        assert_eq!(parse_number(b"1.5e2"), (150.0, NOT_MISSING, false));
        assert_eq!(parse_number(b"OOO0"), (0.0, SYSTEM, true));
        assert_eq!(parse_number(b"inf"), (0.0, SYSTEM, true));
    }

    /// The fast path for digits gives the same bits as `str::parse`.
    #[test]
    fn digits_parse_exactly() {
        let slow = |s: &str| s.parse::<f64>().unwrap().to_bits();
        for s in ["0", "7", "007", "98", "000000000000000", "999999999999999", "123456789012345", "9007199254740991"] {
            let (v, code, bad) = parse_number(s.as_bytes());
            assert_eq!((v.to_bits(), code, bad), (slow(s), NOT_MISSING, false), "{s}");
        }
        // Signs, points and exponents still go through `parse`.
        assert_eq!(parse_number(b"-0").0.to_bits(), (-0.0f64).to_bits());
        assert_eq!(parse_number(b"+5"), (5.0, NOT_MISSING, false));
        assert_eq!(parse_number(b".5"), (0.5, NOT_MISSING, false));
        assert_eq!(parse_number(b"1e3"), (1000.0, NOT_MISSING, false));
        assert_eq!(parse_number(b"12345678901234567890"), (12345678901234567890.0, NOT_MISSING, false));
    }

    #[test]
    fn missing_order() {
        use std::cmp::Ordering::*;
        assert_eq!(order((0.0, SYSTEM), (-1e300, 0)), Less);
        assert_eq!(order((0.0, SYSTEM), (0.0, 2)), Less);
        assert_eq!(order((3.0, 0), (3.0, 0)), Equal);
    }

    /// [`Lengths`] counts the bytes of a range of columns over records
    /// as summing each record's share would, for long and short records.
    #[test]
    fn lengths_count_bytes() {
        let mut seed = 7u64;
        let mut next = |m: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % m
        };
        for _ in 0..200 {
            let mut start = 0;
            let recs: Vec<Rec> = (0..next(40))
                .map(|i| {
                    let len = if next(4) == 0 { 65530 + next(20) } else { next(30) };
                    let r = Rec { start, end: start + len, number: i + 1 };
                    start += len + 1;
                    r
                })
                .collect();
            let lens = Lengths::new(&recs);
            assert_eq!(lens.rows(), recs.len());
            for _ in 0..20 {
                let a = 1 + next(65560);
                let b = a + next(40);
                let want: usize = recs.iter().map(|r| (r.end - r.start).min(b).saturating_sub(a - 1)).sum();
                assert_eq!(lens.bytes(a, b), want, "{a}-{b}");
            }
        }
    }

    #[test]
    fn whole_numbers_print_whole() {
        assert_eq!(number_text(9223372036854774784.0), "9223372036854774784");
        assert_eq!(number_text(1e20), "100000000000000000000");
        assert_eq!(number_text(-0.0), "0");
        assert_eq!(number_text(-9223372036854775808.0), "-9223372036854775808");
        assert_eq!(number_text(9223372036854777856.0), "9223372036854777856");
        assert_eq!(number_text(1.5), "1.5");
    }
}
