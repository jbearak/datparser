//! A read that needs more memory than there is fails with an error, not
//! an abort that would take R down with it. This file is its own test
//! binary, so its allocator, which refuses any one allocation over
//! 1 GiB as a machine out of memory would, applies to it alone.

use fixed_width::{FixedWidth, FixedWidthSetup, Recodes};
use std::alloc::{GlobalAlloc, Layout, System};
use std::borrow::Cow;

struct Capped;

const CAP: usize = 1 << 30;

unsafe impl GlobalAlloc for Capped {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.size() > CAP {
            std::ptr::null_mut()
        } else {
            System.alloc(layout)
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if new_size > CAP {
            std::ptr::null_mut()
        } else {
            System.realloc(ptr, layout, new_size)
        }
    }
}

#[global_allocator]
static ALLOCATOR: Capped = Capped;

fn read_error(setup: &[u8], data: Vec<u8>) -> String {
    let setup = FixedWidthSetup::parse(&[setup], false).unwrap();
    match FixedWidth::read(setup, Cow::Owned(data), Recodes::Setup, None) {
        Ok(_) => panic!("the read fit in memory"),
        Err(e) => e.message,
    }
}

// 48 MB of empty lines are 48 million records, whose index of 24 bytes
// each is more than the allocator gives.
#[test]
fn many_short_lines_are_an_error() {
    let message = read_error(b"DATA; INPUT A 1;", vec![b'\n'; 48 << 20]);
    assert!(message.contains("do not fit in memory"), "{message}");
}

#[test]
fn many_one_byte_fixed_records_are_an_error() {
    let message = read_error(b"DATA; INFILE x RECFM=F LRECL=1; INPUT A 1;", vec![b'1'; 48 << 20]);
    assert!(message.contains("do not fit in memory"), "{message}");
}

// One statement of 40 million `(` is 40 million tokens, whose list is
// more than the allocator gives: an error, where it aborted.
#[test]
fn a_setup_of_tens_of_millions_of_tokens_is_an_error() {
    let mut setup = b"DATA; INPUT A 1;\n".to_vec();
    setup.resize(setup.len() + (40 << 20), b'(');
    match FixedWidthSetup::parse(&[&setup], false) {
        Ok(_) => panic!("the setup fit in memory"),
        Err(e) => assert!(e.message.contains("do not fit in memory"), "{}", e.message),
    }
}
