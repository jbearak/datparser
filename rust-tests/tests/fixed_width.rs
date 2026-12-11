//! Fixed-width text read through SAS setup files (plan 0009). The setups
//! and data are written here; what they should give follows from the
//! setup text and SAS's rules for column input, record selection and
//! missing values, written into each test.
//!
//! Ported from dta-parser's `crates/dta/tests/fixed_width.rs` (at commit
//! fe8f110), which read the same setups through a release 118 file; these
//! read the in-memory `FixedWidth` that R's datparser reads.

use fixed_width::{missing, FixedWidth, FixedWidthSetup, Recodes, StorageType, ValueLabelSet, WarningKind};

/// A variable's values: per row, a number and its missing code, or a
/// string.
enum Col {
    Numbers(Vec<(f64, u8)>),
    Strings(Vec<String>),
}

struct Got {
    names: Vec<String>,
    storage: Vec<StorageType>,
    labels: Vec<String>,
    /// Per variable, the name of its value label set, or empty.
    set_of: Vec<String>,
    nrows: usize,
    columns: Vec<Col>,
    /// The value label sets the variables use, each once, in the order
    /// the variables first use them.
    sets: Vec<ValueLabelSet>,
    warnings: Vec<(WarningKind, String)>,
}

impl Got {
    fn k(&self, name: &str) -> usize {
        self.names.iter().position(|n| n == name).unwrap_or_else(|| panic!("no {name} in {:?}", self.names))
    }

    /// Values of a numeric variable: `Ok(number)` or `Err(missing code)`.
    fn nums(&self, name: &str) -> Vec<Result<f64, u8>> {
        match &self.columns[self.k(name)] {
            Col::Numbers(numbers) => numbers.iter().map(|&(v, m)| if m == 0 { Ok(v) } else { Err(m) }).collect(),
            Col::Strings(_) => panic!("{name} is not numeric"),
        }
    }

    fn strs(&self, name: &str) -> Vec<String> {
        match &self.columns[self.k(name)] {
            Col::Strings(strings) => strings.clone(),
            Col::Numbers(_) => panic!("{name} is not a string"),
        }
    }

    fn is_string(&self, name: &str) -> bool {
        matches!(self.columns[self.k(name)], Col::Strings(_))
    }

    fn storage(&self, name: &str) -> StorageType {
        self.storage[self.k(name)]
    }

    fn label(&self, name: &str) -> &str {
        &self.labels[self.k(name)]
    }

    /// The value labels of a variable: (value or missing code, text).
    fn value_labels(&self, name: &str) -> Vec<(String, String)> {
        let set = &self.set_of[self.k(name)];
        let set = self.sets.iter().find(|s| &s.name == set).unwrap_or_else(|| panic!("{name} has no set"));
        let mut out: Vec<(String, String)> = set
            .labels
            .iter()
            .map(|l| (if l.missing == 0 { format!("{}", l.value) } else { missing::name(l.missing).unwrap() }, l.text.clone()))
            .collect();
        out.sort();
        out
    }

    fn kinds(&self) -> Vec<WarningKind> {
        self.warnings.iter().map(|w| w.0).collect()
    }
}

fn read(setup: &str, data: &str, recodes: Recodes) -> Got {
    try_read(setup, data.as_bytes(), recodes).unwrap()
}

fn try_read(setup: &str, data: &[u8], recodes: Recodes) -> fixed_width::Result<Got> {
    try_read_files(&[setup], data, recodes, true)
}

/// A setup given as several files, and whether commented-out formats are
/// read.
fn try_read_files(setups: &[&str], data: &[u8], recodes: Recodes, commented_formats: bool) -> fixed_width::Result<Got> {
    let setups: Vec<&[u8]> = setups.iter().map(|s| s.as_bytes()).collect();
    try_read_bytes(&setups, data, recodes, commented_formats)
}

/// Read every variable, as R's datparser does with no `col_select`.
fn try_read_bytes(setups: &[&[u8]], data: &[u8], recodes: Recodes, commented_formats: bool) -> fixed_width::Result<Got> {
    got(FixedWidthSetup::parse(setups, commented_formats)?, data, recodes)
}

/// Read with commented-out recodes (`parse_with`), formats read too.
fn try_read_commented(setups: &[&str], data: &str, recodes: Recodes) -> fixed_width::Result<Got> {
    let setups: Vec<&[u8]> = setups.iter().map(|s| s.as_bytes()).collect();
    got(FixedWidthSetup::parse_with(&setups, true, true)?, data.as_bytes(), recodes)
}

fn read_commented(setup: &str, data: &str, recodes: Recodes) -> Got {
    try_read_commented(&[setup], data, recodes).unwrap()
}

fn got(setup: FixedWidthSetup, data: &[u8], recodes: Recodes) -> fixed_width::Result<Got> {
    let (fw, warnings) = FixedWidth::read(setup, data.into(), recodes, None)?;
    let ks = 0..fw.ncols();
    let mut sets: Vec<ValueLabelSet> = Vec::new();
    for set in ks.clone().filter_map(|k| fw.value_labels(k)) {
        if !sets.iter().any(|s| s.name == set.name) {
            sets.push(set.clone());
        }
    }
    let rows = 0..fw.nrows();
    Ok(Got {
        names: ks.clone().map(|k| fw.name(k).to_string()).collect(),
        storage: ks.clone().map(|k| fw.storage(k)).collect(),
        labels: ks.clone().map(|k| fw.label(k).to_string()).collect(),
        set_of: ks.clone().map(|k| fw.value_labels(k).map_or(String::new(), |s| s.name.clone())).collect(),
        nrows: fw.nrows(),
        columns: ks
            .map(|k| {
                if fw.is_string(k) {
                    Col::Strings(rows.clone().map(|row| fw.string(row, k).to_string()).collect())
                } else {
                    Col::Numbers(rows.clone().map(|row| fw.number(row, k)).collect())
                }
            })
            .collect(),
        sets,
        warnings: warnings.into_iter().map(|w| (w.kind, w.message)).collect(),
    })
}

fn err(setup: &str, data: &str) -> String {
    match try_read(setup, data.as_bytes(), Recodes::Setup) {
        Ok(_) => panic!("expected an error"),
        Err(e) => e.message,
    }
}

const M: u8 = 1; // `.`
const A: u8 = 2; // `.a`
const B: u8 = 3; // `.b`

/// A setup in the style CDC publishes: header comment, libname, formats,
/// an unnamed DATA step, INPUT, LABEL, recodes, FORMAT, RUN.
const CDC: &str = "/*----------------------------------------\r
 | SAS SETUP FILE: a test; with \"quotes\" and 'apostrophes'\r
 |---------------------------------------*/\r
\r
* DEFINING THE PATH;\r
libname \"data-file-path\";\r
\r
PROC FORMAT;\r
  VALUE sexf     1='(1) Boy' 2='(2) Girl' ;\r
  VALUE kidsf    0='(0) None' 98='(98) DK' 99='(99) Not ascertained' ;\r
  VALUE notef    1='(1) It''s; fine' -1='(-1) Before' ;\r
*/\r
\r
* SAS DATA, INFILE, INPUT STATEMENTS;\r
DATA ;\r
INFILE \"c:\\temp\\x.dat\" LRECL=12;\r
INPUT\r
\tID 1-3\t\tSEX 4\r
  KIDS 5-6   /*blank 7-7*/ NOTE 8-9\r
  NAME $ 10-12 ;\r
\r
* SAS LABEL STATEMENT;\r
LABEL\r
   ID   = 'Case number'\r
   SEX  = \"R's sex\"\r
   KIDS 'Number of kids'\r
   ;\r
\r
IF (KIDS = 98 OR KIDS = 99) THEN KIDS = .;\r
\r
FORMAT SEX sexf. KIDS kidsf. NOTE notef. ;\r
RUN ;\r
";

const CDC_DATA: &str = "0011 2  1Ann\r\n002298 -1Bo \r\n003199  0   \r\n004 99      \r\n";

#[test]
fn reads_a_cdc_style_setup() {
    let g = read(CDC, CDC_DATA, Recodes::Setup);
    assert_eq!(g.names, ["ID", "SEX", "KIDS", "NOTE", "NAME"]);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
    assert_eq!(g.nums("ID"), [Ok(1.0), Ok(2.0), Ok(3.0), Ok(4.0)]);
    assert_eq!(g.nums("SEX"), [Ok(1.0), Ok(2.0), Ok(1.0), Err(M)]);
    assert_eq!(g.nums("KIDS"), [Ok(2.0), Err(M), Err(M), Err(M)]);
    assert_eq!(g.nums("NOTE"), [Ok(1.0), Ok(-1.0), Ok(0.0), Err(M)]);
    assert_eq!(g.strs("NAME"), ["Ann", "Bo", "", ""]);
    assert_eq!(g.label("ID"), "Case number");
    assert_eq!(g.label("SEX"), "R's sex");
    assert_eq!(g.label("KIDS"), "Number of kids");
    assert_eq!(g.label("NOTE"), "");
    assert_eq!(g.value_labels("NOTE"), [("-1".into(), "(-1) Before".into()), ("1".into(), "(1) It's; fine".into())]);
    // The recoded codes lose their labels: no value is 98 or 99 now.
    assert_eq!(g.value_labels("KIDS"), [("0".into(), "(0) None".into())]);
    assert_eq!(g.storage("ID"), StorageType::Byte);
    assert!(g.is_string("NAME"));
}

#[test]
fn tagged_recodes_keep_the_codes_as_letters() {
    let g = read(CDC, CDC_DATA, Recodes::Tagged);
    assert_eq!(g.nums("KIDS"), [Ok(2.0), Err(A), Err(B), Err(B)]);
    assert_eq!(
        g.value_labels("KIDS"),
        [(".a".into(), "(98) DK".into()), (".b".into(), "(99) Not ascertained".into()), ("0".into(), "(0) None".into())]
    );
    assert_eq!(g.set_of[g.k("KIDS")], "kidsf");
}

#[test]
fn recodes_none_keeps_the_codes() {
    let g = read(CDC, CDC_DATA, Recodes::None);
    assert_eq!(g.nums("KIDS"), [Ok(2.0), Ok(98.0), Ok(99.0), Ok(99.0)]);
    assert_eq!(g.value_labels("KIDS").len(), 3);
}

#[test]
fn letters_follow_the_setup_and_skip_its_own() {
    let setup = "DATA; INPUT A 1-2 B 3-4;
        IF B = 97 THEN B = .A;
        IF (B = 99 OR B = 98) THEN B = .;
        IF A = 9 THEN A = .;
        PROC FORMAT; VALUE bf 97='Refused' 98='DK';
        DATA; FORMAT B bf.;";
    let data = "0997\n0999\n0998\n0101\n";
    let g = read(setup, data, Recodes::Tagged);
    // .a is the setup's; 99 is named first, so it takes .b, then 98 .c.
    assert_eq!(g.nums("B"), [Err(A), Err(B), Err(4), Ok(1.0)]);
    assert_eq!(
        g.value_labels("B"),
        [(".a".into(), "Refused".into()), (".b".into(), "99".into()), (".c".into(), "DK".into())]
    );
    // A recoded variable with no format gets a set named after it.
    assert_eq!(g.nums("A"), [Err(A), Err(A), Err(A), Ok(1.0)]);
    assert_eq!(g.set_of[g.k("A")], "A");
    assert_eq!(g.value_labels("A"), [(".a".into(), "9".into())]);

    let g = read(setup, data, Recodes::Setup);
    // Setup mode: .A as written, with its label; `.` for the rest.
    assert_eq!(g.nums("B"), [Err(A), Err(M), Err(M), Ok(1.0)]);
    assert_eq!(g.value_labels("B"), [(".a".into(), "Refused".into())]);
    assert_eq!(g.set_of[g.k("A")], "");
}

#[test]
fn letters_the_setup_assigns_otherwise_are_reserved_too() {
    // `.a` comes from a statement that is not a recode; 98 takes `.b`.
    let setup = "DATA; INPUT X 1-2 Y 3; IF X = 1 AND Y = 1 THEN X = .A; IF X = 98 THEN X = .;";
    let g = read(setup, "011\n98 \n", Recodes::Tagged);
    assert_eq!(g.nums("X"), [Err(A), Err(B)]);
}

#[test]
fn in_lists() {
    // `v IN (a, b ...)`, with or without commas, is `v = a OR v = b ...`,
    // so on its own variable it is a recode.
    let setup = "PROC FORMAT; VALUE f 8='DK' 9='NA';
        DATA; INPUT X 1 S $ 2-3 Y 4-5;
        IF Y IN (-1 7) OR X = 1 THEN Y = .;
        IF X IN (9, 8) THEN X = .;
        IF S IN ('zz', 'yy') THEN S = ' ';
        FORMAT X f.;";
    let data = "8zz-1\n9ab 7\n1yy 3\n2ab 5\n";
    let g = read(setup, data, Recodes::Setup);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
    assert_eq!(g.nums("X"), [Err(M), Err(M), Ok(1.0), Ok(2.0)]);
    assert_eq!(g.strs("S"), ["", "ab", "", "ab"]);
    assert_eq!(g.nums("Y"), [Err(M), Err(M), Err(M), Ok(5.0)]);
    let t = read(setup, data, Recodes::Tagged);
    assert_eq!(t.nums("X"), [Err(B), Err(A), Ok(1.0), Ok(2.0)]);
    assert_eq!(t.value_labels("X"), [(".a".into(), "NA".into()), (".b".into(), "DK".into())]);
    let none = read(setup, data, Recodes::None);
    assert_eq!(none.nums("X"), [Ok(8.0), Ok(9.0), Ok(1.0), Ok(2.0)]);
    // Y's rule tests X too, so it is not a recode and runs under "none".
    assert_eq!(none.nums("Y"), g.nums("Y"));
    // `NOT IN`, a range, an empty list and a list without parentheses
    // are skipped.
    for cond in ["X NOT IN (8)", "X IN (1:9)", "X IN ()", "X IN 8", "X IN (1-8)", "X IN (1 -8)"] {
        let g = read(&format!("DATA; INPUT X 1; IF {cond} THEN X = .;"), "8\n", Recodes::Setup);
        assert_eq!(g.nums("X"), [Ok(8.0)], "{cond}");
        assert_eq!(g.kinds(), [WarningKind::SkippedStatement], "{cond}");
    }
}

#[test]
fn codes_sent_to_one_letter_share_it() {
    let setup = "PROC FORMAT; VALUE f 8='DK' 9='NA';
        DATA; INPUT X 1; IF X = 9 OR X = 8 THEN X = .D; FORMAT X f.;";
    let g = read(setup, "8\n9\n1\n", Recodes::Tagged);
    assert_eq!(g.nums("X"), [Err(5), Err(5), Ok(1.0)]);
    assert_eq!(g.value_labels("X"), [(".d".into(), "DK / NA".into())]);
}

#[test]
fn more_than_26_letters_is_an_error() {
    let codes: Vec<String> = (1..=27).map(|i| format!("X = {i}")).collect();
    let setup = format!("DATA; INPUT X 1-2; IF {} THEN X = .;", codes.join(" OR "));
    let e = try_read(&setup, b"01\n", Recodes::Tagged).err().unwrap();
    assert!(e.message.contains("X recodes more codes"), "{}", e.message);
    assert!(try_read(&setup, b"01\n", Recodes::Setup).is_ok());
}

#[test]
fn derived_sets_are_shared_and_named() {
    let setup = "PROC FORMAT; VALUE yn 1='Yes' 2='No' 8='DK' 9='NA';
        DATA; INPUT A 1 B 2 C 3 D 4;
        IF (B = 8 OR B = 9) THEN B = .;
        IF (C = 8 OR C = 9) THEN C = .;
        IF D = 9 THEN D = .;
        FORMAT A B C D yn.;";
    let g = read(setup, "1289\n", Recodes::Setup);
    assert_eq!(g.set_of, ["yn", "yn_2", "yn_2", "yn_3"]);
    assert_eq!(g.value_labels("A").len(), 4);
    assert_eq!(g.value_labels("B"), [("1".into(), "Yes".into()), ("2".into(), "No".into())]);
    assert_eq!(g.value_labels("D").len(), 3);
    assert_eq!(g.sets.len(), 3);
}

#[test]
fn a_set_named_like_a_variable_is_not_taken() {
    // X has no format but needs labels for its letter; a VALUE named x
    // exists (unused), so X's set takes the next free name.
    let setup = "PROC FORMAT; VALUE x 1='one'; DATA; INPUT X 1; IF X = 9 THEN X = .;";
    let g = read(setup, "9\n", Recodes::Tagged);
    assert_eq!(g.set_of, ["X_2"]);
}

#[test]
fn a_label_followed_by_a_key_with_no_space() {
    // CDC's 1973 setup: 24='(20) Subfecund'33='(30) Fecund'.
    let setup = "PROC FORMAT; VALUE f 24='(20) Subfecund'33='(30) Fecund'; DATA; INPUT X 1-2; FORMAT X f.;";
    let g = read(setup, "33\n", Recodes::Setup);
    assert_eq!(g.value_labels("X"), [("24".into(), "(20) Subfecund".into()), ("33".into(), "(30) Fecund".into())]);
}

#[test]
fn derived_set_names_skip_taken_names_and_fit_32_characters() {
    // yn_2 is a VALUE of its own, so B's derived set takes yn_3.
    let setup = "PROC FORMAT; VALUE yn 1='Yes' 9='NA'; VALUE yn_2 1='One';
        DATA; INPUT A 1 B 2 C 3; IF B = 9 THEN B = .; FORMAT A yn. B yn. C yn_2.;";
    let g = read(setup, "199\n", Recodes::Setup);
    assert_eq!(g.set_of, ["yn", "yn_3", "yn_2"]);
    // A 32-character format name is shortened to fit its suffix.
    let long = "f".repeat(32);
    let setup = format!("PROC FORMAT; VALUE {long} 1='Yes' 9='NA'; DATA; INPUT A 1 B 2; IF B = 9 THEN B = .; FORMAT A B {long}.;");
    let g = read(&setup, "19\n", Recodes::Setup);
    assert_eq!(g.set_of, [long.clone(), format!("{}_2", "f".repeat(30))]);
}

#[test]
fn record_type_selection() {
    let setup = "DATA; INFILE 'x' LRECL=5;
        INPUT rec_type 1 @;
        if rec_type<5 then delete;
        else input ID 2-3 V 4-5;";
    let data = "1aaaa\n50102\n60203\n 0304\n";
    let g = read(setup, data, Recodes::Setup);
    assert_eq!(g.names, ["rec_type", "ID", "V"]);
    assert_eq!(g.nums("ID"), [Ok(1.0), Ok(2.0)]);
    // A blank type is missing, below every number, so `<5` drops it.
    for (cond, kept) in [
        ("rec_type>4", 2),
        ("rec_type=5", 3),
        ("rec_type ne 5", 1),
        ("rec_type^=5", 1),
        ("rec_type<=5", 1),
        ("rec_type GE 6", 3),
        ("rec_type > 0", 1),
        ("rec_type = .", 3),
        ("(rec_type=1 or rec_type=6) and rec_type>0", 2),
    ] {
        let s = setup.replace("rec_type<5", cond);
        let g = try_read(&s, data.as_bytes(), Recodes::Setup).unwrap();
        assert_eq!(g.nrows, kept, "{cond}");
    }
    // AND binds tighter than OR.
    let s = setup.replace("rec_type<5", "rec_type=1 or rec_type=5 and rec_type=6");
    assert_eq!(try_read(&s, data.as_bytes(), Recodes::Setup).unwrap().nrows, 3);
}

#[test]
fn fixed_records_without_line_breaks() {
    let setup = "DATA; INFILE 'x' recfm=f lrecl=4; INPUT A 1-2 B 3-4;";
    let g = read(setup, "0102030405  ", Recodes::Setup);
    assert_eq!(g.nums("A"), [Ok(1.0), Ok(3.0), Ok(5.0)]);
    assert_eq!(g.nums("B"), [Ok(2.0), Ok(4.0), Err(M)]);
    let e = err(setup, "01020");
    assert!(e.contains("1 bytes are left over"), "{e}");
}

#[test]
fn lines_and_lrecl() {
    // LF and CRLF; a last line without a break; LRECL cuts longer lines;
    // short lines read blank, with a warning.
    let setup = "DATA; INFILE 'x' LRECL=4; INPUT A 1-2 B 3-4;";
    let g = read(setup, "0102xx\r\n03\n0506", Recodes::Setup);
    assert_eq!(g.nums("A"), [Ok(1.0), Ok(3.0), Ok(5.0)]);
    assert_eq!(g.nums("B"), [Ok(2.0), Err(M), Ok(6.0)]);
    assert_eq!(g.kinds(), [WarningKind::ShortRecords]);
    assert!(g.warnings[0].1.starts_with("1 records are shorter than the columns INPUT reads from them, up to column 4;"));
    // An empty last line is not a record.
    assert_eq!(read(setup, "0102\n", Recodes::Setup).nums("A").len(), 1);
}

#[test]
fn fields_that_are_not_numbers() {
    let setup = "DATA; INPUT A 1-3;";
    let g = read(setup, " 1 \n.  \nx1 \n-2 \n1.5\n", Recodes::Setup);
    assert_eq!(g.nums("A"), [Ok(1.0), Err(M), Err(M), Ok(-2.0), Ok(1.5)]);
    assert_eq!(g.kinds(), [WarningKind::NotANumber]);
    assert!(g.warnings[0].1.contains("A: 1 values are not numbers"));
    assert!(g.warnings[0].1.contains("record 3 of the data file"));
    // Record numbers are the data file's, also when records are dropped.
    let g = read("DATA; INPUT T 1 @; IF T = 1 THEN DELETE; ELSE INPUT A 2;", "1x\n2y\n", Recodes::Setup);
    assert!(g.warnings[0].1.contains("record 2 of the data file"), "{:?}", g.warnings);
    // A record deleted because a field that is not a number read as `.`
    // warns: its value is not in any column to warn about.
    let g = read("DATA; INPUT X 1; IF X = . THEN DELETE;", "?\n1\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(1.0)]);
    assert_eq!(g.kinds(), [WarningKind::NotANumber], "{:?}", g.warnings);
    assert!(g.warnings[0].1.contains("1 records were deleted") && g.warnings[0].1.contains("record 1 of"), "{:?}", g.warnings);
    // Only the statement that deleted the record counts: here it read Y.
    let g = read("DATA; INPUT X 1 Y 2; IF X = 1 THEN DELETE; IF Y = 1 THEN DELETE;", "?1\n22\n", Recodes::Setup);
    assert_eq!(g.nums("Y"), [Ok(2.0)]);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
    // A `.` in the data is a number's missing value, not a bad field.
    let g = read("DATA; INPUT X 1; IF X = . THEN DELETE;", ".\n1\n", Recodes::Setup);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
}

#[test]
fn storage_types() {
    let setup = "DATA; INPUT A 1-6;";
    for (values, storage) in [
        ("100\n-127\n", StorageType::Byte),
        ("101\n", StorageType::Int),
        ("32740\n", StorageType::Int),
        ("32741\n", StorageType::Long),
        ("-32768\n", StorageType::Long),
        ("1.5\n", StorageType::Double),
        ("\n", StorageType::Byte),
    ] {
        assert_eq!(read(setup, values, Recodes::Setup).storage("A"), storage, "{values}");
    }
    // The type follows the values after the recodes.
    let setup = "DATA; INPUT A 1-3; IF A = 999 THEN A = .;";
    assert_eq!(read(setup, "1\n999\n", Recodes::Setup).storage("A"), StorageType::Byte);
    assert_eq!(read(setup, "1\n999\n", Recodes::None).storage("A"), StorageType::Int);
}

#[test]
fn repeated_names_keep_the_first_position_and_the_last_columns() {
    let setup = "DATA; INPUT A 1 B 2 A 3 FILLER 4 FILLER 4 C 5; LABEL FILLER='Blank' A 'first' A='last';";
    let g = read(setup, "12345\n", Recodes::Setup);
    assert_eq!(g.names, ["A", "B", "FILLER", "C"]);
    assert_eq!(g.nums("A"), [Ok(3.0)]);
    assert_eq!(g.label("A"), "last");
    assert_eq!(g.kinds(), [WarningKind::DuplicateName, WarningKind::DuplicateName]);
    let e = err("DATA; INPUT A 1 A $ 2;", "12\n");
    assert!(e.contains("both as a string and as a number"), "{e}");
}

#[test]
fn overlapping_columns() {
    // The same columns, and a recode over its parts: no warning.
    let g = read("DATA; INPUT rec 1 MAR 1 AB 1-2 B 2 C 3;", "735\n", Recodes::Setup);
    assert_eq!((g.nums("rec"), g.nums("MAR"), g.nums("AB")), (vec![Ok(7.0)], vec![Ok(7.0)], vec![Ok(73.0)]));
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
}

#[test]
fn ranges_that_run_into_each_other_warn() {
    // Q2 starts inside Q1, a misprint for 5-7. The warning reads both as
    // given.
    let g = read("DATA; INPUT Q1 1-4 Q2 4-7;", "1234567\n", Recodes::Setup);
    assert_eq!((g.nums("Q1"), g.nums("Q2")), (vec![Ok(1234.0)], vec![Ok(4567.0)]));
    let msg = "INPUT reads Q1 from columns 1-4 and Q2 from columns 4-7; they share column 4";
    assert_eq!(g.warnings, [(WarningKind::OverlappingColumns, msg.to_string())]);
    // Sharing several columns; several pairs, in column order.
    let g = read("DATA; INPUT C 5-8 A 1-3 B 2-6;", "12345678\n", Recodes::Setup);
    let msgs: Vec<&str> = g.warnings.iter().map(|w| w.1.as_str()).collect();
    assert_eq!(
        msgs,
        [
            "INPUT reads A from columns 1-3 and B from columns 2-6; they share columns 2-3",
            "INPUT reads B from columns 2-6 and C from columns 5-8; they share columns 5-6",
        ]
    );
    // A name read twice is checked at its last columns.
    let g = read("DATA; INPUT A 1-2 B 3-4 A 2-3;", "1234\n", Recodes::Setup);
    assert_eq!(g.kinds(), [WarningKind::DuplicateName, WarningKind::OverlappingColumns]);
    assert_eq!(g.warnings[1].1, "INPUT reads A from columns 2-3 and B from columns 3-4; they share column 3");
    let g = read("DATA; INPUT A 2-3 B 3-4 A 1-2;", "1234\n", Recodes::Setup);
    assert_eq!(g.kinds(), [WarningKind::DuplicateName]);
}

#[test]
fn the_1973_assignments() {
    // The pair CDC's 1973 setup ends its INPUT with: a fix for one
    // record's string field, then a number made from it.
    let setup = "DATA; INPUT int_id 1-4 temp_NLAMOUNT $ 5-8 ;
        if int_id=3882 then temp_NLAMOUNT='0000';
        H_FINC_NLAMOUNT=input(temp_NLAMOUNT, 4.);
        LABEL H_FINC_NLAMOUNT = 'Amount';";
    let g = read(setup, "3881  12\n3882OOO0\n3883    \n", Recodes::Setup);
    assert_eq!(g.names, ["int_id", "temp_NLAMOUNT", "H_FINC_NLAMOUNT"]);
    assert_eq!(g.strs("temp_NLAMOUNT"), ["12", "0000", ""]);
    assert_eq!(g.nums("H_FINC_NLAMOUNT"), [Ok(12.0), Ok(0.0), Err(M)]);
    assert_eq!(g.label("H_FINC_NLAMOUNT"), "Amount");
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
}

#[test]
fn unsupported_data_step_order() {
    let e = err("DATA; INPUT s $ 1-2 x 3; n = input(s, 2.); if x = 1 then s = '9';", "123\n");
    assert!(e.contains("unsupported data-step order: s is assigned after INPUT() reads it"), "{e}");
    let e = err("DATA; INPUT a 1 b 2; if a = 1 then b = 2; if b = 2 then a = 3;", "12\n");
    assert!(e.contains("the condition reads b"), "{e}");
}

#[test]
fn skipped_and_unknown() {
    let setup = "PROC FORMAT; VALUE f 1-5='low' 6='six' OTHER='rest'; VALUE $s 'a'='A';
        DATA; INPUT X 1; LENGTH y $ 8; z = x * 2; y = 1; LABEL Q='q'; FORMAT X f. Q f.;
        IF W = 1 THEN X = .; RUN; PROC PRINT; RUN;";
    let g = read(setup, "6\n", Recodes::Setup);
    assert_eq!(g.value_labels("X"), [("6".into(), "six".into())]);
    use WarningKind::*;
    let mut kinds = g.kinds();
    kinds.sort_by_key(|k| format!("{k:?}"));
    // W, and Q once though both LABEL and FORMAT name it.
    assert_eq!(
        kinds,
        [SkippedStatement, SkippedStatement, SkippedStatement, SkippedStatement, SkippedStatement, SkippedValueLabel, SkippedValueLabel, SkippedValueLabel, UnknownName, UnknownName]
    );
}

#[test]
fn length_statements() {
    // CDC's setups from 2006-2010 on end with a LENGTH of numbers, which
    // changes no value read. A string's LENGTH can cut one, so it warns.
    // `LENGTH = ...` is an assignment to a variable named LENGTH.
    let g = read("DATA; INPUT A 1 S $ 2-3 T $ 4;\nLENGTH A 3;\nLENGTH A 3 S $ 1;\nLENGTH = INPUT(T, 1.);", "1ab2\n", Recodes::Setup);
    assert_eq!(g.warnings, [(WarningKind::SkippedStatement, "skipped line 3: LENGTH A 3 S $ 1;".to_string())]);
    assert_eq!(g.strs("S"), ["ab"]);
    assert_eq!(g.nums("LENGTH"), [Ok(2.0)]);
}

#[test]
fn long_labels() {
    let long = "x".repeat(200);
    let g = read(&format!("DATA; INPUT A 1; LABEL A='{long}';"), "1\n", Recodes::Setup);
    assert_eq!(g.label("A"), long);
    // Labels are not cut: 320 bytes was the size of a release 118 file's
    // label field (ADR 0039).
    let longer = "é".repeat(200);
    let g = read(&format!("DATA; INPUT A 1; LABEL A='{longer}';"), "1\n", Recodes::Setup);
    assert_eq!(g.label("A"), longer);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
}

#[test]
fn no_records_and_errors() {
    let g = read("DATA; INPUT A 1 @; IF A > 0 THEN DELETE;", "1\n2\n", Recodes::Setup);
    assert_eq!(g.kinds(), [WarningKind::NoRecords]);
    assert!(err("PROC FORMAT;", "").contains("no INPUT"));
    assert!(err("DATA; INPUT A 1. ;", "1\n").contains("INPUT form not supported"));
    assert!(err("DATA; INPUT A 3-2;", "1\n").contains("not a range"));
    assert!(err("DATA; INPUT A 1; LABEL A 3;", "1\n").contains("not a quoted string"));
    assert!(err("DATA; INFILE 'x' RECFM=F;", "1\n").contains("RECFM=F needs LRECL"));
    assert!(err("DATA; INPUT A 1; LABEL A='x;", "1\n").contains("not closed"));
}

/// A setup in the style of CDC's 2006 to 2019 files: the PROC FORMAT step
/// and the FORMAT statement each in a block comment of their own, and a
/// header that mentions both.
const COMMENTED: &str = "/*----------------------------------------\r
 | PROC FORMAT:  creates user-defined formats; FORMAT: attaches them.\r
 | Sections for PROC FORMAT and FORMAT have been commented out.\r
 |---------------------------------------*/\r
\r
* SAS PROC FORMAT;\r
\r
/*\r
PROC FORMAT;\r
VALUE sexf 1 = 'Boy' 2 = 'Girl' ;\r
VALUE kidsf 0 = 'None' 98 = 'DK' ;\r
QUIT;\r
*/\r
\r
* SAS DATA, INFILE, INPUT STATEMENTS;\r
\r
DATA;\r
INFILE \"data-filename\" LRECL=5;\r
INPUT ID 1-2 SEX 3 KIDS 4-5 ;\r
\r
* SAS LABEL STATEMENT;\r
\r
LABEL ID = 'Case' SEX = 'Sex' KIDS = 'Kids' ;\r
\r
* SAS FORMAT STATEMENT;\r
/*\r
FORMAT\r
   SEX sexf.\r
   KIDS kidsf. ;\r
*/\r
\r
RUN ;\r
";

const COMMENTED_DATA: &str = "01100\r\n02298\r\n";

#[test]
fn commented_out_formats_are_read() {
    let g = read(COMMENTED, COMMENTED_DATA, Recodes::None);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
    assert_eq!(g.names, ["ID", "SEX", "KIDS"]);
    assert_eq!(g.nums("KIDS"), [Ok(0.0), Ok(98.0)]);
    assert_eq!(g.label("KIDS"), "Kids");
    assert_eq!(g.value_labels("SEX"), [("1".into(), "Boy".into()), ("2".into(), "Girl".into())]);
    assert_eq!(g.value_labels("KIDS"), [("0".into(), "None".into()), ("98".into(), "DK".into())]);

    // Turned off, both comments stay comments: the same values, no labels.
    let off = try_read_files(&[COMMENTED], COMMENTED_DATA.as_bytes(), Recodes::None, false).unwrap();
    assert!(off.warnings.is_empty(), "{:?}", off.warnings);
    assert_eq!(off.set_of, ["", "", ""]);
    assert!(off.sets.is_empty());
    assert_eq!(off.nums("KIDS"), g.nums("KIDS"));
    assert_eq!(off.label("KIDS"), "Kids");
}

#[test]
fn a_commented_proc_format_or_format_alone() {
    // Only the PROC FORMAT step is commented out.
    let setup = COMMENTED.replace("/*\r\nFORMAT", "FORMAT").replace("kidsf. ;\r\n*/", "kidsf. ;");
    let g = read(&setup, COMMENTED_DATA, Recodes::None);
    assert_eq!(g.value_labels("SEX").len(), 2);
    let off = try_read_files(&[&setup], COMMENTED_DATA.as_bytes(), Recodes::None, false).unwrap();
    assert_eq!(off.set_of, ["", "", ""]);
    // Only the FORMAT statement is commented out.
    let setup = COMMENTED.replace("/*\r\nPROC", "PROC").replace("QUIT;\r\n*/", "QUIT;");
    let g = read(&setup, COMMENTED_DATA, Recodes::None);
    assert_eq!(g.value_labels("KIDS").len(), 2);
    let off = try_read_files(&[&setup], COMMENTED_DATA.as_bytes(), Recodes::None, false).unwrap();
    assert_eq!(off.set_of, ["", "", ""]);
    // A step with no RUN or QUIT (CDC from 2013), ended by DATA.
    let setup = COMMENTED.replace("QUIT;\r\n", "");
    assert_eq!(read(&setup, COMMENTED_DATA, Recodes::None).value_labels("SEX").len(), 2);
}

#[test]
fn comments_that_mention_formats_stay_comments() {
    // Each would end the DATA step or fail if it were read as code.
    for comment in [
        "/* PROC FORMAT: see the codebook; */",
        "/*\r\nPROC FORMAT;\r\n*/",
        "/* PROC FORMAT; VALUE labels come from the codebook */",
        "/* FORMAT statements: below; */",
        "/* FORMAT is set below; */",
        "/* PROC FORMAT; PROC PRINT; */",
    ] {
        let setup = COMMENTED.replace("* SAS LABEL STATEMENT;", comment);
        let g = try_read(&setup, COMMENTED_DATA.as_bytes(), Recodes::None).unwrap_or_else(|e| panic!("{comment}: {e:?}"));
        assert!(g.warnings.is_empty(), "{comment}: {:?}", g.warnings);
        assert_eq!(g.label("KIDS"), "Kids", "{comment}");
        assert_eq!(g.value_labels("KIDS").len(), 2, "{comment}");
    }
    // A comment inside a statement is never read.
    let g = read("DATA; INPUT A 1 /* FORMAT A f.; */ B 2;", "12\n", Recodes::None);
    assert_eq!(g.names, ["A", "B"]);
}

/// CDC's 2002 setups come in three files: the DATA step, then LABEL, then
/// PROC FORMAT and a FORMAT statement after its RUN.
const INPUT_2002: &str = "/* The data file */\r
FILENAME datafile 'x.dat' ;\r
DATA &dataset ;\r
INFILE datafile LRECL=5;\r
INPUT\r
   ID $ 1-2   SEX 3   KIDS 4-5 ;\r
RUN;\r
";
const LABEL_2002: &str = "/* VARIABLE LABEL STATEMENT */\r
LABEL\r
 /* SECTION A */\r
    ID = \"RESPONDENT ID\"\r
    KIDS = \"NUMBER OF KIDS\"\r
    ;\r
";
const VALUE_2002: &str = "/* PROC FORMAT AND FORMAT STATEMENTS */\r
PROC FORMAT;\r
VALUE SEXF 1 = \"BOY\" 2 = \"GIRL\" ;\r
VALUE KIDSF 98 = \"DK\" ;\r
RUN;\r
\r
FORMAT\r
   SEX SEXF.   KIDS KIDSF. ;\r
RUN;\r
";

#[test]
fn a_setup_in_several_files_reads_as_one() {
    let files = try_read_files(&[INPUT_2002, LABEL_2002, VALUE_2002], COMMENTED_DATA.as_bytes(), Recodes::None, true).unwrap();
    let joined = try_read(&[INPUT_2002, LABEL_2002, VALUE_2002].concat(), COMMENTED_DATA.as_bytes(), Recodes::None).unwrap();
    assert!(files.warnings.is_empty(), "{:?}", files.warnings);
    assert!(joined.warnings.is_empty(), "{:?}", joined.warnings);
    assert_eq!(files.names, ["ID", "SEX", "KIDS"]);
    assert_eq!(files.labels, ["RESPONDENT ID", "", "NUMBER OF KIDS"]);
    assert_eq!(files.value_labels("SEX"), [("1".into(), "BOY".into()), ("2".into(), "GIRL".into())]);
    assert_eq!(files.value_labels("KIDS"), [("98".into(), "DK".into())]);
    assert_eq!(files.strs("ID"), ["01", "02"]);
    for g in [&files, &joined] {
        assert_eq!(g.labels, files.labels);
        assert_eq!(g.set_of, files.set_of);
        assert_eq!(g.sets, files.sets);
        assert_eq!(g.storage, files.storage);
        assert_eq!(g.nums("SEX"), [Ok(1.0), Ok(2.0)]);
        assert_eq!(g.nums("KIDS"), [Ok(0.0), Ok(98.0)]);
    }
    // FORMAT inside another PROC step is that step's.
    let other = VALUE_2002.replace("RUN;\r\n\r\nFORMAT", "RUN;\r\nPROC PRINT;\r\nFORMAT");
    let g = try_read_files(&[INPUT_2002, LABEL_2002, &other], COMMENTED_DATA.as_bytes(), Recodes::None, true).unwrap();
    assert_eq!(g.set_of, ["", "", ""]);
}

#[test]
fn quit_ends_a_proc_step_like_run() {
    let setup = "DATA; INPUT X 1; PROC FORMAT; VALUE f 1='one'; QUIT; FORMAT X f.;";
    let g = read(setup, "1\n2\n", Recodes::None);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
    assert_eq!(g.value_labels("X"), [("1".into(), "one".into())]);
}

#[test]
fn several_files_are_named_by_their_place() {
    // A statement ends with its file.
    let g = try_read_files(&["DATA; INPUT A 1", "B 2;"], b"12\n", Recodes::None, true).unwrap();
    assert_eq!(g.names, ["A"]);
    assert_eq!(g.warnings, [(WarningKind::SkippedStatement, "skipped file 2 line 1: B 2;".to_string())]);
    let e = try_read_files(&["DATA; INPUT A 1;", "\nLABEL A 3;"], b"1\n", Recodes::None, true).err().unwrap();
    assert_eq!(e.message, "setup file 2 line 2: LABEL A: the label is not a quoted string");
    // One file: lines only, as before.
    let e = try_read_files(&["DATA; INPUT A 1;\nLABEL A 3;"], b"1\n", Recodes::None, true).err().unwrap();
    assert_eq!(e.message, "setup line 2: LABEL A: the label is not a quoted string");
    assert!(try_read_files(&[], b"1\n", Recodes::None, true).err().unwrap().message.contains("no setup file"));
}

#[test]
fn labels_with_stray_quotes() {
    // CDC's 2011-2013 female respondent setup, and 1995-style labels
    // without `=`, which stay labels of their own: after a label on the
    // same line when they name variables, and on a line of their own.
    let setup = "DATA; INPUT SALMX1 1 RING 2 STRLOPER 3 C 4 D 5 E 6;\r
LABEL\r
   SALMX1 = \"FLAG INDICATING WHETHER \" SAME AS LAST MONTH\" WAS ORIGINAL ANSWER TO ED-6 METHHIST - JAN [INTERVIEW YR-3]\"\r
   RING = \"EA-10 R EVER USED VAGINAL CONTRACEPTIVE RING OR \"NUVARING\"?\"\r
   E 'no equals either'\r
   C = 'plain' D 'no equals'\r
   STRLOPER = \"TYPE OF STERILIZATION OPERATION \"IN EFFECT\" (RECODE)\" ;\r
";
    let g = read(setup, "123456\n", Recodes::None);
    assert_eq!(
        g.label("SALMX1"),
        "FLAG INDICATING WHETHER \" SAME AS LAST MONTH\" WAS ORIGINAL ANSWER TO ED-6 METHHIST - JAN [INTERVIEW YR-3]"
    );
    assert_eq!(g.label("RING"), "EA-10 R EVER USED VAGINAL CONTRACEPTIVE RING OR \"NUVARING\"?");
    assert_eq!(g.label("STRLOPER"), "TYPE OF STERILIZATION OPERATION \"IN EFFECT\" (RECODE)");
    assert_eq!(g.label("C"), "plain");
    assert_eq!(g.label("D"), "no equals");
    assert_eq!(g.label("E"), "no equals either");
    assert_eq!(g.warnings, []);
    // Anything else after a label is still an error: other tokens, a run
    // that ends in a word, or a run across lines.
    for bad in ["A = \"x \" B-1\" y\"", "A = \"x\" B C", "A = \"x \" B C\n\" y\""] {
        let e = err(&format!("DATA; INPUT A 1; LABEL {bad};"), "1\n");
        assert!(e.contains("is not a quoted string"), "{bad}: {e}");
    }
}

#[test]
fn value_labels_with_stray_quotes() {
    // A label that opens with a doubled quote but closes its inner quote
    // once, as in a setup meant to quote a phrase: by SAS's rules `""`
    // is an empty string and the rest of the line is not a value. Its
    // author meant the text from the first quote to the last on the
    // line, so it is read that way, with a warning, and the next value
    // keeps its own label.
    let setup = "PROC FORMAT; VALUE mf\r
 1 = \"PILL\"\r
 2 = \"\"DAY AFTER\" PILL, OR THE LIKE\"\r
 3 = 'OTHER' 4 = \"x\"\r
 5 = 'it''s \"5\"' ;\r
DATA; INPUT M 1-2;\r
FORMAT M mf.;\r
";
    let g = read(setup, " 2\n 3\n", Recodes::None);
    assert_eq!(
        g.value_labels("M"),
        [
            ("1".into(), "PILL".into()),
            ("2".into(), "\"DAY AFTER\" PILL, OR THE LIKE".into()),
            ("3".into(), "OTHER".into()),
            ("4".into(), "x".into()),
            ("5".into(), "it's \"5\"".into()),
        ]
    );
    assert_eq!(
        g.warnings,
        [(
            WarningKind::ValueLabelQuotes,
            "line 3: VALUE mf: the label of 2 has stray quotes; read to the line's last quote: \"DAY AFTER\" PILL, OR THE LIKE"
                .to_string()
        )]
    );
    // A run that ends in a word, crosses lines, or holds `=` is not one
    // label: it stays a key, skipped as before.
    for bad in ["1 = \"\"A\" B\n C\" 2 = 'y'", "1 = \"x\" A B 2 = 'y'", "1 = \"x\" A = \"y\""] {
        let g = read(&format!("PROC FORMAT; VALUE mf {bad}; DATA; INPUT M 1; FORMAT M mf.;"), "1\n", Recodes::None);
        assert!(g.kinds().iter().all(|k| *k == WarningKind::SkippedValueLabel), "{bad}: {:?}", g.warnings);
    }
    // Read past its stray quotes but skipped for its key: one warning.
    let g = read("PROC FORMAT; VALUE mf OTHER = \"\"A\" B\"; DATA; INPUT M 1; FORMAT M mf.;", "1\n", Recodes::None);
    assert_eq!(g.kinds(), [WarningKind::SkippedValueLabel]);
}

#[test]
fn a_skipped_value_label_shows_its_key_cut_short() {
    // A key of 100,000 tokens was written out whole in its warning.
    let key = "1 ".repeat(100_000);
    let g = read(&format!("PROC FORMAT; VALUE mf {key}= 'a'; DATA; INPUT M 1; FORMAT M mf.;"), "1\n", Recodes::None);
    assert_eq!(g.kinds(), [WarningKind::SkippedValueLabel]);
    assert!(g.warnings[0].1.contains("skipped the label of 1111") && g.warnings[0].1.len() < 300, "{}", g.warnings[0].1.chars().take(200).collect::<String>());
}

#[test]
fn windows_1252_text() {
    let setup = b"DATA; INPUT S $ 1-2; LABEL S='caf\xe9';";
    let g = try_read_bytes(&[setup], b"\xe9a\n", Recodes::Setup, true).unwrap();
    assert_eq!(g.label("S"), "café");
    assert_eq!(g.strs("S"), ["éa"]);
}

/// compat/fixed_width's synthetic setup and data read as asciiSetupReader
/// reads them (compat/expected/fixed_width.json, ADR 0005).
#[test]
fn matches_ascii_setup_reader() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../compat");
    let setup = std::fs::read_to_string(root.join("fixed_width/synthetic.sas")).unwrap();
    let data = std::fs::read(root.join("fixed_width/synthetic.dat")).unwrap();
    let expected: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("expected/fixed_width.json")).unwrap()).unwrap();
    let g = try_read(&setup, &data, Recodes::Setup).unwrap();
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
    let nobs = expected["nobs"].as_u64().unwrap() as usize;
    assert_eq!(g.nrows, nobs);
    let theirs = expected["variables"].as_array().unwrap();
    let mut names: Vec<&str> = theirs.iter().map(|v| v["name"].as_str().unwrap()).collect();
    let mut ours: Vec<&str> = g.names.iter().map(String::as_str).collect();
    names.sort();
    ours.sort();
    assert_eq!(ours, names);
    let alnum = |s: &str| s.chars().filter(char::is_ascii_alphanumeric).collect::<String>();
    for v in theirs {
        let name = v["name"].as_str().unwrap();
        // asciiSetupReader turns labels into column names, adding the
        // variable's name where two labels are the same.
        let (label, want) = (alnum(g.label(name)), alnum(v["label"].as_str().unwrap()));
        assert!(want == label || want == label.clone() + name, "{name}: {label} {want}");
        let values = v["values"].as_array().unwrap();
        assert_eq!(values.len(), expected["nobs"].as_u64().unwrap() as usize);
        if name == "INTVWR" {
            let got = g.strs(name);
            for (row, (x, y)) in got.iter().zip(values).enumerate() {
                assert_eq!(x.as_str(), y.as_str().unwrap_or(""), "{name} row {row}");
            }
            continue;
        }
        for (row, (x, y)) in g.nums(name).iter().zip(values).enumerate() {
            match (x, y.as_f64()) {
                (Ok(a), Some(b)) => assert!((a - b).abs() <= 1e-9 * b.abs().max(1.0), "{name} row {row}: {a} {b}"),
                (Err(1), None) => {}
                _ => panic!("{name} row {row}: ours {x:?}, asciiSetupReader {y}"),
            }
        }
        // Setup mode drops the labels of codes recoded to `.`.
        let recoded: Vec<f64> = v["recoded"].as_array().unwrap().iter().map(|c| c.as_f64().unwrap()).collect();
        let mut want: Vec<(String, String)> = v["labels"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| !recoded.contains(&p[0].as_f64().unwrap()))
            .map(|p| (format!("{}", p[0].as_f64().unwrap()), p[1].as_str().unwrap().to_string()))
            .collect();
        want.sort();
        let got = if g.set_of[g.k(name)].is_empty() { Vec::new() } else { g.value_labels(name) };
        assert_eq!(got, want, "{name}");
    }
}

/// recodes = "tagged" on the same files gives what
/// compat/fixed_width/expected_fixed_width.R makes with asciiSetupReader
/// and haven: the codes read without the recodes, each recoded code a
/// tagged NA in the order the setup lists the recodes, and its label on
/// that letter.
#[test]
fn tagged_matches_ascii_setup_reader_and_haven() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../compat");
    let setup = std::fs::read_to_string(root.join("fixed_width/synthetic.sas")).unwrap();
    let data = std::fs::read(root.join("fixed_width/synthetic.dat")).unwrap();
    let expected: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("expected/fixed_width.json")).unwrap()).unwrap();
    let g = try_read(&setup, &data, Recodes::Tagged).unwrap();
    let nobs = expected["nobs"].as_u64().unwrap() as usize;
    assert_eq!(g.nrows, nobs);
    for v in expected["variables"].as_array().unwrap() {
        let name = v["name"].as_str().unwrap();
        let Some(tagged) = v["tagged"].as_array() else { continue };
        for (row, (x, y)) in g.nums(name).iter().zip(tagged).enumerate() {
            let want = match (y.as_f64(), y["missing"].as_str()) {
                (Some(b), _) => Ok(b),
                (None, Some(m)) => Err(missing::from_name(m).unwrap()),
                (None, None) => Err(1),
            };
            match (x, want) {
                (Ok(a), Ok(b)) => assert!((a - b).abs() <= 1e-9 * b.abs().max(1.0), "{name} row {row}: {a} {b}"),
                (x, want) => assert_eq!(*x, want, "{name} row {row}"),
            }
        }
        let mut want: Vec<(String, String)> = v["tagged_labels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                let key = match p[0].as_f64() {
                    Some(c) => format!("{c}"),
                    None => p[0].as_str().unwrap().to_string(),
                };
                (key, p[1].as_str().unwrap().to_string())
            })
            .collect();
        want.sort();
        let got = if g.set_of[g.k(name)].is_empty() { Vec::new() } else { g.value_labels(name) };
        assert_eq!(got, want, "{name}");
    }
}

// ---------------------------------------------------------------------
// Commented-out missing-value recodes (`parse_with(.., true)`)

/// A setup in the style of ICPSR's, whose missing-value recodes are
/// commented out, with one live recode (of C).
const RECODES: &str = "PROC FORMAT;
  VALUE af 1='One' 9='Refused';
  VALUE bf 97='Refused' 98='DK' 99='NA';
RUN;
DATA;
INFILE 'x.dat' LRECL=10;
INPUT ID 1-2 A 3 B 4-5 C 6 D 7 E 8 F 9-10;
LABEL A = 'Ay';
FORMAT A af. B bf.;
* USER-DEFINED MISSING VALUES RECODE TO SAS SYSMIS;
/*
IF (A = 9) THEN A = .;
IF (B = 98 OR B = 99) THEN B = .;
*/
/* IF D = 7 THEN D = .A; */
* IF E = 8 THEN E = .;
/* IF F EQ -9 | F = 99 THEN F = . */
IF C = 7 THEN C = .;
RUN;
";

const RECODES_DATA: &str = "01998778-9\n02101111 1\n0309722299\n";

#[test]
fn commented_recodes_are_read_only_when_asked() {
    // Off (and through `parse`): only C's live recode.
    let off = read(RECODES, RECODES_DATA, Recodes::Setup);
    assert!(off.warnings.is_empty(), "{:?}", off.warnings);
    assert_eq!(off.nums("A"), [Ok(9.0), Ok(1.0), Ok(0.0)]);
    assert_eq!(off.nums("B"), [Ok(98.0), Ok(1.0), Ok(97.0)]);
    assert_eq!(off.nums("C"), [Err(missing::SYSTEM), Ok(1.0), Ok(2.0)]);
    assert_eq!(off.nums("F"), [Ok(-9.0), Ok(1.0), Ok(99.0)]);
    let with_false = got(FixedWidthSetup::parse_with(&[RECODES.as_bytes()], true, false).unwrap(), RECODES_DATA.as_bytes(), Recodes::Setup).unwrap();
    assert_eq!(with_false.nums("A"), off.nums("A"));

    // On: the block, the one-line block (.A), the comment statement and
    // a final rule without `;`, with negative codes, `EQ` and `|`.
    let on = read_commented(RECODES, RECODES_DATA, Recodes::Setup);
    assert!(on.warnings.is_empty(), "{:?}", on.warnings);
    let a = missing::SYSTEM;
    assert_eq!(on.nums("A"), [Err(a), Ok(1.0), Ok(0.0)]);
    assert_eq!(on.nums("B"), [Err(a), Ok(1.0), Ok(97.0)]);
    assert_eq!(on.nums("C"), [Err(a), Ok(1.0), Ok(2.0)]);
    assert_eq!(on.nums("D"), [Err(2), Ok(1.0), Ok(2.0)]);
    assert_eq!(on.nums("E"), [Err(a), Ok(1.0), Ok(2.0)]);
    assert_eq!(on.nums("F"), [Err(a), Ok(1.0), Err(a)]);
    // Labels as for live recodes: a code recoded to `.` loses its label.
    assert_eq!(on.value_labels("A"), [("1".into(), "One".into())]);
    assert_eq!(on.value_labels("B"), [("97".into(), "Refused".into())]);
    assert_eq!(on.label("A"), "Ay");

    // "tagged": letters per variable in setup order, labels on them.
    let t = read_commented(RECODES, RECODES_DATA, Recodes::Tagged);
    assert_eq!(t.nums("B"), [Err(2), Ok(1.0), Ok(97.0)]);
    assert_eq!(t.value_labels("B"), [(".a".into(), "DK".into()), (".b".into(), "NA".into()), ("97".into(), "Refused".into())]);
    assert_eq!(t.nums("A"), [Err(2), Ok(1.0), Ok(0.0)]);
    assert_eq!(t.value_labels("A"), [(".a".into(), "Refused".into()), ("1".into(), "One".into())]);

    // "none": the same as off, values and warnings.
    let none = read_commented(RECODES, RECODES_DATA, Recodes::None);
    let none_off = read(RECODES, RECODES_DATA, Recodes::None);
    for v in ["A", "B", "C", "D", "E", "F"] {
        assert_eq!(none.nums(v), none_off.nums(v), "{v}");
    }
    assert_eq!(none.warnings, none_off.warnings);
    assert_eq!(none.sets, none_off.sets);
}

/// The values of `X` in `DATA; INPUT X 1-2 Y 3; <rest>` with commented
/// recodes read, and the warnings.
fn x_with(rest: &str, data: &str) -> (Vec<Result<f64, u8>>, Vec<String>) {
    let setup = format!("DATA;\nINPUT X 1-2 Y 3;\n{rest}\n");
    let g = read_commented(&setup, data, Recodes::Setup);
    (g.nums("X"), g.warnings.into_iter().map(|w| w.1).collect())
}

#[test]
fn prose_and_other_commented_sas_stay_comments() {
    let data = "911\n";
    for rest in [
        "/* Prose: if X is 91 then X = . would be set; don't */",
        "/* If X was refused then X = .; */",
        "* If X was refused then X = .;",
        "/* IF X = 91 THEN X = 3; */",
        "/* IF X = 91 THEN DELETE; */",
        "/* IF X = 91 THEN Y = 3; IF Y = 1 THEN Y = 2; */",
        "/* CDC'S note; it's here */",
        "IF Y = 1 /* OR X = 91 */ THEN Y = .;",
        "/* ELSE IF X = 91 THEN X = .; */",
        "/* IF X = 91 THEN X = . OTHERWISE */",
    ] {
        let (x, w) = x_with(rest, data);
        assert_eq!(x, [Ok(91.0)], "{rest}");
        assert!(w.is_empty(), "{rest}: {w:?}");
    }
}

#[test]
fn a_comment_that_mixes_rules_with_anything_else_is_not_read() {
    let data = "911\n";
    for (rest, other) in [
        ("/* Example only; IF X = 91 THEN X = .; */", "`Example only;`"),
        ("/* * Example only; IF X = 91 THEN X = .; */", "`* Example only;`"),
        ("/* IF Y = 1 THEN DO; IF X = 91 THEN X = .; END; */", "`IF Y = 1 THEN DO;`"),
        ("/* IF X = 91 THEN X = .; IF X = 1 THEN X = 3; */", "`IF X = 1 THEN X = 3;`"),
        ("/* IF X = 1 THEN X = .; ELSE IF X = 91 THEN X = .; */", "`ELSE IF X = 91 THEN X = .;`"),
        // Quotes cannot pair across a `;` and hide the rule's neighbours.
        ("/* note 'a; IF X = 91 THEN X = .; b' */", "text that is not SAS"),
        // A heading with no `;` runs into the first rule; the second
        // still marks the comment as one of rules.
        ("/* Missing values:\nIF X = 91 THEN X = .;\nIF X = 92 THEN X = .; */", "`Missing values : IF X = 91 THEN X = .;`"),
    ] {
        let (x, w) = x_with(rest, data);
        assert_eq!(x, [Ok(91.0)], "{rest}");
        assert_eq!(w, [format!("line 3: skipped 1 commented missing-value rule: their comment also holds {other}")], "{rest}");
    }
}

#[test]
fn commented_rules_run_as_they_would_uncommented() {
    // An IN list, a range, AND, a test of another variable, a string set
    // to blank, and a rule that changes nothing: each is read as the live
    // reader reads it uncommented.
    let rules = "IF X IN (8, 9) THEN X = .;\nIF X >= 97 THEN X = .;\nIF X = 50 AND Y = 2 THEN X = .;\nIF Y = 3 THEN X = .B;\nIF S = 'zz' THEN S = ' ';\nIF X = . THEN X = .;\n";
    let data = "081ab\n091ab\n982ab\n502ab\n501zz\n403  \n";
    let setup = format!("DATA;\nINPUT X 1-2 Y 3 S $ 4-5;\n/*\n{rules}*/\n");
    let uncommented = format!("DATA;\nINPUT X 1-2 Y 3 S $ 4-5;\n{rules}");
    let g = read_commented(&setup, data, Recodes::Setup);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
    assert_eq!(g.nums("X"), [Err(M), Err(M), Err(M), Err(M), Ok(50.0), Err(B)]);
    assert_eq!(g.strs("S"), ["ab", "ab", "ab", "ab", "", ""]);
    let live = read(&uncommented, data, Recodes::Setup);
    assert_eq!(live.nums("X"), g.nums("X"));
    assert_eq!(live.strs("S"), g.strs("S"));
    // Under "tagged" the IN list is a recode and takes letters; the
    // others give what they set, as live ones do. `.B` is reserved, so 8
    // and 9 are `.a` and `.c`.
    let t = read_commented(&setup, data, Recodes::Tagged);
    assert_eq!(t.nums("X"), [Err(A), Err(4), Err(M), Err(M), Ok(50.0), Err(B)]);
    assert_eq!(t.nums("X"), read(&uncommented, data, Recodes::Tagged).nums("X"));
    // Under "none", no commented rule runs, recode or not.
    let none = read_commented(&setup, data, Recodes::None);
    assert_eq!(none.nums("X"), read(&setup, data, Recodes::None).nums("X"));
    assert_eq!(none.strs("S"), ["ab", "ab", "ab", "ab", "zz", ""]);
    // None of them is read or warned about by default.
    let off = read(&setup, data, Recodes::Setup);
    assert!(off.warnings.is_empty());
    assert_eq!(off.nums("X")[0], Ok(8.0));
}

#[test]
fn commented_rules_the_reader_does_not_run_are_warned_about() {
    let setup = "DATA;\nINPUT X 1-2 Y 3 S $ 4-5;\n/*\nIF Z = 9 THEN Z = .;\nIF X = 9 THEN W = .;\nIF (Z = 9) THEN X = .;\nIF X = 99 THEN X = ' ';\nIF X IN (1:9) THEN X = .;\nIF X = 'zz' THEN X = .;\n*/\n";
    let g = read_commented(setup, "991zz\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(99.0)]);
    let w: Vec<&str> = g.warnings.iter().map(|w| w.1.as_str()).collect();
    assert_eq!(
        w,
        [
            "skipped commented line 4: IF Z = 9 THEN Z = .; (it sets Z, which INPUT does not define)",
            "skipped commented line 5: IF X = 9 THEN W = .; (it sets W, which INPUT does not define)",
            "skipped commented line 6: IF ( Z = 9 ) THEN X = .; (it tests Z, which INPUT does not define)",
            "skipped commented line 7: IF X = 99 THEN X = ' '; (it sets the number X to text)",
            "skipped commented line 8: IF X IN ( 1 : 9 ) THEN X = .; (the reader does not run its condition)",
            "skipped commented line 9: IF X = 'zz' THEN X = .; (the reader does not run its condition)",
        ]
    );
    assert!(g.kinds().iter().all(|&k| k == WarningKind::SkippedStatement));
    // None of them is read or warned about by default.
    assert!(read(setup, "991zz\n", Recodes::Setup).warnings.is_empty());
}

#[test]
fn a_commented_rule_of_another_form_keeps_its_codes_beside_a_live_recode() {
    // A live recode of 9 drops nothing from a rule that is not a recode:
    // all of it still runs, before the live recode as the setup orders.
    let (x, w) = x_with("/* IF X = 9 OR X >= 97 THEN X = .A; */\nIF X = 9 THEN X = .;", "091\n981\n501\n");
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(x, [Err(A), Err(A), Ok(50.0)]);
    // Nor does it claim 9 from a later commented recode, which under
    // "tagged" keeps 9 at `.a` and 8 at `.b`.
    let setup = "DATA;\nINPUT X 1-2;\n/* IF X = 9 OR X >= 97 THEN X = .C; */\n/* IF X IN (9, 8) THEN X = .; */\n";
    let g = read_commented(setup, "08\n", Recodes::Tagged);
    assert_eq!(g.nums("X"), [Err(B)]);
    // A commented recode the order check rejects claims no code, so the
    // same recode later, where the order allows it, still runs.
    let rule = "/* IF X IN (98, 99) THEN X = .; */";
    let (x, w) = x_with(&format!("{rule}\nIF X = 1 THEN Y = .;\n{rule}"), "981\n");
    assert_eq!(x, [Err(M)]);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].starts_with("skipped commented line 3:"), "{w:?}");
    // A test of a variable an earlier statement assigns is an order the
    // reader does not run: skipped, with a warning.
    let (x, w) = x_with("IF X = 9 THEN Y = 3;\n/* IF Y = 3 THEN X = .; */", "091\n");
    assert_eq!(x, [Ok(9.0)]);
    assert_eq!(w, ["skipped commented line 4: IF Y = 3 THEN X = .; (with it, the data-step order is one the reader does not run)"]);
}

#[test]
fn commented_rules_count_only_after_the_data_steps_input() {
    let data = "911\n";
    // Before INPUT, after a PROC, and in a second DATA step before its
    // INPUT: comments, silently, even with a rule mixed in.
    for setup in [
        "DATA;\n/* IF X = 91 THEN X = .; */\nINPUT X 1-2 Y 3;\n",
        "DATA;\nINPUT X 1-2 Y 3;\nRUN;\nPROC PRINT;\n/* IF X = 91 THEN X = .; */\n/* Example; IF X = 91 THEN X = .; */\n",
        "DATA;\nINPUT X 1-2 Y 3;\nRUN;\nDATA two;\n/* IF X = 91 THEN X = .; */\n",
        "/* IF X = 91 THEN X = .; */\nDATA;\nINPUT X 1-2 Y 3;\n",
    ] {
        let g = read_commented(setup, data, Recodes::Setup);
        assert_eq!(g.nums("X"), [Ok(91.0)], "{setup}");
        assert!(g.warnings.iter().all(|w| !w.1.contains("commented")), "{setup}: {:?}", g.warnings);
    }
    // After the step's RUN, as a live IF there would run.
    let (x, _) = x_with("RUN;\n/* IF X = 91 THEN X = .; */", data);
    assert_eq!(x, [Err(missing::SYSTEM)]);
    // Any number of opening parentheses.
    let (x, w) = x_with("/* IF ((X = 91)) THEN X = .; */", data);
    assert_eq!((x, w.len()), (vec![Err(missing::SYSTEM)], 0));
}

#[test]
fn a_comment_does_not_come_between_delete_and_else_input() {
    let setup = "DATA;\nINPUT T 1 U 2 @;\nIF T < 2 THEN DELETE;\n/* IF U = 9 THEN U = .; */\nELSE INPUT X 3-4;\n";
    let g = read_commented(setup, "1999\n2909\n2199\n", Recodes::Setup);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
    assert_eq!(g.nums("U"), [Err(missing::SYSTEM), Ok(1.0)]);
    assert_eq!(g.nums("X"), [Ok(9.0), Ok(99.0)]);
    // A rule on a variable the ELSE INPUT has yet to define is skipped.
    let setup = setup.replace("U = 9 THEN U", "X = 9 THEN X");
    let g = read_commented(&setup, "1999\n2909\n2199\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(9.0), Ok(99.0)]);
    assert_eq!(g.warnings.len(), 1, "{:?}", g.warnings);
}

#[test]
fn a_commented_recode_never_makes_a_setup_fail() {
    let data = "915\n";
    // A later live condition reads X: with the commented recode, the
    // order would be one the reader does not run.
    let (x, w) = x_with("/* IF X = 91 THEN X = .; */\nIF X = 91 THEN Y = 3;", data);
    assert_eq!(x, [Ok(91.0)]);
    assert_eq!(w, ["skipped commented line 3: IF X = 91 THEN X = .; (with it, the data-step order is one the reader does not run)"]);
    // A record selection reads X.
    let setup = "DATA;\nINPUT X 1-2 Y 3;\n/* IF X = 91 THEN X = .; */\nIF X = 1 THEN DELETE;\n";
    let g = read_commented(setup, data, Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(91.0)]);
    assert_eq!(g.warnings.len(), 1, "{:?}", g.warnings);
    // INPUT() reads S before the commented recode would assign it... and
    // a variable INPUT() makes cannot be tested.
    let setup = "DATA;\nINPUT S $ 1-2 Y 3;\nN = INPUT(S, 2.);\n/* IF N = 91 THEN N = .; */\n";
    let g = read_commented(setup, data, Recodes::Setup);
    assert_eq!(g.nums("N"), [Ok(91.0)]);
    assert_eq!(g.warnings.len(), 1, "{:?}", g.warnings);
    // A live setup that fails still fails, with the error it gives alone.
    let bad = "DATA;\nINPUT X 1-2 Y 3;\nIF X = 1 THEN Y = 2;\nIF Y = 2 THEN X = 3;\n/* IF X = 91 THEN X = .; */\n";
    let alone = try_read(bad, data.as_bytes(), Recodes::Setup).err().unwrap().message;
    assert_eq!(try_read_commented(&[bad], data, Recodes::Setup).err().unwrap().message, alone);
}

#[test]
fn a_live_recode_of_the_same_code_wins() {
    let data = "911\n921\n";
    // Commented `.A` before a live `.`: the live recode's `.`.
    let (x, w) = x_with("/* IF X = 91 THEN X = .A; */\nIF X = 91 THEN X = .;", data);
    assert_eq!((x, w.len()), (vec![Err(missing::SYSTEM), Ok(92.0)], 0));
    // Between commented recodes the first mention wins; the second keeps
    // its other code.
    let (x, _) = x_with("/* IF X = 91 THEN X = .B; */\n/* IF X = 91 OR X = 92 THEN X = .C; */", data);
    assert_eq!(x, [Err(3), Err(4)]);
    // A live recode, then a live restore, then a commented duplicate: as
    // the live statements alone give.
    let (x, _) = x_with("IF X = 91 THEN X = .;\nIF X = . THEN X = 91;\n/* IF X = 91 THEN X = .; */", data);
    assert_eq!(x, [Ok(91.0), Ok(92.0)]);
    // "tagged" wastes no letter on the duplicate.
    let setup = "DATA;\nINPUT X 1-2;\n/* IF X = 91 THEN X = .; */\nIF X = 92 OR X = 91 THEN X = .;\n";
    let g = read_commented(setup, data, Recodes::Tagged);
    assert_eq!(g.nums("X"), [Err(3), Err(2)]);
}

#[test]
fn tagged_letters_take_commented_codes_in_setup_order() {
    let data = "91\n92\n93\n";
    let setup = "DATA;\nINPUT X 1-2;\n/* IF X = 93 THEN X = .; */\nIF X = 91 THEN X = .;\n/* IF X = 92 THEN X = .A; */\n";
    // Off: 91 is `.a`. On: 93 comes first; `.a` is the commented `.A`'s,
    // so 93 is `.b` and 91 `.c`.
    assert_eq!(read(setup, data, Recodes::Tagged).nums("X"), [Err(2), Ok(92.0), Ok(93.0)]);
    assert_eq!(read_commented(setup, data, Recodes::Tagged).nums("X"), [Err(4), Err(2), Err(3)]);

    // With the live codes using every letter, a commented code or letter
    // is skipped with a warning, not an error.
    let codes: Vec<String> = (10..36).map(|c| format!("X = {c}")).collect();
    let live = format!("IF {} THEN X = .;", codes.join(" OR "));
    for comment in ["/* IF X = 91 THEN X = .; */", "/* IF X = 91 THEN X = .A; */"] {
        let setup = format!("DATA;\nINPUT X 1-2;\n{live}\n{comment}\n");
        let g = read_commented(&setup, "10\n35\n91\n", Recodes::Tagged);
        assert_eq!(g.nums("X"), [Err(2), Err(27), Ok(91.0)], "{comment}");
        assert_eq!(g.warnings.len(), 1, "{comment}: {:?}", g.warnings);
        assert!(g.warnings[0].1.contains("needs more of the letters .a to .z than are left"), "{:?}", g.warnings);
        // "setup" has no letters to run out of.
        let g = read_commented(&setup, "10\n35\n91\n", Recodes::Setup);
        assert!(g.warnings.is_empty(), "{:?}", g.warnings);
        assert_ne!(g.nums("X")[2], Ok(91.0));
    }
}

#[test]
fn commented_recodes_in_a_setup_of_several_files() {
    let input = "DATA;\nINPUT X 1-2 Y 3;\n";
    let missing = "\n/* IF X = 91 THEN X = .; */\n/* IF Z = 1 THEN X = .; */\n";
    let g = try_read_commented(&[input, missing], "911\n", Recodes::Setup).unwrap();
    assert_eq!(g.nums("X"), [Err(missing::SYSTEM)]);
    assert_eq!(g.warnings.len(), 1);
    assert!(g.warnings[0].1.starts_with("skipped commented file 2 line 3: IF Z = 1"), "{:?}", g.warnings);
}

#[test]
fn commented_formats_and_recodes_are_independent() {
    // The formats are read as code with or without commented recodes; a
    // comment holding both formats and rules is read by neither.
    let setup = "/*\nPROC FORMAT; VALUE xf 9='Refused' 1='One';\n*/\nDATA;\nINPUT X 1;\n/*\nFORMAT X xf.;\n*/\n/* IF X = 9 THEN X = .; */\n";
    let on = read_commented(setup, "9\n1\n", Recodes::Tagged);
    assert_eq!(on.nums("X"), [Err(2), Ok(1.0)]);
    assert_eq!(on.value_labels("X"), [(".a".into(), "Refused".into()), ("1".into(), "One".into())]);
    let setups: Vec<&[u8]> = vec![setup.as_bytes()];
    let no_formats = got(FixedWidthSetup::parse_with(&setups, false, true).unwrap(), b"9\n1\n", Recodes::Tagged).unwrap();
    assert_eq!(no_formats.nums("X"), [Err(2), Ok(1.0)]);
    assert!(no_formats.sets.is_empty() || no_formats.value_labels("X") == [(".a".to_string(), "9".to_string())]);
    let mixed = "DATA;\nINPUT X 1;\n/*\nFORMAT X xf.;\nIF X = 9 THEN X = .;\n*/\n";
    let g = read_commented(&format!("PROC FORMAT; VALUE xf 9='Refused';\nRUN;\n{mixed}"), "9\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(9.0)]);
    assert_eq!(g.set_of, [""]);
    assert_eq!(g.warnings.len(), 1, "{:?}", g.warnings);
}

#[test]
fn review_cases_for_commented_recodes() {
    let data = "911\n";
    // A live rule that is not a recode (it has a range) does not count as
    // naming 91, so the commented .A recode of 91 stands.
    let (x, _) = x_with("/* IF X = 91 THEN X = .A; */\nIF X = 91 OR X > 95 THEN X = .;", data);
    assert_eq!(x, [Err(2)]);
    // A starred rule inside a block of formats read as code stays a
    // comment.
    let setup = "PROC FORMAT; VALUE xf 91='Refused';\nRUN;\nDATA;\nINPUT X 1-2 Y 3;\n/*\n* IF X = 91 THEN X = .;\nFORMAT X xf.;\n*/\n";
    let g = read_commented(setup, data, Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(91.0)]);
    assert_eq!(g.value_labels("X"), [("91".into(), "Refused".into())]);
    // In a second DATA step, ELSE INPUT counts as the step's INPUT.
    let setup = "DATA one;\nINPUT T 1;\nRUN;\nDATA two;\nIF T < 1 THEN DELETE;\nELSE INPUT X 2-3;\n/* IF X = 91 THEN X = .; */\n";
    let g = read_commented(setup, "191\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Err(missing::SYSTEM)]);
    // A blank for a number has its own reason.
    let (_, w) = x_with("/* IF X = 91 THEN X = ''; */", data);
    assert_eq!(w, ["skipped commented line 3: IF X = 91 THEN X = ''; (it sets the number X to text)"]);
}

// ---------------------------------------------------------------------
// Crafted setups and data: each read is right, bounded or refused, never
// wrong, slow or a crash.

#[test]
fn columns_past_the_last_a_record_may_have_are_refused() {
    // Once these wrapped, so B read the last byte of the record before.
    for setup in ["DATA; INPUT A 1-2 B 18446744073709551615;", "DATA; INPUT A 1-2 B 18446744073709551613-18446744073709551614;"] {
        let e = err(setup, "1199\n2299\n");
        assert!(e.contains("is past 4294967295"), "{e}");
    }
    let e = err("DATA; INFILE x LRECL=18446744073709551615; INPUT A 1-2;", "11\n22\n");
    assert!(e.contains("LRECL=18446744073709551615 is more than 4294967295"), "{e}");
    // The last column allowed reads blank in every record, as a column
    // past a record's end does.
    let g = read("DATA; INFILE x LRECL=4294967295; INPUT A 1-2 B 4294967295;", "1199\n2299\n", Recodes::Setup);
    assert_eq!(g.nums("A"), [Ok(11.0), Ok(22.0)]);
    assert_eq!(g.nums("B"), [Err(M), Err(M)]);
}

#[test]
fn byte_order_marks_and_carriage_returns() {
    let bom = b"\xef\xbb\xbf";
    // A setup that starts with a byte order mark reads as without one.
    let setup = [&bom[..], b"DATA; INPUT A 1-2 B 3-4;"].concat();
    let g = got(FixedWidthSetup::parse(&[&setup], true).unwrap(), b"1199\n2299\n", Recodes::Setup).unwrap();
    assert_eq!(g.nums("A"), [Ok(11.0), Ok(22.0)]);
    // A data file's is not part of its first record, also with RECFM=F.
    let data = [&bom[..], b"1199\n2299\n"].concat();
    let g = try_read("DATA; INPUT A 1-2 B 3-4;", &data, Recodes::Setup).unwrap();
    assert_eq!((g.nums("A"), g.nums("B")), (vec![Ok(11.0), Ok(22.0)], vec![Ok(99.0), Ok(99.0)]));
    let data = [&bom[..], b"11992299"].concat();
    let g = try_read("DATA; INFILE x RECFM=F LRECL=4; INPUT A 1-2 B 3-4;", &data, Recodes::Setup).unwrap();
    assert_eq!(g.nums("A"), [Ok(11.0), Ok(22.0)]);
    // Lines that end in CR alone, in a file with no LF, are records.
    let g = read("DATA; INPUT A 1-2 B 3-4;", "1199\r2299\r3399", Recodes::Setup);
    assert_eq!(g.nums("A"), [Ok(11.0), Ok(22.0), Ok(33.0)]);
    // With an LF anywhere, a CR inside a line is data.
    let g = read("DATA; INPUT A 1-2 S $ 3-5;", "11a\rb\n22cde\n", Recodes::Setup);
    assert_eq!(g.strs("S"), ["a\rb", "cde"]);
}

#[test]
fn nul_bytes_in_strings_warn() {
    let g = try_read("DATA; INPUT S $ 1-3;", b"ab\0\nabc\n\0bc\n", Recodes::Setup).unwrap();
    assert_eq!(g.kinds(), [WarningKind::NulInString]);
    assert_eq!(g.warnings[0].1, "S: 2 values hold a NUL byte, where R's strings end (the first in record 1 of the data file)");
}

/// Run `f` on a thread with a stack of 256 KiB, a fraction of what R's
/// main thread or a scan worker has.
fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new().stack_size(256 << 10).spawn(f).unwrap().join().unwrap()
}

#[test]
fn long_or_and_in_lists_do_not_nest() {
    // These once overflowed the stack, which aborts R.
    let codes: Vec<String> = (1..=100_000).map(|i| i.to_string()).collect();
    let in_list = format!("DATA; INPUT X 1-6; IF X IN ({}) THEN X = .;", codes.join(","));
    let g = on_small_stack(move || read(&in_list, "99999\n100001\n", Recodes::Setup));
    assert_eq!(g.nums("X"), [Err(M), Ok(100001.0)]);
    let ors: Vec<String> = (1..=100_000).map(|i| format!("Y = {i}")).collect();
    let or_chain = format!("DATA; INPUT X 1 Y 2-7; IF {} THEN X = 5;", ors.join(" OR "));
    let g = on_small_stack(move || read(&or_chain, "1 99999\n1100001\n", Recodes::Setup));
    assert_eq!(g.nums("X"), [Ok(5.0), Ok(1.0)]);
    let ands: Vec<String> = (1..=100_000).map(|_| "Y > 0".to_string()).collect();
    let and_chain = format!("DATA; INPUT X 1 Y 2-7; IF {} THEN X = 5;", ands.join(" AND "));
    let g = on_small_stack(move || read(&and_chain, "1 99999\n", Recodes::Setup));
    assert_eq!(g.nums("X"), [Ok(5.0)]);
}

#[test]
fn deep_parentheses_are_skipped() {
    let nested = |n: usize| format!("DATA; INPUT X 1; IF {}X = 1{} THEN X = .;", "(".repeat(n), ")".repeat(n));
    assert_eq!(read(&nested(64), "1\n", Recodes::Setup).nums("X"), [Err(M)]);
    for n in [65, 100_000] {
        let setup = nested(n);
        let g = on_small_stack(move || read(&setup, "1\n", Recodes::Setup));
        assert_eq!(g.nums("X"), [Ok(1.0)]);
        assert_eq!(g.kinds(), [WarningKind::SkippedStatement]);
    }
}

#[test]
fn long_recode_lists_match_as_short_ones() {
    // A list of more than eight codes is searched sorted: -0 still
    // matches 0, and the first of a code given twice wins.
    let codes: Vec<String> = (1..=20).map(|i| i.to_string()).collect();
    let setup = format!("DATA; INPUT X 1-2; IF X IN (-0, {}) THEN X = .A;", codes.join(" "));
    let g = read(&setup, "0\n20\n21\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Err(2), Err(2), Ok(21.0)]);
    let g = read(&setup, "0\n20\n21\n", Recodes::Tagged);
    assert_eq!(g.nums("X"), [Err(2), Err(2), Ok(21.0)]);
    let setup = format!("DATA; INPUT X 1-2; IF X IN ({}) THEN X = .;", codes.join(" "));
    let g = read(&setup, "1\n7\n21\n", Recodes::Tagged);
    assert_eq!(g.nums("X"), [Err(2), Err(8), Ok(21.0)]);
    // A value label for -0 replaces the one for 0.
    let g = read("PROC FORMAT; VALUE f 0='zero' 1='one' -0='minus zero'; DATA; INPUT X 1; FORMAT X f.;", "0\n", Recodes::Setup);
    assert_eq!(g.value_labels("X"), [("-0".into(), "minus zero".into()), ("1".into(), "one".into())]);
}

#[test]
fn overlap_warnings_stop_at_a_hundred() {
    // 300 ranges each running into the next 299: 44,850 pairs.
    let specs: Vec<String> = (1..=300).map(|i| format!("V{i} {i}-{}", i + 300)).collect();
    let g = read(&format!("DATA; INPUT {};", specs.join(" ")), "1\n", Recodes::Setup);
    let overlaps: Vec<&str> =
        g.warnings.iter().filter(|w| w.0 == WarningKind::OverlappingColumns).map(|w| w.1.as_str()).collect();
    assert_eq!(overlaps.len(), 101);
    assert_eq!(overlaps[0], "INPUT reads V1 from columns 1-301 and V2 from columns 2-302; they share columns 2-301");
    assert_eq!(overlaps[99], "INPUT reads V1 from columns 1-301 and V101 from columns 101-401; they share columns 101-301");
    assert_eq!(overlaps[100], "INPUT reads more pairs of variables from overlapping columns; only the first 100 are listed");
}

#[test]
fn reads_that_would_take_too_long_are_refused() {
    // 3,000 variables over 100,000 empty lines: every one is blank, but
    // there are 3e8 of them.
    let specs: Vec<String> = (1..=3000).map(|i| format!("V{i} 1")).collect();
    let setup = format!("DATA; INPUT {};", specs.join(" "));
    let e = err(&setup, &"\n".repeat(100_000));
    assert!(e.contains("would take more than 268435456 steps"), "{e}");
    assert!(e.contains("read fewer columns"), "{e}");
    // Reading fewer of them is allowed.
    let parsed = FixedWidthSetup::parse(&[setup.as_bytes()], true).unwrap();
    let data = "\n".repeat(100_000);
    let (fw, _) = FixedWidth::read(parsed, data.as_bytes().into(), Recodes::Setup, Some(&[0, 1, 2])).unwrap();
    assert_eq!(fw.nrows(), 100_000);
    // A string costs its text: 1,000 string variables over the same
    // 1,000 columns of 1,000 records would copy a gigabyte.
    let specs: Vec<String> = (1..=1000).map(|i| format!("S{i} $ 1-1000")).collect();
    let line = format!("{}\n", "x".repeat(1000));
    let e = err(&format!("DATA; INPUT {};", specs.join(" ")), &line.repeat(1000));
    assert!(e.contains("would take more than 268435456 steps"), "{e}");
    // Numbers cost the bytes they scan: 1,000 numeric variables over the
    // same 100,000 columns of 30 records would scan 3e9 bytes.
    let specs: Vec<String> = (1..=1000).map(|i| format!("N{i} 1-100000")).collect();
    let line = format!("{}\n", "1".repeat(100_000));
    let e = err(&format!("DATA; INPUT {};", specs.join(" ")), &line.repeat(30));
    assert!(e.contains("would take more than 268435456 steps"), "{e}");
    // A string costs the text records hold, not the longest's times
    // their number: one long record and many short ones read.
    let data = format!("{}\n{}", "x".repeat(1 << 20), "y\n".repeat(300));
    let g = read("DATA; INPUT S $ 1-1048576;", &data, Recodes::Setup);
    assert_eq!(g.strs("S").len(), 301);
    // So does the text a string is compared with, up to the longest text
    // a statement assigns the string, and its longest run of blanks: a
    // long text without one against a one-byte field is cheap, against
    // a long assigned text it is not.
    let long = format!("a{}b", " ".repeat(1 << 20));
    let dense = format!("a{}", "b".repeat(1 << 20));
    let g = read(&format!("DATA; INPUT S $ 1 X 2; IF S = '{dense}' THEN X = 1;"), &"a1\n".repeat(1000), Recodes::Setup);
    assert_eq!(g.nums("X").len(), 1000);
    // 130 records: the assignment alone costs about 1.4e8, and the
    // comparison of S with the text it may hold doubles that. S's
    // columns hold the text: one column would cut it to one byte.
    let assign = format!("DATA; INPUT X 1 S $ 2-1048580; IF X = 1 THEN S = '{long}';");
    assert_eq!(read(&assign, &"1a\n".repeat(130), Recodes::Setup).strs("S").len(), 130);
    let e = err(&format!("{assign} IF S = '{long}' THEN S = 'z';"), &"1a\n".repeat(130));
    assert!(e.contains("would take more than 268435456 steps"), "{e}");
    // A short text too: S's blanks are read to its next non-blank. Each
    // of 1,000 such comparisons of 1,000 records read 100,000 blanks,
    // 1e11 in all, though the condition's text is one byte.
    let blanks = format!("DATA; INPUT S $ 1-100000; IF S = ' ' THEN S = '{}x';", " ".repeat(99_999));
    let e = err(&format!("{blanks} {}", "IF S = ' ' THEN S = 'z'; ".repeat(1000)), &"\n".repeat(1000));
    assert!(e.contains("would take more than 268435456 steps"), "{e}");
    // Another variable's condition reads S's field, not the text
    // assigned to it.
    let g = read(&format!("DATA; INPUT S $ 1 X 2 Y 3; IF S = '{long}' THEN X = 2; IF Y = 1 THEN S = '{long}';"), &"a11\n".repeat(130), Recodes::Setup);
    assert_eq!(g.nums("X").len(), 130);
    // A condition's comparisons count, in record selection too.
    let ors: Vec<String> = (1..=3000).map(|i| format!("Y = {i}")).collect();
    let e = err(&format!("DATA; INPUT X 1 Y 2; IF {} THEN DELETE;", ors.join(" OR ")), &"1\n".repeat(100_000));
    assert!(e.contains("selecting the records would take more than"), "{e}");
}

#[test]
fn selection_and_reading_share_one_allowance() {
    // Each takes about 1.4e8 steps of 268,435,456: each passed its own
    // check, and together they took twice what the data allows. Every
    // comparison is counted, and the first false one ends the test.
    let ands: Vec<String> = (1..=1500).map(|i| format!("Y = {i}")).collect();
    let vars: Vec<String> = (1..=150).map(|i| format!("V{i} 1")).collect();
    let setup = format!("DATA; INPUT Y 2 {}; IF {} THEN DELETE;", vars.join(" "), ands.join(" AND "));
    let data = "1\n".repeat(100_000);
    let alone = format!("DATA; INPUT Y 2 {};", vars.join(" "));
    assert_eq!(read(&alone, &data, Recodes::Setup).nums("Y").len(), 100_000);
    let parsed = FixedWidthSetup::parse(&[setup.as_bytes()], true).unwrap();
    let (fw, _) = FixedWidth::read(parsed, data.as_bytes().into(), Recodes::Setup, Some(&[0])).unwrap();
    assert_eq!(fw.nrows(), 100_000);
    let e = err(&setup, &data);
    assert!(e.contains("reading 100000 records of the columns asked for would take more than"), "{e}");
}

#[test]
fn shared_value_labels_are_bounded_and_made_once() {
    // A long VALUE list given to many variables.
    let labels: Vec<String> = (1..=1000).map(|i| format!("{i}='{}'", "x".repeat(100))).collect();
    let names: Vec<String> = (1..=1000).map(|i| format!("V{i}")).collect();
    let setup = format!(
        "PROC FORMAT; VALUE f {}; DATA; INPUT {}; FORMAT {} f.;",
        labels.join(" "),
        names.iter().map(|n| format!("{n} 1")).collect::<Vec<_>>().join(" "),
        names.join(" ")
    );
    let e = err(&setup, "1\n");
    assert!(e.contains("would carry more than 67108864 bytes of value labels"), "{e}");
    // Fewer columns are allowed, and share one set.
    let parsed = FixedWidthSetup::parse(&[setup.as_bytes()], true).unwrap();
    let (fw, _) = FixedWidth::read(parsed, b"1\n"[..].into(), Recodes::Setup, Some(&[0, 5, 9])).unwrap();
    let (a, b) = (fw.value_labels(0).unwrap(), fw.value_labels(9).unwrap());
    assert!(std::ptr::eq(a, b));
    assert_eq!(a.labels.len(), 1000);
    assert!(fw.value_labels(1).is_none(), "a column not read has no set");
}

#[test]
fn many_names_labels_and_values_read_in_linear_time() {
    // Each of these took time quadratic in the setup's size: 50,000
    // names read twice; a LABEL line of 50,000 labels without `=`;
    // 50,000 ranges inside one another; a VALUE list of 200,000 labels;
    // 20,000 commented recodes. In a debug build they would take minutes.
    let n = 50_000;
    let names: Vec<String> = (1..=n).map(|i| format!("V{i}")).collect();
    let input = format!("INPUT {};", names.iter().map(|v| format!("{v} 1-2")).collect::<Vec<_>>().join(" "));
    let labels = format!("LABEL {};", names.iter().map(|v| format!("{v} 'x'")).collect::<Vec<_>>().join(" "));
    // The first holds its record with `@`, so the second reads the same.
    let held = format!("{} @;", input.trim_end_matches(';'));
    let g = read(&format!("DATA; {held} {input} {labels}"), "12\n", Recodes::Setup);
    assert_eq!(g.names.len(), n);
    assert_eq!(g.label("V77"), "x");
    // One warning per name read twice, up to the cap.
    assert_eq!(g.kinds().iter().filter(|&&k| k == WarningKind::DuplicateName).count(), 1001);
    let values: Vec<String> = (1..=200_000).map(|i| format!("{}='v{i}'", i % 1000)).collect();
    let g = read(&format!("PROC FORMAT; VALUE f {}; DATA; INPUT X 1-3; FORMAT X f.;", values.join(" ")), "7\n", Recodes::Setup);
    assert_eq!(g.value_labels("X").len(), 1000);
    assert!(g.value_labels("X").contains(&("7".into(), "v199007".into())));
    let n = 20_000;
    let specs: Vec<String> = (1..=n).map(|i| format!("Z{i} 1")).collect();
    let rules: Vec<String> = (1..=n).map(|i| format!("/* IF Z{i} = 9 THEN Z{i} = .; */")).collect();
    let g = read_commented(&format!("DATA; INPUT {};\n{}", specs.join(" "), rules.join("\n")), "9\n", Recodes::Setup);
    assert_eq!(g.nums(&format!("Z{n}")), [Err(M)]);
    // recodes = "tagged" read a shared VALUE list's labels once per
    // variable given it, even for a column not read.
    let n = 5_000;
    let values: Vec<String> = (1..=100_000).map(|i| format!("{i}='a'")).collect();
    let names: Vec<String> = (1..=n).map(|i| format!("V{i}")).collect();
    let setup = format!(
        "PROC FORMAT; VALUE f {} .a='x'; DATA; INPUT {}; FORMAT {} f.; IF V1 = 9 THEN V1 = .;",
        values.join(" "),
        names.iter().map(|v| format!("{v} 1")).collect::<Vec<_>>().join(" "),
        names.join(" ")
    );
    let parsed = FixedWidthSetup::parse(&[setup.as_bytes()], false).unwrap();
    let (fw, _) = FixedWidth::read(parsed, b"9\n"[..].into(), Recodes::Tagged, Some(&[0])).unwrap();
    assert_eq!(fw.value_labels(0).unwrap().labels.len(), 100_001);
    // Each `FORMAT _ALL_;` walked every variable: 50,000 variables and
    // as many of them took time quadratic in the setup's size.
    let n = 50_000;
    let names: Vec<String> = (1..=n).map(|i| format!("V{i}")).collect();
    let setup = format!(
        "PROC FORMAT; VALUE f 1='a'; DATA; INPUT {}; FORMAT V7 f.; {} FORMAT V9 f.;",
        names.iter().map(|v| format!("{v} 1")).collect::<Vec<_>>().join(" "),
        "FORMAT _ALL_; FORMAT _NUMERIC_; FORMAT _CHARACTER_ f.; ".repeat(n)
    );
    let g = read(&setup, "1\n", Recodes::Setup);
    assert_eq!((g.set_of[g.k("V7")].as_str(), g.set_of[g.k("V9")].as_str()), ("", "f"));
    // A FORMAT in the step naming 50,000 variables INPUT has not defined
    // searched every name named so far for each; so did each FORMAT
    // after INPUT for a name LENGTH gave.
    let names: Vec<String> = (1..=n).map(|i| format!("N{i}")).collect();
    let setup = format!("PROC FORMAT; VALUE f 1='a'; DATA; FORMAT {} f.; INPUT X 1;", names.join(" "));
    assert_eq!(read(&setup, "1\n", Recodes::Setup).names, ["X"]);
    let others: Vec<String> = (1..=n).map(|i| format!("M{i}")).collect();
    let setup = format!("PROC FORMAT; VALUE f 1='a'; DATA; LENGTH {} 4; INPUT X 1; FORMAT {} f.;", names.join(" "), others.join(" "));
    assert_eq!(read(&setup, "1\n", Recodes::Setup).names, ["X"]);
    // Each DATA statement emptied the names a string LENGTH gave in
    // the step before, in time of the most it had ever held.
    let setup = format!("DATA; LENGTH {} $ 1; {} INPUT X 1;", names.join(" "), "DATA; LENGTH Z $ 1; ".repeat(n));
    assert_eq!(read(&setup, "1\n", Recodes::Setup).names, ["X"]);
}

#[test]
fn long_names_are_refused() {
    // A name is copied per variable a FORMAT lists and into each warning
    // naming it: 1,000 variables given a 100,000-byte format name took
    // 100 MB. Names have at most 32 characters, as in SAS.
    let ok = format!("DATA; INPUT {} 1;", "A".repeat(32));
    assert_eq!(read(&ok, "1\n", Recodes::Setup).names, ["A".repeat(32)]);
    let e = err(&format!("DATA; INPUT {} 1;", "A".repeat(33)), "1\n");
    assert!(e.contains("is longer than 32 characters"), "{e}");
    let vars = vec!["X"; 1000].join(" ");
    let e = err(&format!("PROC FORMAT; VALUE {f} 1='a'; DATA; INPUT X 1; FORMAT {vars} {f}.;", f = "F".repeat(100_000)), "1\n");
    assert!(e.contains("is longer than 32 characters"), "{e}");
}

#[test]
fn an_unclosed_block_comment_is_an_error() {
    // It used to drop the rest of the setup without a word.
    let e = err("DATA; INPUT A 1; /* INPUT B 2;", "12\n");
    assert!(e.contains("a /* comment is not closed"), "{e}");
}

#[test]
fn warnings_stop_at_a_thousand() {
    let g = read(&format!("DATA; INPUT A 1; {}", "a; ".repeat(5000)), "1\n", Recodes::Setup);
    assert_eq!(g.warnings.len(), 1001);
    assert!(g.warnings[1000].1.contains("only the first 1000 are listed"), "{:?}", g.warnings[1000]);
}

#[test]
fn minus_zero_equals_zero_in_conditions() {
    // `-0` was below `0` in comparisons, though recodes take them as equal.
    let g = read("DATA; INPUT X 1-2 ID 3; IF X = 0 THEN DELETE;", "-01\n002\n133\n", Recodes::Setup);
    assert_eq!(g.nums("ID"), [Ok(3.0)]);
    let g = read("DATA; INPUT X 1-2 Y 3; IF X < 0 THEN Y = .;", "-01\n", Recodes::Setup);
    assert_eq!(g.nums("Y"), [Ok(1.0)]);
}

#[test]
fn input_cannot_reread_a_variable_input_function_makes() {
    // `N = INPUT(S, 1.); INPUT N 2;` read N from S, though the warning
    // said the last columns were read; the other order is refused too.
    let e = err("DATA; INPUT S $ 1; N = INPUT(S, 1.); INPUT N 2;", "37\n");
    assert!(e.contains("INPUT reads N, which an earlier INPUT(...) makes"), "{e}");
    let e = err("DATA; INPUT S $ 1; INPUT N 2; N = INPUT(S, 1.);", "37\n");
    assert!(e.contains("assigns a variable that already exists"), "{e}");
}

#[test]
fn a_code_recoded_twice_is_labelled_where_it_goes() {
    // The first recode sends 1 to .a, so the second never sees it: only
    // .a has 1's label.
    let setup = "PROC FORMAT; VALUE f 1='one' 2='two'; DATA; INPUT X 1; IF X = 1 THEN X = .A; IF X = 1 THEN X = .B; FORMAT X f.;";
    let g = read(setup, "1\n2\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Err(2), Ok(2.0)]);
    assert_eq!(g.value_labels("X"), [(".a".into(), "one".into()), ("2".into(), "two".into())]);
    // Sent to `.` first, it keeps no label.
    let setup = "PROC FORMAT; VALUE f 1='one' 2='two'; DATA; INPUT X 1; IF X = 1 THEN X = .; IF X = 1 THEN X = .B; FORMAT X f.;";
    assert_eq!(read(setup, "1\n2\n", Recodes::Setup).value_labels("X"), [("2".into(), "two".into())]);
    // A statement in between can bring the code back, so both letters
    // keep it.
    let setup = "PROC FORMAT; VALUE f 1='one' 2='two'; DATA; INPUT X 1; IF X = 1 THEN X = .A; IF X = .A THEN X = 1; IF X = 1 THEN X = .B; FORMAT X f.;";
    let g = read(setup, "1\n2\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Err(3), Ok(2.0)]);
    assert!(g.value_labels("X").contains(&(".b".into(), "one".into())), "{:?}", g.value_labels("X"));
}

#[test]
fn live_and_commented_warnings_share_one_cap() {
    let rules: String = (1..=1500).map(|i| format!("/* IF NOPE{i} = 9 THEN NOPE{i} = .; */\n")).collect();
    let g = read_commented(&format!("DATA; INPUT A 1; {} {rules}", "a; ".repeat(1500)), "1\n", Recodes::Setup);
    assert_eq!(g.warnings.len(), 1001);
    let more = g.warnings.iter().filter(|w| w.1.contains("only the first 1000 are listed")).count();
    assert_eq!(more, 1, "{:?}", &g.warnings[995..]);
}

#[test]
fn a_long_name_in_a_commented_format_is_an_error_not_a_comment() {
    // The block is told from prose by its statements; read as code, its
    // long name is refused, rather than the block dropped without a word.
    let e = err(&format!("/* PROC FORMAT; VALUE {} 1='a'; RUN; */ DATA; INPUT X 1;", "F".repeat(40)), "1\n");
    assert!(e.contains("is longer than 32 characters"), "{e}");
    // A long word in prose is still a comment.
    let g = read(&format!("/* see {}; */ DATA; INPUT X 1;", "W".repeat(40)), "1\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(1.0)]);
}

#[test]
fn a_commented_format_with_a_long_name_is_classified_without_copies() {
    // Told from prose by its statement alone, which once copied the
    // format name per variable: 20,000 variables and a 200,000-byte name
    // took 4 GB. Read as code, the long name is refused.
    let vars = vec!["X"; 20_000].join(" ");
    let e = err(&format!("DATA; INPUT X 1;\n/* FORMAT {vars} {}.; */", "F".repeat(200_000)), "1\n");
    assert!(e.contains("is longer than 32 characters"), "{e}");
}

#[test]
fn the_datas_warnings_come_first_and_are_not_crowded_out() {
    // A setup with more than a thousand warnings of its own hid the
    // warning that a field was not a number.
    let g = read(&format!("DATA; INPUT A 1-2; {}", "a; ".repeat(1500)), "1x\n22\n", Recodes::Setup);
    assert_eq!(g.warnings.len(), 1001);
    assert_eq!(g.warnings[0].0, WarningKind::NotANumber, "{:?}", g.warnings[0]);
    assert!(g.warnings[1000].1.contains("only the first 1000 are listed"), "{:?}", g.warnings[1000]);
    // Then labels with stray quotes, then the rest.
    let setup = "PROC FORMAT; VALUE f 1=\"a \"b\" c\"; DATA; INPUT A 1-2; FORMAT A f.; junk;";
    let g = read(setup, "1x\n", Recodes::Setup);
    assert_eq!(g.kinds(), [WarningKind::NotANumber, WarningKind::ValueLabelQuotes, WarningKind::SkippedStatement]);
}

#[test]
fn a_tagged_recode_is_still_dot_to_later_statements() {
    // With recodes = "tagged", 9 became `.a`, which `IF X = .` no longer
    // matched, so the same setup gave other values than with "setup".
    let setup = "DATA; INPUT X 1; IF X = 9 THEN X = .; IF X = . THEN X = 5;";
    assert_eq!(read(setup, "9\n.\n", Recodes::Setup).nums("X"), [Ok(5.0), Ok(5.0)]);
    assert_eq!(read(setup, "9\n.\n", Recodes::Tagged).nums("X"), [Ok(5.0), Ok(5.0)]);
    // A letter left alone is kept, as is one set to `.` again.
    let setup = "DATA; INPUT X 1; IF X = 9 THEN X = .; IF X = . THEN X = .;";
    assert_eq!(read(setup, "9\n.\n", Recodes::Tagged).nums("X"), [Err(A), Err(M)]);
}

#[test]
fn the_last_format_of_a_variable_decides_its_labels() {
    // A later SAS format, or `FORMAT X;`, left the labels of an earlier
    // `FORMAT X f.` in place.
    for later in ["FORMAT X 8.2;", "FORMAT X;", "FORMAT X $CHAR5.;"] {
        let g = read(&format!("PROC FORMAT; VALUE f 1='Yes'; DATA; INPUT X 1; FORMAT X f.; {later}"), "1\n", Recodes::Setup);
        assert_eq!(g.set_of[g.k("X")], "", "{later}");
    }
    let g = read("PROC FORMAT; VALUE f 1='Yes'; DATA; INPUT X 1; FORMAT X 8.; FORMAT X f.;", "1\n", Recodes::Setup);
    assert_eq!(g.value_labels("X"), [("1".into(), "Yes".into())]);
}

#[test]
fn a_character_format_before_input_warns() {
    // SAS takes S's length from `$CHAR1.`, so would read "A"; S is read
    // from both its columns here.
    for format in ["$CHAR1.", "$1.", "$f."] {
        let g = read(&format!("DATA; FORMAT S {format}; INPUT S $ 1-2;"), "AB\n", Recodes::Setup);
        assert_eq!(g.strs("S"), ["AB"]);
        assert!(g.warnings.iter().any(|w| w.1.contains("FORMAT gives S a character format before INPUT or LENGTH defines it")), "{format}: {:?}", g.warnings);
    }
    // After INPUT or a string's LENGTH, or a numeric format, it sets no
    // length; nor does a list of variables.
    for setup in [
        "DATA; INPUT S $ 1-2; FORMAT S $CHAR1.;",
        "DATA; FORMAT N 3.; INPUT N 1-2;",
        "DATA; LENGTH S $ 2; FORMAT S $CHAR1.; INPUT S $ 1-2;",
        "DATA; FORMAT _CHARACTER_ $CHAR1.; INPUT S $ 1-2;",
        "DATA; LENGTH S1-S3 $ 2; FORMAT S2 $CHAR1.; INPUT S2 $ 1-2;",
        "DATA; LENGTH S1--S3 $ 2; FORMAT S2 $CHAR1.; INPUT S2 $ 1-2;",
    ] {
        let g = read(setup, "12\n", Recodes::Setup);
        assert!(!g.warnings.iter().any(|w| w.1.contains("character format")), "{setup}: {:?}", g.warnings);
    }
    // A variable named LENGTH, or a second pair after a numeric first.
    let g = read("DATA; LENGTH T $ 2; FORMAT LENGTH $CHAR1.; INPUT T $ 1-2 LENGTH $ 3-4;", "ABCD\n", Recodes::Setup);
    assert!(g.warnings.iter().any(|w| w.1.contains("FORMAT gives LENGTH a character format")), "{:?}", g.warnings);
    let g = read("DATA; FORMAT S 3. S $CHAR1.; INPUT S $ 1-2;", "AB\n", Recodes::Setup);
    assert!(!g.warnings.iter().any(|w| w.1.contains("character format")), "{:?}", g.warnings);
    // A list in one step's LENGTH says nothing of the next step's names.
    let g = read("DATA; LENGTH S1-S3 $ 2; INPUT A 1; DATA; FORMAT B $CHAR1.; INPUT B $ 1-2;", "AB\n", Recodes::Setup);
    assert!(g.warnings.iter().any(|w| w.1.contains("FORMAT gives B a character format")), "{:?}", g.warnings);
}

#[test]
fn prose_that_mentions_format_stays_a_comment() {
    let setup = "PROC FORMAT; VALUE f 1='Yes'; DATA; INPUT X 1; /* FORMAT X f. is only an example; */";
    assert_eq!(read(setup, "1\n", Recodes::Setup).set_of[0], "");
    let setup = "PROC FORMAT; VALUE f 1='Yes'; DATA; INPUT X 1; /* FORMAT X f.; */";
    assert_eq!(read(setup, "1\n", Recodes::Setup).value_labels("X"), [("1".into(), "Yes".into())]);
}

#[test]
fn a_label_before_input_is_told_from_stray_quotes() {
    // Before INPUT, B was not yet a name, so `'First' B 'Second'` was
    // read as one label with stray quotes.
    let g = read("DATA; LABEL A 'First' B 'Second'; INPUT A 1 B 2;", "12\n", Recodes::Setup);
    assert_eq!((g.label("A"), g.label("B")), ("First", "Second"));
}

#[test]
fn title_and_the_like_can_be_assigned() {
    let g = read("DATA; INPUT S $ 1; TITLE = INPUT(S, 1.);", "7\n", Recodes::Setup);
    assert_eq!(g.nums("TITLE"), [Ok(7.0)]);
}

#[test]
fn compared_text_loses_only_ascii_blanks() {
    // The constant lost its no-break space, as a field does not.
    let setup = "DATA; INPUT S $ 1-3 Y 4; IF S = 'x\u{a0}' THEN Y = 9;";
    let g = read(setup, "x\u{a0}1\nx  2\n", Recodes::Setup);
    assert_eq!(g.nums("Y"), [Ok(9.0), Ok(2.0)]);
}

#[test]
fn numbers_too_large_for_a_double_are_not_constants() {
    let g = read("DATA; INPUT X 1; IF X = 1 THEN X = 1e400;", "1\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(1.0)]);
    assert_eq!(g.kinds(), [WarningKind::SkippedStatement]);
}

#[test]
fn a_large_code_is_named_whole_in_its_label() {
    // It was cut to 9223372036854775807, the most an i64 holds.
    let g = read("DATA; INPUT X 1-21; IF X = 1e20 THEN X = .A;", "100000000000000000000\n", Recodes::Setup);
    let labels = g.value_labels("X");
    assert!(labels.iter().all(|l| !l.1.contains("9223372036854775807")), "{labels:?}");
    assert!(labels.iter().any(|l| l.1.contains("100000000000000000000")), "{labels:?}");
}

#[test]
fn a_nul_in_a_label_is_warned_about() {
    let g = read("PROC FORMAT; VALUE f 1='Pub\0lic'; DATA; INPUT X 1; LABEL X = 'a\0b'; FORMAT X f.;", "1\n", Recodes::Setup);
    assert_eq!(g.kinds(), [WarningKind::NulInString, WarningKind::NulInString], "{:?}", g.warnings);
    assert!(g.warnings[1].1.contains("VALUE f: the label of 1 holds a NUL byte"), "{:?}", g.warnings);
}

#[test]
fn options_that_change_the_records_read_are_warned_about() {
    let g = read("DATA x(KEEP=A); INPUT A 1 B 2;", "12\n", Recodes::Setup);
    assert!(g.warnings[0].1.contains("data set options of DATA are ignored"), "{:?}", g.warnings);
    let g = read("DATA; INFILE 'x' FIRSTOBS=2 DSD; INPUT A 1;", "1\n", Recodes::Setup);
    assert_eq!(g.warnings.len(), 2, "{:?}", g.warnings);
    assert!(g.warnings[0].1.contains("INFILE's FIRSTOBS is ignored"), "{:?}", g.warnings);
    // A second INPUT reads the same record, though SAS would read the next.
    let g = read("DATA; INPUT A 1; INPUT B 1;", "1\n", Recodes::Setup);
    assert!(g.warnings[0].1.contains("reads the same record as the one before"), "{:?}", g.warnings);
    let g = read("DATA; INPUT T 1; IF T = 2 THEN DELETE; ELSE INPUT A 1;", "1\n", Recodes::Setup);
    assert!(g.warnings[0].1.contains("reads the same record as the one before"), "{:?}", g.warnings);
    // DSD in the file's place is the file.
    assert!(read("DATA; INFILE DSD; INPUT A 1;", "1\n", Recodes::Setup).warnings.is_empty());
    // Held with `@`, as record selection does, it is no warning.
    let g = read("DATA; INPUT T 1 @; IF T = 2 THEN DELETE; ELSE INPUT A 1;", "1\n", Recodes::Setup);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
}

#[test]
fn a_second_data_step_is_warned_about() {
    // Its INPUT and IF joined the first step's without a word, so the
    // first step's DELETE dropped the second's rows.
    let setup = "DATA first; INFILE src; INPUT X 1; IF X = 1 THEN DELETE; DATA second; INFILE src; INPUT Y 2;";
    let g = read(setup, "12\n34\n", Recodes::Setup);
    assert_eq!(g.nums("Y"), [Ok(4.0)]);
    assert!(g.warnings.iter().any(|w| w.1.contains("a DATA step after an INPUT is read as part of the steps before it")), "{:?}", g.warnings);
    // A DATA step before any INPUT is no warning.
    assert!(read("DATA a; RUN; DATA b; INPUT X 1;", "1\n", Recodes::Setup).warnings.is_empty());
}

#[test]
fn a_commented_format_block_leaves_the_data_step_open() {
    // Read as code, the commented PROC FORMAT ended the DATA step, so the
    // IF after it was skipped and X kept its 1.
    let setup = "DATA; INPUT X 1; /* PROC FORMAT; VALUE f 1='one'; RUN; */ IF X = 1 THEN X = 2; FORMAT X f.;";
    let g = read(setup, "1\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(2.0)]);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
    // ELSE INPUT still follows its IF ... THEN DELETE across one.
    let setup = "PROC FORMAT; VALUE f 1='one'; RUN; DATA; INPUT T 1 @; IF T = 2 THEN DELETE; /* FORMAT T f.; */ ELSE INPUT A 2;";
    let g = read(setup, "13\n24\n", Recodes::Setup);
    assert_eq!(g.nums("A"), [Ok(3.0)]);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
    // Each block is read in the step it interrupts, so a FORMAT in a
    // second block is not taken for part of the first's PROC step.
    // A block that starts with a `* ... ;` comment or an empty statement
    // is still read.
    let g = read("/* * note; ; PROC FORMAT; VALUE f 1='one'; RUN; */ DATA; INPUT X 1; FORMAT X f.;", "1\n", Recodes::Setup);
    assert_eq!(g.value_labels("X"), [("1".into(), "one".into())]);
    let setup = "DATA; INPUT X 1; /* PROC FORMAT; VALUE f 1='one'; */ /* FORMAT X f.; */";
    let g = read(setup, "1\n", Recodes::Setup);
    assert_eq!(g.value_labels("X"), [("1".into(), "one".into())]);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
}

#[test]
fn a_variable_may_be_named_then() {
    let g = read("DATA; INPUT THEN 1 X 2; IF THEN = 1 THEN X = 8;", "12\n31\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(8.0), Ok(1.0)]);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
    let g = read("DATA; INPUT THEN 1 X 2; IF X = 1 THEN THEN = 7;", "12\n31\n", Recodes::Setup);
    assert_eq!(g.nums("THEN"), [Ok(1.0), Ok(7.0)]);
    // A commented recode of it is read too.
    let g = read_commented("DATA; INPUT THEN 1; /* IF THEN = 9 THEN THEN = .; */", "9\n1\n", Recodes::Setup);
    assert_eq!(g.nums("THEN"), [Err(missing::SYSTEM), Ok(1.0)]);
    // A condition that does not end at THEN is still skipped.
    let g = read("DATA; INPUT X 1; IF X = 1 X THEN X = 2;", "1\n", Recodes::Setup);
    assert_eq!(g.kinds(), [WarningKind::SkippedStatement]);
}

#[test]
fn a_code_assigned_elsewhere_does_not_bring_back_a_recoded_one() {
    // X = 3 cannot give 9 back, so the second recode of 9 never runs and
    // .b gets no label.
    let setup = "PROC FORMAT; VALUE f 9='unknown'; DATA; INPUT X 1; IF X = 9 THEN X = .A; IF X = 2 THEN X = 3; IF X = 9 THEN X = .B; FORMAT X f.;";
    let g = read(setup, "9\n2\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Err(2), Ok(3.0)]);
    assert_eq!(g.value_labels("X"), [(".a".into(), "unknown".into())]);
}

#[test]
fn tagged_letters_skip_those_the_format_labels() {
    // 9 took .a, and with it the text of .A's label.
    let setup = "PROC FORMAT; VALUE f 9='refused' .A='not asked'; DATA; INPUT X 1; IF X = 9 THEN X = .; FORMAT X f.;";
    let g = read(setup, "9\n1\n", Recodes::Tagged);
    assert_eq!(g.nums("X"), [Err(3), Ok(1.0)]);
    assert_eq!(g.value_labels("X"), [(".a".into(), "not asked".into()), (".b".into(), "refused".into())]);
}

#[test]
fn a_character_format_with_a_width_is_read() {
    let g = read("PROC FORMAT; VALUE f 1='one'; DATA; INPUT S $ 1 X 2; FORMAT S $1. X f.;", "a1\n", Recodes::Setup);
    assert_eq!(g.strs("S"), ["a"]);
    assert_eq!(g.value_labels("X"), [("1".into(), "one".into())]);
}

#[test]
fn a_setup_with_cr_line_ends_reads_as_with_lf() {
    // A label with stray quotes ran past its line into the next.
    let cr = "PROC FORMAT;\rVALUE f\r1=\"a \"b\" c\"\r2='two';\rRUN;\rDATA; INPUT X 1;\rFORMAT X f.;\r";
    let g = read(cr, "2\n", Recodes::Setup);
    let lf = read(&cr.replace('\r', "\n"), "2\n", Recodes::Setup);
    assert_eq!(g.value_labels("X"), [("1".into(), "a \"b\" c".into()), ("2".into(), "two".into())]);
    assert_eq!(g.warnings, lf.warnings);
}

#[test]
fn a_file_of_utf8_and_other_bytes_is_warned_about() {
    // One byte that is not UTF-8, in a comment, made the whole setup
    // Windows-1252, so its 'é' compared as 'Ã©' without a word.
    let setup = b"/* caf\xe9 */\nDATA; INPUT S $ 1-2 X 3;\nIF S = '\xc3\xa9' THEN X = .;";
    let g = try_read_bytes(&[setup], "\u{e9}1\n".as_bytes(), Recodes::Setup, true).unwrap();
    assert_eq!(g.kinds(), [WarningKind::NotAllUtf8], "{:?}", g.warnings);
    assert!(g.warnings[0].1.starts_with("setup line 3: not all UTF-8, so read as Windows-1252"), "{:?}", g.warnings);
    // The same of the data file.
    let g = try_read_bytes(&[b"DATA; INPUT S $ 1-2;"], b"ab\n\xc3\xa9\n\xe9x\n", Recodes::Setup, true).unwrap();
    assert_eq!(g.kinds(), [WarningKind::NotAllUtf8], "{:?}", g.warnings);
    assert!(g.warnings[0].1.starts_with("data line 2: not all UTF-8"), "{:?}", g.warnings);
    // A file of Windows-1252 alone is no warning.
    let g = try_read_bytes(&[b"/* caf\xe9 */ DATA; INPUT S $ 1-2;"], b"\xe9a\n", Recodes::Setup, true).unwrap();
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
}

#[test]
fn a_format_with_a_width_keeps_its_labels() {
    let g = read("PROC FORMAT; VALUE yn 1='yes'; DATA; INPUT A 1 B 2; FORMAT A yn. B yn8.;", "11\n", Recodes::Setup);
    assert_eq!(g.value_labels("B"), [("1".into(), "yes".into())]);
    // A setup's own name ending in a digit is its own.
    let g = read("PROC FORMAT; VALUE yn 1='yes'; VALUE yn8 1='ja'; DATA; INPUT B 1; FORMAT B yn8.;", "1\n", Recodes::Setup);
    assert_eq!(g.value_labels("B"), [("1".into(), "ja".into())]);
    // Even when it has no label Stata can hold.
    let g = read("PROC FORMAT; VALUE yn 1='yes'; VALUE yn8 1-5='r'; DATA; INPUT B 1; FORMAT B yn8.;", "1\n", Recodes::Setup);
    assert_eq!(g.set_of[g.k("B")], "");
}

#[test]
fn the_datas_many_warnings_leave_room_for_the_setups() {
    // 1,100 columns of text where numbers belong gave 1,100 warnings
    // about the data, so the skipped statement was not listed.
    let vars: String = (1..=1100).map(|i| format!("V{i} 1 ")).collect();
    let g = read(&format!("DATA; INPUT {vars}; junk;"), "x\n", Recodes::Setup);
    assert!(g.warnings.iter().any(|w| w.1.contains("skipped line 1: junk;")), "{:?}", &g.warnings[990..]);
    assert_eq!(g.warnings.len(), 1001);
}

#[test]
fn a_second_infile_with_other_record_options_is_an_error() {
    // The first INFILE's RECFM=F LRECL=1 stayed in force, so two lines
    // read as four records, with no warning.
    let e = err("DATA; INFILE first RECFM=F LRECL=1; INFILE first; INPUT X 1;", "1\n2\n");
    assert!(e.contains("differ from an earlier INFILE's"), "{e}");
    let g = read("DATA; INFILE a LRECL=5; INFILE A LRECL=5; INPUT X 1;", "1\n2\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(1.0), Ok(2.0)]);
    // After the INPUT it still applies to every record, which is said.
    let g = read("DATA; INPUT X 1; INFILE a RECFM=F LRECL=2;", "1\n2\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(1.0), Ok(2.0)]);
    assert!(g.warnings.iter().any(|w| w.1.contains("INFILE comes after INPUT")), "{:?}", g.warnings);
}

#[test]
fn an_assigned_text_keeps_its_leading_blanks() {
    // It lost them, so a later comparison with the same text failed.
    let g = read("DATA; INPUT S $ 1-2; IF S='x' THEN S=' a'; IF S=' a' THEN S='ok';", "x \n", Recodes::Setup);
    assert_eq!(g.strs("S"), ["ok"]);
    let g = read("DATA; INPUT S $ 1-3; IF S='x' THEN S=' a ';", "x  \n", Recodes::Setup);
    assert_eq!(g.strs("S"), [" a"]);
}

#[test]
fn a_code_a_later_statement_sets_again_keeps_its_label() {
    // 9 is recoded, then set again for Y = 1: its rows lost "Unknown".
    let setup = "PROC FORMAT; VALUE f 1='Yes' 9='Unknown'; DATA; INPUT X 1 Y 2; FORMAT X f.; IF X=9 THEN X=.A; IF Y=1 THEN X=9;";
    for recodes in [Recodes::Setup, Recodes::Tagged] {
        let g = read(setup, "90\n11\n", recodes);
        assert_eq!(g.nums("X")[1], Ok(9.0));
        assert!(g.value_labels("X").contains(&("9".into(), "Unknown".into())), "{:?}", g.value_labels("X"));
    }
    // Without the later statement it is dropped, as before.
    let g = read("PROC FORMAT; VALUE f 1='Yes' 9='Unknown'; DATA; INPUT X 1; FORMAT X f.; IF X=9 THEN X=.;", "9\n", Recodes::Tagged);
    assert!(!g.value_labels("X").iter().any(|l| l.0 == "9"), "{:?}", g.value_labels("X"));
}

#[test]
fn a_sas_format_with_decimals_is_one_format() {
    // `COMMA8.2` was read as a name COMMA8 and a format .2, which took
    // the variable COMMA8's labels away.
    let g = read(
        "PROC FORMAT; VALUE f 1='Yes'; DATA; INPUT X 1 COMMA8 2; FORMAT COMMA8 f.; FORMAT X COMMA8.2;",
        "11\n",
        Recodes::Setup,
    );
    assert_eq!(g.value_labels("COMMA8"), [("1".into(), "Yes".into())]);
    assert_eq!(g.set_of[g.k("X")], "");
}

#[test]
fn a_label_list_naming_an_undefined_variable_keeps_the_others() {
    // GONE made the rest of the line X's label, and Y lost its own.
    let g = read("DATA; INPUT X 1 Y 2; LABEL X 'First' GONE \"Gone\" Y \"Last\";", "11\n", Recodes::Setup);
    assert_eq!((g.label("X"), g.label("Y")), ("First", "Last"));
    assert_eq!(g.kinds().iter().filter(|&&k| k == WarningKind::UnknownName).count(), 1);
    // Without `=`, the label's own name counts.
    let g = read("DATA; INPUT X 1; LABEL X 'First' GONE \"Gone\";", "1\n", Recodes::Setup);
    assert_eq!(g.label("X"), "First");
    assert_eq!(g.kinds(), [WarningKind::UnknownName]);
    // Stray quotes around words that name no variable are still one label.
    let g = read("DATA; INPUT X 1; LABEL X = \"A \" B \" C\";", "1\n", Recodes::Setup);
    assert_eq!(g.label("X"), "A \" B \" C");
}

#[test]
fn format_all_reaches_every_variable() {
    // `FORMAT _ALL_;` was taken for a name INPUT does not define.
    let fmt = "PROC FORMAT; VALUE f 1='Yes'; DATA; INPUT X 1 Y 2 S $ 3;";
    let g = read(&format!("{fmt} FORMAT X Y f.; FORMAT _ALL_;"), "11a\n", Recodes::Setup);
    assert_eq!((g.set_of[g.k("X")].as_str(), g.set_of[g.k("Y")].as_str()), ("", ""));
    // Even when INPUT names a variable _ALL_, as SAS does not allow.
    let g = read("PROC FORMAT; VALUE f 1='Yes'; DATA; INPUT _ALL_ 1 X 2; FORMAT X f.; FORMAT _ALL_;", "11\n", Recodes::Setup);
    assert_eq!(g.set_of[g.k("X")], "");
    let g = read(&format!("{fmt} FORMAT _numeric_ f.;"), "11a\n", Recodes::Setup);
    assert_eq!(g.value_labels("Y"), [("1".into(), "Yes".into())]);
}

#[test]
fn a_value_key_may_have_a_plus_sign() {
    let g = read("PROC FORMAT; VALUE f +1='Yes'; DATA; INPUT X 1; FORMAT X f.;", "1\n", Recodes::Setup);
    assert_eq!(g.value_labels("X"), [("1".into(), "Yes".into())]);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
}

#[test]
fn filename_record_options_are_said_to_be_ignored() {
    // FILENAME was skipped without a word, so its RECFM=F LRECL=1 went
    // and one line of two values read as one record.
    let g = read("FILENAME src 'x.dat' RECFM=F LRECL=1; DATA; INFILE src; INPUT X 1;", "12", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(1.0)]);
    assert!(g.warnings.iter().any(|w| w.1.contains("FILENAME's RECFM and LRECL are ignored")), "{:?}", g.warnings);
    // A FILENAME that only names the file says nothing.
    let g = read("FILENAME src 'x.dat'; FILENAME RECFM 'y.dat'; DATA; INFILE src; INPUT X 1;", "1\n", Recodes::Setup);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
}

#[test]
fn run_cancel_is_said_to_be_read_as_run() {
    let g = read("DATA; INPUT X 1; IF X=1 THEN X=9; RUN CANCEL;", "1\n", Recodes::Setup);
    assert!(g.warnings.iter().any(|w| w.1.contains("RUN CANCEL")), "{:?}", g.warnings);
}

#[test]
fn a_macro_definition_is_an_error() {
    // The statements between %MACRO and %MEND were read as the step's,
    // and where a definition ends depends on macro comments and quoting.
    for setup in [
        "DATA; INPUT X 1;\n%macro unused;\nIF X=1 THEN X=9;\n%mend;",
        "DATA; INPUT X 1; %macro m; * comment %mend m; IF X=1 THEN X=8;",
        "DATA; INPUT X 1; %macro m; %* Example: %mend; IF X=1 THEN X=9; %mend m;",
        "DATA; INPUT X 1; X = 1 %MACRO m;",
        // SAS runs macro statements inside a `*` comment.
        "DATA; INPUT X 1; * begin %macro m; IF X=1 THEN X=9; %mend m; ; RUN;",
        "DATA; INPUT X 1; * begin % Macro m; IF X=1 THEN X=9; %mend m; ; RUN;",
        // A macro comment's end may hide in a block comment.
        "DATA; INPUT X 1; %* Block comments start with /*; /* separator */ %macro m; IF X=1 THEN X=9; %mend; RUN;",
        "DATA; INPUT X 1; % * %macro m; IF X=1 THEN X=9; %mend; RUN;",
    ] {
        let e = err(setup, "1\n");
        assert!(e.contains("macro definitions are not supported"), "{e}");
    }
    // One in a block comment is no definition.
    for setup in ["DATA; INPUT X 1; /* * %macro m; */", "DATA; INPUT X 1; * %macros;"] {
        assert_eq!(read(setup, "1\n", Recodes::Setup).nums("X"), [Ok(1.0)], "{setup}");
    }
    // A macro call alone is skipped with a warning, as before.
    let g = read("DATA; INPUT X 1; %unused;", "1\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(1.0)]);
    assert!(g.warnings.iter().any(|w| w.1.contains("skipped line 1: % unused;")), "{:?}", g.warnings);
}

#[test]
fn inline_data_is_an_error() {
    // The data lines were read as the step's statements.
    for kw in ["DATALINES", "DATALINES4", "CARDS", "CARDS4", "LINES", "LINES4"] {
        let e = err(&format!("DATA; INPUT X 1;\n{kw};\nIF X=1 THEN X=9;\n;;;;"), "1\n");
        assert!(e.contains("inline data"), "{e}");
    }
}

#[test]
fn infile_linesize_and_encoding_are_said_to_be_ignored() {
    for opt in ["LINESIZE=1", "LS=1", "ENCODING='WLATIN1'"] {
        let g = read(&format!("DATA; INFILE f {opt} TRUNCOVER; INPUT X 1 Y 2;"), "12\n", Recodes::Setup);
        assert_eq!(g.nums("Y"), [Ok(2.0)]);
        let name = opt.split('=').next().unwrap();
        assert!(g.warnings.iter().any(|w| w.1.contains(&format!("INFILE's {name} is ignored"))), "{opt}: {:?}", g.warnings);
    }
    // TRUNCOVER alone changes nothing that column input reads.
    let g = read("DATA; INFILE f TRUNCOVER MISSOVER PAD; INPUT X 1;", "1\n", Recodes::Setup);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
}

#[test]
fn a_commented_recode_skipped_for_letters_leaves_later_codes_to_others() {
    // The first rule claimed code 1, then went for want of letters; the
    // second, which fits, had already lost its only code to it.
    let codes: Vec<String> = (1..=27).map(|i| i.to_string()).collect();
    let setup = format!("DATA; INPUT X 1;\n/* IF X IN ({}) THEN X=.; */\n/* IF X=1 THEN X=.A; */", codes.join(","));
    let g = read_commented(&setup, "1\n", Recodes::Tagged);
    assert_eq!(g.nums("X"), [Err(A)]);
    assert!(g.warnings.iter().any(|w| w.1.contains("needs more of the letters")), "{:?}", g.warnings);
    // When the first is kept, it still takes code 1 first.
    let g = read_commented("DATA; INPUT X 1;\n/* IF X IN (1,2) THEN X=.; */\n/* IF X=1 THEN X=.A; */", "1\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Err(M)]);
}

#[test]
fn a_value_key_is_whole_only_as_written() {
    // 0.99999999999999999 rounds to 1 as a double, and labelled 1.
    let g = read("PROC FORMAT; VALUE f 0.99999999999999999='fraction' 2='two'; DATA; INPUT X 1; FORMAT X f.;", "1\n", Recodes::Setup);
    assert_eq!(g.value_labels("X"), [("2".into(), "two".into())]);
    assert!(g.warnings.iter().any(|w| w.1.contains("skipped the label of 0.99999999999999999")), "{:?}", g.warnings);
    let g = read("PROC FORMAT; VALUE f 1.0='a' 2.='b' 1e2='c' 10e-1='d' 0.3e1='e' 1.50e1='f'; DATA; INPUT X 1; FORMAT X f.;", "1\n", Recodes::Setup);
    let keys: Vec<String> = g.value_labels("X").into_iter().map(|l| l.0).collect();
    assert_eq!(keys, ["1", "100", "15", "2", "3"]);
}

#[test]
fn lrecl_must_be_a_whole_number_to_its_end() {
    let e = err("DATA; INFILE f LRECL=1oops RECFM=F; INPUT X 1;", "12");
    assert!(e.contains("LRECL is not a whole number"), "{e}");
    let e = err("DATA; INFILE f LRECL=1.5; INPUT X 1;", "12");
    assert!(e.contains("LRECL is not a whole number"), "{e}");
}

#[test]
fn an_assigned_text_is_cut_to_the_strings_columns() {
    // SAS cuts 'AB' to S's one column, so the next IF matched; it kept
    // 'AB' and did not.
    let g = read("DATA; INPUT S $ 1; IF S='x' THEN S='AB'; IF S='A' THEN S='Z';", "x\n", Recodes::Setup);
    assert_eq!(g.strs("S"), ["Z"]);
    // A UTF-8 character that would not fit whole is left out.
    let g = read("DATA; INPUT S $ 1-2; IF S='x' THEN S='aé';", "x\n", Recodes::Setup);
    assert_eq!(g.strs("S"), ["a"]);
}

#[test]
fn underscore_missing_is_below_dot_in_conditions() {
    // `._` was read as `.`, so a blank X matched `X = ._`, and `._` was
    // not below `.`.
    let g = read("DATA; INPUT X 1; IF X = ._ THEN X = 9;", ".\n1\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Err(M), Ok(1.0)]);
    let g = read("DATA; INPUT X 1; IF X = 9 THEN X = ._; IF X < . THEN X = 7;", "9\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(7.0)]);
    // A `._` that stays is `.` once read.
    let g = read("DATA; INPUT X 1; IF X = 9 THEN X = ._;", "9\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Err(M)]);
    let g = read("DATA; INPUT X 1; IF X = 9 THEN X = ._;", "9\n", Recodes::Tagged);
    assert_eq!(g.nums("X"), [Err(M)]);
}

#[test]
fn a_commented_rule_with_a_semicolon_in_quotes_is_one_rule() {
    // It was split at the quoted `;`, and both halves were dropped
    // without a word.
    let setup = "DATA; INPUT S $ 1 X 2; /* IF S = ';' THEN X = .; */";
    let g = read_commented(setup, ";9\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Err(M)]);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
}

#[test]
fn a_commented_recode_of_a_code_set_again_is_kept() {
    // A live statement between two commented recodes of 9 sets 9 again,
    // so the second one recodes it; it was dropped as a repeat.
    let commented = "DATA; INPUT X 1; /* IF X = 9 THEN X = .A; */ IF X = .A THEN X = 9; /* IF X = 9 THEN X = .B; */";
    let live = "DATA; INPUT X 1; IF X = 9 THEN X = .A; IF X = .A THEN X = 9; IF X = 9 THEN X = .B;";
    for recodes in [Recodes::Setup, Recodes::Tagged] {
        let g = read_commented(commented, "9\n", recodes);
        assert_eq!(g.nums("X"), read(live, "9\n", recodes).nums("X"));
        assert_eq!(g.nums("X"), [Err(B)]);
    }
}

#[test]
fn options_and_infile_options_that_change_the_records_warn() {
    for (setup, said) in [
        ("OPTIONS OBS=1; DATA; INPUT X 1;", "OBS and FIRSTOBS are ignored"),
        ("OPTIONS FIRSTOBS=2; DATA; INPUT X 1;", "OBS and FIRSTOBS are ignored"),
        ("FILENAME f 'd.dat' ENCODING='wlatin1'; DATA; INFILE f; INPUT X 1;", "FILENAME's ENCODING and TERMSTR are ignored"),
        ("FILENAME f 'd.dat' TERMSTR=CRLF; DATA; INFILE f; INPUT X 1;", "FILENAME's ENCODING and TERMSTR are ignored"),
        ("DATA; INFILE 'd.dat' TERMSTR=CRLF; INPUT X 1;", "INFILE's TERMSTR is ignored"),
    ] {
        let g = read(setup, "1\n2\n", Recodes::Setup);
        assert_eq!(g.nums("X"), [Ok(1.0), Ok(2.0)]);
        assert!(g.warnings.iter().any(|w| w.1.contains(said)), "{setup}: {:?}", g.warnings);
    }
    // Options that change no record are read without a word.
    let g = read("OPTIONS NOCENTER LS=80; DATA; INPUT X 1;", "1\n", Recodes::Setup);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
}

#[test]
fn a_second_infile_naming_another_file_is_an_error() {
    // B was read from the first file, where SAS reads it from the second.
    let e = err("DATA; INFILE 'survey.dat'; INPUT A 1 @; INFILE 'other.dat'; INPUT B 1;", "3\n");
    assert!(e.contains("one data file is read"), "{e}");
    let e = err("DATA; INFILE src('one.dat'); INPUT A 1 @; INFILE src('two.dat'); INPUT B 1;", "3\n");
    assert!(e.contains("one data file is read"), "{e}");
    let g = read("DATA; INFILE src; INPUT A 1 @; INFILE SRC; INPUT B 2;", "34\n", Recodes::Setup);
    assert_eq!(g.nums("B"), [Ok(4.0)]);
    // Lists of one file each: both were recorded as `(`, and B was read
    // from the first file.
    let e = err("DATA; INFILE ('a.dat'); INPUT A 1 @; INFILE ('b.dat'); INPUT B 2;", "34\n");
    assert!(e.contains("one data file is read") && e.contains("'b.dat'") && e.contains("'a.dat'"), "{e}");
    let g = read("DATA; INFILE ('a.dat'); INPUT A 1 @; INFILE 'a.dat'; INPUT B 2;", "34\n", Recodes::Setup);
    assert_eq!(g.nums("B"), [Ok(4.0)]);
    // Long names are cut in the message, not copied whole.
    let (a, b) = ("a".repeat(100_000), "b".repeat(100_000));
    let e = err(&format!("DATA; INFILE '{a}'; INPUT A 1 @; INFILE '{b}'; INPUT B 1;"), "3\n");
    assert!(e.contains("one data file is read") && e.contains("aaa...") && e.contains("bbb...") && e.len() < 400, "{}", &e[..e.len().min(400)]);
}

#[test]
fn a_length_before_input_warns_of_columns_sas_would_add_or_move() {
    // C was dropped without a word, and B and A kept INPUT's order.
    let g = read("DATA; LENGTH B C 8; INPUT A 1 B 2;", "12\n", Recodes::Setup);
    assert_eq!(g.names, ["A", "B"]);
    assert!(g.warnings.iter().any(|w| w.1.contains("LENGTH names C, which INPUT does not define")), "{:?}", g.warnings);
    let g = read("DATA; LENGTH B A 8; INPUT A 1 B 2;", "12\n", Recodes::Setup);
    assert!(g.warnings.iter().any(|w| w.1.contains("SAS orders the columns as they are first named")), "{:?}", g.warnings);
    // In INPUT's order, or after INPUT, as CDC's are, it says nothing.
    for setup in ["DATA; LENGTH A B 8; INPUT A 1 B 2;", "DATA; INPUT A 1 B 2; LENGTH B A 8 DEFAULT=4;", "DATA; INPUT A 1 @; LENGTH B 3; INPUT B 2;"] {
        let g = read(setup, "12\n", Recodes::Setup);
        assert!(g.warnings.is_empty(), "{setup}: {:?}", g.warnings);
    }
}

#[test]
fn format_lists_name_only_the_variables_defined_before() {
    // `_NUMERIC_` gave B, defined after it, the labels too.
    let g = read("PROC FORMAT; VALUE f 1='one'; RUN; DATA; INPUT A 1 @; FORMAT _NUMERIC_ f.; INPUT B 2;", "11\n", Recodes::Setup);
    assert_eq!(g.value_labels("A"), [("1".into(), "one".into())]);
    assert_eq!(g.set_of[g.k("B")], "");
    // A FORMAT or LENGTH before the list defines a variable for it too.
    for setup in ["DATA; LENGTH A 8; FORMAT _NUMERIC_ f.; INPUT A 1;", "DATA; FORMAT A 8.; FORMAT _NUMERIC_ f.; INPUT A 1;"] {
        let g = read(&format!("PROC FORMAT; VALUE f 1='one'; RUN; {setup}"), "1\n", Recodes::Setup);
        assert_eq!(g.value_labels("A"), [("1".into(), "one".into())], "{setup}");
    }
}

#[test]
fn a_format_defined_in_two_libraries_warns() {
    let setup = "PROC FORMAT LIBRARY=work; VALUE f 1='work'; RUN; PROC FORMAT LIBRARY=alt; VALUE f 1='alternate'; RUN; \
                 DATA; INPUT X 1; FORMAT X f.;";
    let g = read(setup, "1\n", Recodes::Setup);
    assert!(g.warnings.iter().any(|w| w.1.contains("VALUE f is defined in LIBRARY=ALT.FORMATS after LIBRARY=WORK.FORMATS")), "{:?}", g.warnings);
    // Two catalogs of one library are two places too.
    let setup = "PROC FORMAT LIB=work.first; VALUE f 1='a'; RUN; PROC FORMAT LIB=work.second; VALUE f 1='b'; RUN; DATA; INPUT X 1; FORMAT X f.;";
    let g = read(setup, "1\n", Recodes::Setup);
    assert!(g.warnings.iter().any(|w| w.1.contains("LIBRARY=WORK.SECOND after LIBRARY=WORK.FIRST")), "{:?}", g.warnings);
    let setup = "PROC FORMAT LIB=work.a; VALUE f 1='a'; RUN; PROC FORMAT LIB=work.b; VALUE f 1='b'; RUN; DATA; INPUT X 1; FORMAT X f.;";
    let g = read(setup, "1\n", Recodes::Setup);
    assert!(g.warnings.iter().any(|w| w.1.contains("LIBRARY=WORK.B after LIBRARY=WORK.A")), "{:?}", g.warnings);
    // A long library is cut: two of 100,000 bytes and 1,000 formats in
    // both gave 200 MB of warnings.
    let (a, b) = ("a".repeat(100_000), "b".repeat(100_000));
    let values: String = (1..=1000).map(|i| format!("VALUE f{i} 1='x'; ")).collect();
    let setup = format!("PROC FORMAT LIBRARY='{a}'; {values} RUN; PROC FORMAT LIBRARY='{b}'; {values} RUN; DATA; INPUT X 1;");
    let g = read(&setup, "1\n", Recodes::Setup);
    let w = g.warnings.iter().find(|w| w.1.contains("VALUE f1 is defined")).unwrap();
    assert!(w.1.len() < 300 && w.1.contains("bbbbbbbb...") && w.1.contains("aaaaaaaa..."), "{}", w.1);
    let setup = "PROC FORMAT LIB=work._; VALUE f 1='a'; RUN; PROC FORMAT LIB=work; VALUE f 1='b'; RUN; DATA; INPUT X 1; FORMAT X f.;";
    let g = read(setup, "1\n", Recodes::Setup);
    assert!(g.warnings.iter().any(|w| w.1.contains("LIBRARY=WORK.FORMATS after LIBRARY=WORK._")), "{:?}", g.warnings);
    // A commented PROC FORMAT's library is not the live step's.
    let setup = "PROC FORMAT LIB=first; VALUE f 1='a'; RUN; PROC FORMAT; /* PROC FORMAT LIB=first; VALUE g 1='x'; RUN; */ \
                 VALUE f 1='b'; RUN; DATA; INPUT X 1; FORMAT X f.;";
    let g = read(setup, "1\n", Recodes::Setup);
    assert!(g.warnings.iter().any(|w| w.1.contains("LIBRARY=WORK.FORMATS after LIBRARY=FIRST")), "{:?}", g.warnings);
    // One library, or a VALUE given again in it, says nothing.
    let g = read("PROC FORMAT; VALUE f 1='a'; RUN; PROC FORMAT LIB=work; VALUE f 1='b'; RUN; DATA; INPUT X 1; FORMAT X f.;", "1\n", Recodes::Setup);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
}

#[test]
fn a_short_record_deleted_after_its_fields_are_read_warns() {
    // SAS's FLOWOVER reads X of the first record from the second line, and
    // that observation is deleted; here the short line was deleted alone,
    // and the second read as its own record, without a word.
    let g = read("DATA; INFILE f NOPAD FLOWOVER; INPUT ID 1 X 2; IF ID=1 THEN DELETE;", "1\n23\n45\n", Recodes::Setup);
    assert_eq!(g.kinds(), [WarningKind::ShortRecords]);
    assert!(g.warnings[0].1.starts_with("1 records are shorter than the columns INPUT reads from them, up to column 2;"), "{:?}", g.warnings);
    // A record deleted before INPUT reads past its end is not short:
    // type-1 records here hold only their type.
    let g = read("DATA; INPUT T 1 @; IF T=1 THEN DELETE; ELSE INPUT X 2-5;", "1\n21234\n", Recodes::Setup);
    assert!(g.warnings.is_empty(), "{:?}", g.warnings);
    assert_eq!(g.nums("X"), [Ok(1234.0)]);
    // The columns read before the DELETE count, not where a variable is
    // read last.
    let g = read("DATA; INPUT ID 1 X 2 @; IF ID=1 THEN DELETE; ELSE INPUT X 2-5;", "12\n21234\n", Recodes::Setup);
    assert!(!g.kinds().contains(&WarningKind::ShortRecords), "{:?}", g.warnings);
    let g = read("DATA; INPUT ID 1 X 2-5 @; IF ID=1 THEN DELETE; ELSE INPUT X 2;", "12\n22\n", Recodes::Setup);
    let short: Vec<_> = g.warnings.iter().filter(|w| w.0 == WarningKind::ShortRecords).collect();
    assert!(short.len() == 1 && short[0].1.starts_with("1 records are shorter than the columns INPUT reads from them, up to column 5;"), "{:?}", g.warnings);
}

#[test]
fn infile_expandtabs_warns() {
    // SAS expands the tab to column 9, so X is A; here it is one byte.
    let g = read("DATA; INFILE f EXPANDTABS; INPUT X $ 9;", "\tABCDEFGHZ\n", Recodes::Setup);
    assert!(g.warnings.iter().any(|w| w.1.contains("INFILE's EXPANDTABS is ignored")), "{:?}", g.warnings);
}

#[test]
fn a_format_before_input_warns_of_columns_sas_would_add_or_move() {
    // SAS makes B and C columns at the FORMAT, so the columns are B, C, A.
    let g = read("DATA; FORMAT B C 8.; INPUT A 1 B 2;", "12\n", Recodes::Setup);
    assert_eq!(g.names, ["A", "B"]);
    assert!(g.warnings.iter().any(|w| w.1.contains("FORMAT names C, which INPUT does not define")), "{:?}", g.warnings);
    assert!(g.warnings.iter().any(|w| w.1.contains("SAS orders the columns as they are first named")), "{:?}", g.warnings);
    // In INPUT's order, after INPUT, or outside the step, nothing is said.
    for setup in [
        "DATA; FORMAT A B 8.; INPUT A 1 B 2;",
        "DATA; INPUT A 1 B 2; FORMAT B A 8.;",
        "DATA; FORMAT _ALL_; INPUT A 1 B 2;",
        "DATA; INPUT A 1 B 2; RUN; PROC FORMAT; VALUE f 1='one'; RUN; FORMAT B f.;",
    ] {
        let g = read(setup, "12\n", Recodes::Setup);
        assert!(g.warnings.is_empty(), "{setup}: {:?}", g.warnings);
    }
}

#[test]
fn a_number_that_a_short_length_would_round_warns() {
    // SAS stores 8193 in 3 bytes as 8192.
    let g = read("DATA; LENGTH X 3; INPUT X 1-4;", "8193\n8192\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(8193.0), Ok(8192.0)]);
    assert!(g.warnings.iter().any(|w| w.1.contains("X: 1 values need more than the 3 bytes LENGTH gives")), "{:?}", g.warnings);
    // Also in a LENGTH that gives a string's length too.
    for setup in ["DATA; INPUT S $ 5 X 1-4; LENGTH S $ 2 X 3;", "DATA; INPUT S $ 5 X 1-4; LENGTH S $ 2 DEFAULT=3;"] {
        let g = read(setup, "8193a\n", Recodes::Setup);
        assert!(g.warnings.iter().any(|w| w.1.contains("X: 1 values need more than the 3 bytes")), "{setup}: {:?}", g.warnings);
    }
    let g = read("DATA; INPUT X 1-4; LENGTH DEFAULT=3;", "8193\n", Recodes::Setup);
    assert!(g.warnings.iter().any(|w| w.1.contains("X: 1 values need more than the 3 bytes")), "{:?}", g.warnings);
    // A list's names between its ends are not given the length.
    let g = read("DATA; INPUT X1 1 X2 2-5 X3 6; LENGTH X1-X3 3;", "181931\n", Recodes::Setup);
    assert!(g.warnings.iter().any(|w| w.1.contains("LENGTH X1-X3")), "{:?}", g.warnings);
    let g = read("DATA; INPUT X1 1 X2 2-5 X3 6; LENGTH X1--X3 3;", "181931\n", Recodes::Setup);
    assert!(g.warnings.iter().any(|w| w.1.contains("LENGTH X1--X3:")), "{:?}", g.warnings);
    // Values that fit, as CDC's codes do, say nothing.
    for setup in ["DATA; INPUT X 1-4; LENGTH X 3;", "DATA; INPUT X 1-4; LENGTH X 8;", "DATA; INPUT X 1-4;"] {
        let g = read(setup, "8192\n  12\n   .\n", Recodes::Setup);
        assert!(g.warnings.is_empty(), "{setup}: {:?}", g.warnings);
    }
}

#[test]
fn texts_are_compared_padded_with_blanks() {
    // SAS pads 'A' to 'A ', and U+0001 is below a blank.
    let g = read("DATA; INPUT S $ 1-2 X 3; IF S > 'A' THEN X = 9;", "A\x011\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(1.0)]);
    let g = read("DATA; INPUT S $ 1-2 X 3; IF S < 'A' THEN X = 9;", "A\x011\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(9.0)]);
    let g = read("DATA; INPUT S $ 1 X 2; IF S > 'A  B' THEN X = 9;", "A1\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(1.0)]);
    let g = read("DATA; INPUT S $ 1 X 2; IF S = 'A   ' THEN X = 9;", "A1\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(9.0)]);
}

#[test]
fn comparing_with_a_text_of_long_blank_runs_is_counted() {
    // A field shorter than the text is compared with blanks to the
    // text's next non-blank.
    let text = format!("A{}B", " ".repeat(1 << 20));
    let e = err(&format!("DATA; INPUT S $ 1 X 2; IF S = '{text}' THEN X = 9;"), &"A1\n".repeat(300));
    assert!(e.contains("would take more than"), "{e}");
}

#[test]
fn a_macro_reference_in_double_quotes_warns() {
    // SAS resolves %upcase(yes) to YES.
    let g = read("DATA; INPUT X 1; LABEL X=\"%upcase(yes)\";", "1\n", Recodes::Setup);
    assert_eq!(g.label("X"), "%upcase(yes)");
    assert!(g.warnings.iter().any(|w| w.1.contains("SAS would resolve")), "{:?}", g.warnings);
    let g = read("PROC FORMAT; VALUE f 1=\"&x\"; RUN; DATA; INPUT X 1; FORMAT X f.;", "1\n", Recodes::Setup);
    assert!(g.warnings.iter().any(|w| w.1.contains("SAS would resolve")), "{:?}", g.warnings);
    let g = read("DATA; INPUT S $ 1 X 2; IF S = \"&a\" THEN X = 9;", "a1\n", Recodes::Setup);
    assert!(g.warnings.iter().any(|w| w.1.contains("SAS would resolve")), "{:?}", g.warnings);
    // So does a commented recode the reader runs.
    let g = read_commented("DATA; INPUT S $ 1 X 2; /* IF S = \"&a\" THEN X = .; */", "a1\n", Recodes::Setup);
    assert_eq!(g.nums("X"), [Ok(1.0)]);
    assert!(g.warnings.iter().any(|w| w.1.contains("SAS would resolve")), "{:?}", g.warnings);
    // Single quotes, and a % or & not before a name, are read as written.
    for setup in ["DATA; INPUT X 1; LABEL X='%upcase(yes)';", "DATA; INPUT X 1; LABEL X=\"50 % & more\";"] {
        let g = read(setup, "1\n", Recodes::Setup);
        assert!(g.warnings.is_empty(), "{setup}: {:?}", g.warnings);
    }
}

#[test]
fn proc_format_cntlin_warns() {
    // Its formats come from a data set, which is not read.
    let g = read("PROC FORMAT CNTLIN=work.fmts; RUN; DATA; INPUT X 1; FORMAT X f.;", "1\n", Recodes::Setup);
    assert!(g.warnings.iter().any(|w| w.1.contains("CNTLIN=")), "{:?}", g.warnings);
    assert_eq!(g.set_of[g.k("X")], "");
}

#[test]
fn a_blank_label_takes_the_label_away() {
    let g = read("DATA; INPUT X 1; LABEL X='old'; LABEL X=' ';", "1\n", Recodes::Setup);
    assert_eq!(g.label("X"), "");
}

#[test]
fn input_of_an_automatic_variable_warns() {
    // SAS does not write _N_ or _ERROR_ to the data set.
    for setup in ["DATA; INPUT _N_ 1 X 2;", "DATA; INPUT _error_ 1 X 2;"] {
        let g = read(setup, "12\n", Recodes::Setup);
        assert!(g.warnings.iter().any(|w| w.1.contains("an automatic variable")), "{setup}: {:?}", g.warnings);
    }
}

#[test]
fn a_library_named_again_is_the_same_library() {
    // Each library is kept once, and VALUE compares which one: a library
    // named by a later step is the one named before, and another that
    // differs at its end is another.
    let (a, b) = (format!("{}a", "x".repeat(100_000)), format!("{}b", "x".repeat(100_000)));
    let values: String = (1..=20_000).map(|i| format!("VALUE f{i} 1='x'; ")).collect();
    let setup = format!(
        "PROC FORMAT LIBRARY='{a}'; {values} RUN; PROC FORMAT LIBRARY='{b}'; {values} RUN; PROC FORMAT LIBRARY='{a}'; {values} RUN; DATA; INPUT X 1;"
    );
    let g = read(&setup, "1\n", Recodes::Setup);
    assert!(g.warnings.iter().any(|w| w.1.contains("VALUE f1 is defined")), "{:?}", &g.warnings[..3]);
    let setup = format!("PROC FORMAT LIBRARY='{a}'; {values} RUN; PROC FORMAT LIBRARY='{a}'; {values} RUN; DATA; INPUT X 1;");
    let g = read(&setup, "1\n", Recodes::Setup);
    assert!(!g.warnings.iter().any(|w| w.1.contains("is defined in LIBRARY")), "{:?}", &g.warnings[..g.warnings.len().min(3)]);
}
