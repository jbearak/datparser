//! Allocations that fail at a size each test sets, so that the setup
//! reader's growth is checked at each place it could ask for too much:
//! an error, never an abort that takes R down. This file is its own
//! test binary, so its allocator applies to it alone; the tests run one
//! at a time.

use fixed_width::{FixedWidth, FixedWidthSetup, Recodes};
use std::alloc::{GlobalAlloc, Layout, System};
use std::borrow::Cow;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Mutex;

struct Capped;

static CAP: AtomicUsize = AtomicUsize::new(usize::MAX);
/// The bytes asked for so far, freed or not.
static ASKED: AtomicUsize = AtomicUsize::new(0);
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

unsafe impl GlobalAlloc for Capped {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.size() > CAP.load(SeqCst) {
            std::ptr::null_mut()
        } else {
            ASKED.fetch_add(layout.size(), SeqCst);
            System.alloc(layout)
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if new_size > CAP.load(SeqCst) {
            std::ptr::null_mut()
        } else {
            ASKED.fetch_add(new_size, SeqCst);
            System.realloc(ptr, layout, new_size)
        }
    }
}

#[global_allocator]
static ALLOCATOR: Capped = Capped;

/// Parse `setups` with no allocation over `cap` bytes.
fn parse_under(cap: usize, setups: &[&[u8]], commented_formats: bool) -> Result<FixedWidthSetup, String> {
    CAP.store(cap, SeqCst);
    let r = FixedWidthSetup::parse(setups, commented_formats);
    CAP.store(usize::MAX, SeqCst);
    r.map_err(|e| e.message)
}

#[test]
fn a_warning_shows_a_long_token_without_copying_it() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // A statement the reader skips, whose number is 64 MiB: its warning
    // copied the whole number to show 80 characters.
    let n = 64 << 20;
    let mut setup = b"DATA; INPUT A 1;\nX ".to_vec();
    setup.resize(setup.len() + n, b'1');
    setup.push(b';');
    let parsed = parse_under(n + 1, &[&setup], false).unwrap();
    let (_, warnings) = FixedWidth::read(parsed, Cow::Owned(b"1\n".to_vec()), Recodes::Setup, None).unwrap();
    assert!(warnings[0].message.starts_with("skipped line 2: X 1111"), "{:?}", warnings[0].message);
    assert!(warnings[0].message.ends_with("...;"), "{:?}", warnings[0].message);
}

#[test]
fn a_commented_format_too_large_for_memory_is_an_error_not_a_comment() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // Its tokens' list is more than the allocator gives: the block was
    // taken for a comment, and its labels dropped without a word.
    let labels = "1='a' ".repeat(150_000);
    let setup = format!("/* PROC FORMAT; VALUE f {labels}; RUN; */ DATA; INPUT X 1; FORMAT X f.;");
    let e = parse_under(8 << 20, &[setup.as_bytes()], true).err().expect("an error");
    assert!(e.contains("do not fit in memory"), "{e}");
}

#[test]
fn setup_files_whose_statements_together_do_not_fit_are_an_error() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // 2^17 statements: the smallest cap one file's list fits in is too
    // small for two files' lists joined, which aborted.
    let file = format!("DATA; INPUT A 1;{}", "a;".repeat((1 << 17) - 2));
    let (mut lo, mut hi) = (1usize << 10, 1usize << 30);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if parse_under(mid, &[file.as_bytes()], false).is_ok() {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    let e = parse_under(lo, &[file.as_bytes(), file.as_bytes()], false).err().expect("an error");
    assert!(e.contains("do not fit in memory"), "{e}");
}

#[test]
fn a_warning_shows_a_long_quoted_token_without_copying_it() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let n = 1 << 20;
    let mut setup = b"DATA; INPUT A 1;\nX '".to_vec();
    setup.resize(setup.len() + n, b'a');
    setup.extend_from_slice(b"';");
    let parsed = parse_under(n + 1, &[&setup], false).unwrap();
    let (_, warnings) = FixedWidth::read(parsed, Cow::Owned(b"1\n".to_vec()), Recodes::Setup, None).unwrap();
    assert!(warnings[0].message.starts_with("skipped line 2: X 'aaaa"), "{:?}", warnings[0].message);
}

#[test]
fn a_long_comment_of_prose_is_a_comment_whatever_memory_there_is() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let note = "x; ".repeat(1 << 20);
    for head in ["NOTE", "(NOTE)", "* NOTE;", "; PROC SQL;"] {
        let setup = format!("/* {head} {note} */ DATA; INPUT X 1;");
        assert!(parse_under(8 << 20, &[setup.as_bytes()], true).is_ok(), "{head}");
    }
}

#[test]
fn a_string_too_large_for_memory_is_an_error() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // A field of 8 MiB, when no allocation of more than 4 MiB succeeds:
    // copying it into a string aborted.
    let n = 8 << 20;
    let parsed = FixedWidthSetup::parse(&[format!("DATA; INPUT S $ 1-{n};").as_bytes()], false).unwrap();
    let mut data = vec![b'a'; n];
    data.push(b'\n');
    CAP.store(4 << 20, SeqCst);
    let r = FixedWidth::read(parsed, Cow::Owned(data), Recodes::Setup, None);
    CAP.store(usize::MAX, SeqCst);
    let e = r.err().expect("an error").message;
    assert!(e.contains("data line 1: a string of 8388608 bytes does not fit in memory"), "{e}");
    // A field of Windows-1252 text asks for what it decodes to: 1 MiB
    // of é (0xE9) is 2 MiB of UTF-8, and fits under a cap of 2 MiB.
    let n = 1 << 20;
    let parsed = FixedWidthSetup::parse(&[format!("DATA; INPUT S $ 1-{n};").as_bytes()], false).unwrap();
    let mut data = vec![0xe9; n];
    data.push(b'\n');
    CAP.store(2 << 20, SeqCst);
    let r = FixedWidth::read(parsed, Cow::Owned(data), Recodes::Setup, None);
    CAP.store(usize::MAX, SeqCst);
    let (fw, _) = r.map_err(|e| e.message).unwrap();
    assert_eq!(fw.string(0, 0).len(), 2 << 20);
}

#[test]
fn variables_that_each_drop_a_long_label_do_not_copy_it() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // Each variable's labels copied its format's before dropping those
    // its recodes send to `.`: 2,000 variables that each drop the one
    // label of 4 MiB, each with a list of codes of its own, copied it
    // 2,000 times, 8 GiB that the allowance for labels never counted.
    let n = 2_000;
    let long = "x".repeat(4 << 20);
    let names: Vec<String> = (1..=n).map(|i| format!("V{i}")).collect();
    let recodes: Vec<String> = (1..=n).map(|i| format!("IF V{i} = 1 OR V{i} = {} THEN V{i} = .;", 1000 + i)).collect();
    let setup = format!(
        "PROC FORMAT; VALUE f 1='{long}' 2='b'; DATA; INPUT {}; FORMAT {} f.; {}",
        names.iter().map(|v| format!("{v} 1-6")).collect::<Vec<_>>().join(" "),
        names.join(" "),
        recodes.join(" ")
    );
    let parsed = FixedWidthSetup::parse(&[setup.as_bytes()], false).unwrap();
    let before = ASKED.load(SeqCst);
    let (fw, _) = FixedWidth::read(parsed, Cow::Owned(b"     2\n".to_vec()), Recodes::Setup, None).unwrap();
    let asked = ASKED.load(SeqCst) - before;
    assert!(asked < 1 << 30, "{asked} bytes");
    assert_eq!(fw.value_labels(0).unwrap().labels.len(), 1);
}

#[test]
fn a_setup_too_large_to_copy_is_an_error() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // When no allocation of more than 4 MiB succeeds, copying any of
    // these, of 8 MiB, aborted: a quoted label, a setup that is not
    // UTF-8 (decoded as Windows-1252), and one whose lines end in CR.
    let n = 8 << 20;
    let label = format!("DATA; INPUT X 1; LABEL X='{}';", "a".repeat(n));
    let mut latin = b"DATA; INPUT X 1; * ".to_vec();
    latin.resize(latin.len() + n, 0xe9);
    latin.push(b';');
    let cr = format!("DATA;\rINPUT X 1;\r{}", "* x;\r".repeat(n / 5));
    for setup in [label.as_bytes(), &latin, cr.as_bytes()] {
        let e = parse_under(4 << 20, &[setup], false).err().expect("an error");
        assert!(e.contains("do not fit in memory"), "{e}");
    }
}

#[test]
fn an_error_shows_a_long_quoted_token_without_copying_it() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // Its message copied the whole token of 8 MiB, which did not fit.
    let n = 8 << 20;
    let mut setup = b"DATA; INPUT A 1; LABEL '".to_vec();
    setup.resize(setup.len() + n, b'a');
    setup.extend_from_slice(b"';");
    let e = parse_under(n + 1, &[&setup], false).err().expect("an error");
    assert!(e.contains("LABEL: expected a name, not 'aaaa") && e.ends_with("...'") && e.len() < 200, "{}", &e[..e.len().min(200)]);
}

#[test]
fn a_commented_recode_too_large_for_memory_is_an_error() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // A commented recode whose quoted text did not fit was taken for
    // prose, and the recode skipped without a word.
    let n = 8 << 20;
    let setup = format!("DATA; INPUT S $ 1 X 2; /* IF S = '{}' THEN X = .; */", "a".repeat(n));
    CAP.store(4 << 20, SeqCst);
    let r = FixedWidthSetup::parse_with(&[setup.as_bytes()], false, true);
    CAP.store(usize::MAX, SeqCst);
    let e = r.err().expect("an error").message;
    assert!(e.contains("do not fit in memory"), "{e}");
}

#[test]
fn an_infile_name_too_large_for_memory_is_an_error() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // The quoted name was copied with its quotes, which did not fit.
    let n = 8 << 20;
    let name = "a".repeat(n);
    for (setup, cap) in [
        (format!("DATA; INFILE '{name}'; INPUT A 1;"), n + 1),
        (format!("DATA; INFILE 'x.dat'; INPUT A 1 @; INFILE '{name}'; INPUT B 1;"), n + 1),
        // Each piece of a member's name asks for its room, `.a` too: the
        // name fits, and growing it for `.a` does not.
        (format!("DATA; INFILE src('{name}' .a); INPUT A 1;"), n + 6),
    ] {
        let e = parse_under(cap, &[setup.as_bytes()], false).err().expect("an error");
        assert!(e.contains("do not fit in memory"), "{}", &e[..e.len().min(200)]);
    }
}

#[test]
fn a_word_or_number_too_large_for_memory_is_an_error() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // An 8 MiB name or number, when no allocation of
    // more than 4 MiB succeeds: copying it aborted.
    let n = 8 << 20;
    let word = format!("DATA; INPUT A 1; LENGTH {} 8;", "x".repeat(n));
    let num = format!("DATA; INPUT A {};", "1".repeat(n));
    for setup in [word, num] {
        let e = parse_under(4 << 20, &[setup.as_bytes()], false).err().expect("an error");
        assert!(e.contains("do not fit in memory"), "{}", e.chars().take(200).collect::<String>());
    }
    // A quoted library's name fits as a token, and did not with its
    // quotes added. With room for them, it is moved into its `Rc`, not
    // copied again.
    let setup = format!("PROC FORMAT LIBRARY='{}'; VALUE f 1='a'; DATA; INPUT A 1;", "x".repeat(n));
    let e = parse_under(n + 1, &[setup.as_bytes()], false).err().expect("an error");
    assert!(e.contains("do not fit in memory"), "{}", e.chars().take(200).collect::<String>());
    assert!(parse_under(n + 2, &[setup.as_bytes()], false).is_ok());
}

#[test]
fn a_warning_shows_a_long_label_without_copying_it() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // The label fits, and its warning copied it whole, which did not.
    let n = 8 << 20;
    // A label with stray quotes, read to the line's last quote; a run of
    // digits, as a long word is refused for its name.
    let long = "1".repeat(n);
    let stray = format!("PROC FORMAT; VALUE mf 2 = \"\"{long}\" B\"; DATA; INPUT M 1; FORMAT M mf.;");
    let parsed = parse_under(n + 64, &[stray.as_bytes()], false).unwrap();
    CAP.store(n + 64, SeqCst);
    let r = FixedWidth::read(parsed, Cow::Owned(b"1\n".to_vec()), Recodes::Setup, None);
    CAP.store(usize::MAX, SeqCst);
    let (_, warnings) = r.map_err(|e| e.message).unwrap();
    assert!(warnings[0].message.contains("stray quotes") && warnings[0].message.len() < 300, "{}", warnings[0].message.chars().take(200).collect::<String>());
}
