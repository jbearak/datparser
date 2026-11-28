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
    let setup = FixedWidthSetup::parse(setups, commented_formats)?;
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
    assert!(g.warnings[0].1.starts_with("1 records are shorter than column 4"));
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
    let g = read("DATA; INPUT rec 1 MAR 1 AB 1-2;", "73\n", Recodes::Setup);
    assert_eq!((g.nums("rec"), g.nums("MAR"), g.nums("AB")), (vec![Ok(7.0)], vec![Ok(7.0)], vec![Ok(73.0)]));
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
    assert_eq!(
        kinds,
        [SkippedStatement, SkippedStatement, SkippedStatement, SkippedStatement, SkippedStatement, SkippedValueLabel, SkippedValueLabel, SkippedValueLabel, UnknownName, UnknownName, UnknownName]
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
