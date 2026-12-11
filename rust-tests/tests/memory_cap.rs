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
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

unsafe impl GlobalAlloc for Capped {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.size() > CAP.load(SeqCst) {
            std::ptr::null_mut()
        } else {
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
