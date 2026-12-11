//! datparser's bridge from R to the fixed-width reader in `fixed_width/`.
//!
//! Rust never calls R here. `datparser_read` reads a file into a
//! [`Table`] and hands init.c a pointer to it; init.c keeps the pointer
//! in an external pointer whose finalizer frees it, makes the R vectors
//! and asks for their values through the functions below, which fill
//! memory init.c owns. So an R error (out of memory, Ctrl-C) never
//! passes through a Rust frame, and the table is freed either way.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use fixed_width::{missing, threads, FixedWidth, FixedWidthSetup, Recodes, StorageType, ValueLabel, ValueLabelSet};

/// R's NA_real_: a NaN whose low word is 1954.
const NA_BITS: u64 = 0x7ff0_0000_0000_07a2;
/// R's NA_integer_.
const NA_INTEGER: i32 = i32::MIN;

/// The R double for a value and its missing code: `.` is NA_real_, and
/// `.a` to `.z` are NA_real_ with the letter in bits 32 to 39, the
/// layout haven's `tagged_na()` uses.
fn r_double(value: f64, code: u8) -> f64 {
    match code {
        0 => value,
        missing::SYSTEM => f64::from_bits(NA_BITS),
        _ => f64::from_bits(NA_BITS | (((b'a' + code - 2) as u64) << 32)),
    }
}

/// A file read through its setup, and its warnings' messages.
pub struct Table {
    fw: FixedWidth<'static>,
    warnings: Vec<String>,
    /// The value-label sets of the variables read, each in code order
    /// (numbers, then `.a` to `.z`), and per variable the one it uses:
    /// variables that share a set share one copy.
    sets: Vec<Vec<ValueLabel>>,
    set_of: Vec<Option<usize>>,
}

/// A parsed setup, and its variables' names.
pub struct Setup {
    setup: FixedWidthSetup,
    names: Vec<String>,
}

unsafe fn c_str(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

/// A message as R shows it: control characters (which could move a
/// terminal's cursor or set its title, from text in a crafted setup),
/// the characters that reorder text on screen, and those that show as
/// nothing or as a line break (zero-width spaces and joiners, the line
/// and paragraph separators, tag characters), written as `\u{..}`.
fn plain(msg: &str) -> String {
    let mut out = String::with_capacity(msg.len());
    plain_pieces(msg, |piece| {
        out.push_str(piece);
        true
    });
    out
}

/// Each character of [`plain`]'s result, or its `\u{..}`, passed to `f`
/// in order until `f` returns false. Nothing is allocated.
fn plain_pieces(msg: &str, mut f: impl FnMut(&str) -> bool) {
    use std::io::Write;
    for c in msg.chars() {
        let mut buf = [0u8; 16];
        if is_hidden(c) {
            let mut w = &mut buf[..];
            // `\u{10ffff}` is 10 bytes.
            let _ = write!(w, "\\u{{{:x}}}", c as u32);
            let n = 16 - w.len();
            if !f(std::str::from_utf8(&buf[..n]).unwrap_or("")) {
                return;
            }
        } else if !f(c.encode_utf8(&mut buf)) {
            return;
        }
    }
}

/// Whether [`plain`] writes `c` as `\u{..}`.
fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{17b4}'
                | '\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff0}'..='\u{fffb}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0000}'..='\u{e0fff}'
        )
}

/// Copy `msg` into the C buffer `err` of `len` bytes, NUL-terminated, cut
/// at a character's start.
unsafe fn set_err(err: *mut c_char, len: usize, msg: &str) {
    if err.is_null() || len == 0 {
        return;
    }
    // Written straight into `err`: a copy of a long message, made after
    // `catch_unwind` returned, aborted when it did not fit in memory.
    let out = std::slice::from_raw_parts_mut(err as *mut u8, len);
    let mut n = 0;
    plain_pieces(msg, |piece| {
        let end = n + piece.len();
        if end > len - 1 {
            return false;
        }
        out[n..end].copy_from_slice(piece.as_bytes());
        n = end;
        true
    });
    out[n] = 0;
}

/// Run `f`, turning an error or a panic into 1 and a message in `err`.
unsafe fn guard(err: *mut c_char, err_len: usize, f: impl FnOnce() -> Result<(), String>) -> c_int {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => 0,
        Ok(Err(msg)) => {
            set_err(err, err_len, &msg);
            1
        }
        Err(_) => {
            set_err(err, err_len, "internal error in datparser's Rust code");
            1
        }
    }
}

unsafe fn read_setups(setups: *const *const c_char, n: usize) -> Result<Vec<Vec<u8>>, String> {
    slice(setups, n).iter().map(|&s| read_file(&c_path(s))).collect()
}

/// A path from init.c: the native bytes on Unix, which name the file in
/// any locale; UTF-8 on Windows.
unsafe fn c_path(p: *const c_char) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        if p.is_null() {
            return PathBuf::new();
        }
        PathBuf::from(std::ffi::OsStr::from_bytes(CStr::from_ptr(p).to_bytes()))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(c_str(p))
    }
}

/// A file's bytes. Only a regular file is read: a FIFO or a device
/// such as /dev/zero would block R, or fill its memory.
fn read_file(p: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let shown = p.to_string_lossy();
    let p_text = shown.as_ref();
    let err = |e: std::io::Error| format!("{p_text}: {e}");
    // Checked before opening, as opening a FIFO blocks, and again on the
    // file opened, in case the path changed in between.
    if !std::fs::metadata(p).map_err(err)?.is_file() {
        return Err(format!("{p_text}: not a regular file"));
    }
    let mut f = open(p).map_err(err)?;
    let meta = f.metadata().map_err(err)?;
    if !meta.is_file() {
        return Err(format!("{p_text}: not a regular file"));
    }
    // Reserved fallibly: a file larger than memory is an error in R,
    // rather than an abort that takes R down with it.
    let mut bytes = Vec::new();
    let size = usize::try_from(meta.len()).map_err(|_| format!("{p_text}: too large to read"))?;
    bytes.try_reserve_exact(size).map_err(|_| format!("{p_text}: its {size} bytes do not fit in memory"))?;
    f.read_to_end(&mut bytes).map_err(err)?;
    Ok(bytes)
}

/// `p` opened to read. Where the flag's value is known, without
/// blocking: a path swapped for a FIFO after the check above would
/// otherwise block the open until something writes to it. A regular
/// file reads the same either way.
fn open(p: &Path) -> std::io::Result<std::fs::File> {
    #[cfg(any(target_os = "macos", target_os = "freebsd"))]
    const NONBLOCK: Option<i32> = Some(0x0004);
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "x86", target_arch = "arm", target_arch = "riscv64")
    ))]
    const NONBLOCK: Option<i32> = Some(0o4000);
    #[cfg(all(
        unix,
        not(any(
            target_os = "macos",
        target_os = "freebsd",
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "x86", target_arch = "arm", target_arch = "riscv64")
            )
        ))
    ))]
    const NONBLOCK: Option<i32> = None;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    if let Some(flag) = NONBLOCK {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(flag);
    }
    options.open(p)
}

/// `std::slice::from_raw_parts`, but empty when `n` is 0: R gives a
/// zero-length vector's data as a dangling, unaligned pointer.
unsafe fn slice<'a, T>(p: *const T, n: usize) -> &'a [T] {
    if n == 0 { &[] } else { std::slice::from_raw_parts(p, n) }
}

/// [`slice`], mutable.
unsafe fn slice_mut<'a, T>(p: *mut T, n: usize) -> &'a mut [T] {
    if n == 0 { &mut [] } else { std::slice::from_raw_parts_mut(p, n) }
}

/// Parse the setup files, as a new [`Setup`] at `out`.
///
/// # Safety
/// The pointers come from init.c; `setups` holds `nsetups` strings.
#[no_mangle]
pub unsafe extern "C" fn datparser_setup(
    setups: *const *const c_char,
    nsetups: usize,
    commented_formats: c_int,
    commented_recodes: c_int,
    out: *mut *mut Setup,
    err: *mut c_char,
    err_len: usize,
) -> c_int {
    guard(err, err_len, || {
        let bytes = read_setups(setups, nsetups)?;
        let refs: Vec<&[u8]> = bytes.iter().map(Vec::as_slice).collect();
        let setup = FixedWidthSetup::parse_with(&refs, commented_formats != 0, commented_recodes != 0).map_err(|e| e.to_string())?;
        let names = setup.names().map(str::to_string).collect();
        *out = Box::into_raw(Box::new(Setup { setup, names }));
        Ok(())
    })
}

/// Read the fixed-width file `data` through `setup`, which this takes
/// and frees, the variables at the 0-based `cols` only, as a new
/// [`Table`] at `out`. `recodes` is "setup", "tagged" or "none".
///
/// # Safety
/// The pointers come from init.c; `setup` came from `datparser_setup`
/// and is not used again; `cols` holds `ncols` ints.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn datparser_read(
    setup: *mut Setup,
    data: *const c_char,
    recodes: *const c_char,
    cols: *const c_int,
    ncols: usize,
    out: *mut *mut Table,
    err: *mut c_char,
    err_len: usize,
) -> c_int {
    let setup = Box::from_raw(setup);
    guard(err, err_len, || {
        let recodes = c_str(recodes);
        let mode = Recodes::from_name(&recodes)
            .ok_or_else(|| format!("recodes must be \"setup\", \"tagged\" or \"none\", not \"{recodes}\""))?;
        let data = read_file(&c_path(data))?;
        let cols: Vec<usize> = slice(cols, ncols)
            .iter()
            .map(|&c| usize::try_from(c).map_err(|_| "negative column index".to_string()))
            .collect::<Result<_, _>>()?;
        let (fw, warnings) = FixedWidth::read(setup.setup, Cow::Owned(data), mode, Some(&cols))
            .map_err(|e| e.to_string())?;
        let mut sets: Vec<Vec<ValueLabel>> = Vec::new();
        let mut set_of = vec![None; fw.ncols()];
        let mut index: HashMap<*const ValueLabelSet, usize> = HashMap::new();
        for &k in &cols {
            if let Some(set) = fw.value_labels(k) {
                let i = *index.entry(set as *const ValueLabelSet).or_insert_with(|| {
                    let mut l = set.labels.clone();
                    l.sort_by(|a, b| match (a.missing, b.missing) {
                        (0, 0) => a.value.total_cmp(&b.value),
                        (x, y) => x.cmp(&y),
                    });
                    sets.push(l);
                    sets.len() - 1
                });
                set_of[k] = Some(i);
            }
        }
        let warnings = warnings.into_iter().map(|w| plain(&w.message)).collect();
        *out = Box::into_raw(Box::new(Table { fw, warnings, sets, set_of }));
        Ok(())
    })
}

/// # Safety
/// `s` came from `datparser_setup`, or is null.
#[no_mangle]
pub unsafe extern "C" fn datparser_free_setup(s: *mut Setup) {
    if !s.is_null() {
        drop(Box::from_raw(s));
    }
}

/// # Safety
/// `t` came from `datparser_read`, or is null.
#[no_mangle]
pub unsafe extern "C" fn datparser_free_table(t: *mut Table) {
    if !t.is_null() {
        drop(Box::from_raw(t));
    }
}

/// # Safety
/// `s` came from `datparser_setup`.
#[no_mangle]
pub unsafe extern "C" fn datparser_setup_ncols(s: *const Setup) -> usize {
    (&*s).names.len()
}

/// Variable `i`'s name, as bytes at `*ptr` and their length at `*len`.
///
/// # Safety
/// `s` came from `datparser_setup`; `i` is below its column count.
#[no_mangle]
pub unsafe extern "C" fn datparser_setup_name(s: *const Setup, i: usize, ptr: *mut *const u8, len: *mut usize) {
    text_out(&(&*s).names[i], ptr, len);
}

/// Text up to its first NUL, which R strings cannot hold (a release 118
/// file ends a string there too).
unsafe fn text_out(s: &str, ptr: *mut *const u8, len: *mut usize) {
    let b = s.as_bytes();
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    *ptr = b.as_ptr();
    *len = n;
}

/// # Safety
/// `t` came from `datparser_read`.
#[no_mangle]
pub unsafe extern "C" fn datparser_nrows(t: *const Table) -> usize {
    (&*t).fw.nrows()
}

/// # Safety
/// `t` came from `datparser_read`.
#[no_mangle]
pub unsafe extern "C" fn datparser_nwarnings(t: *const Table) -> usize {
    (&*t).warnings.len()
}

/// # Safety
/// `t` came from `datparser_read`; `i` is below its warning count.
#[no_mangle]
pub unsafe extern "C" fn datparser_warning(t: *const Table, i: usize, ptr: *mut *const u8, len: *mut usize) {
    text_out(&(&*t).warnings[i], ptr, len);
}

/// Variable `k`'s label, empty for none.
///
/// # Safety
/// `t` came from `datparser_read`; `k` is a variable it read.
#[no_mangle]
pub unsafe extern "C" fn datparser_label(t: *const Table, k: usize, ptr: *mut *const u8, len: *mut usize) {
    text_out((&*t).fw.label(k), ptr, len);
}

/// What R vector variable `k` becomes for rows `first..first + n`: 0 for
/// integers, 1 for doubles, 2 for strings. A variable whose values are
/// whole numbers within long's range is integers, unless those rows hold
/// `.a` to `.z`, which only a double can keep; this is the type R's
/// `read_dta` gives the same variable in a release 118 file.
///
/// # Safety
/// `t` came from `datparser_read`; `k` is a variable it read and the rows
/// are within it.
#[no_mangle]
pub unsafe extern "C" fn datparser_kind(t: *const Table, k: usize, first: usize, n: usize) -> c_int {
    let fw = &(&*t).fw;
    if fw.is_string(k) {
        return 2;
    }
    let integer = matches!(fw.storage(k), StorageType::Byte | StorageType::Int | StorageType::Long);
    if integer && !letters_in(fw, k, first, n) {
        0
    } else {
        1
    }
}

/// Whether rows `first..first + n` of numeric variable `k` hold `.a` to
/// `.z`.
fn letters_in(fw: &FixedWidth, k: usize, first: usize, n: usize) -> bool {
    fw.has_letters(k) && (first..first + n).any(|row| fw.number(row, k).1 > missing::SYSTEM)
}

/// A numeric column's R vector, for the workers that fill it.
struct Target {
    k: usize,
    kind: c_int,
    out: *mut u8,
}

// Each target is a distinct R vector, written by one worker only.
unsafe impl Send for Target {}
unsafe impl Sync for Target {}

/// Fill rows `first..first + n` of the numeric variables `ks[j]` into
/// `outs[j]`, an int vector where `kinds[j]` is 0 and a double vector
/// where it is 1 (`.a` to `.z` as tagged NAs), on several threads.
/// Returns 0, or 1 if a worker panicked.
///
/// # Safety
/// As for `datparser_kind`, for each variable; each `outs[j]` holds `n`
/// values of its kind, and the arrays hold `m` entries.
#[no_mangle]
pub unsafe extern "C" fn datparser_fill(
    t: *const Table,
    m: usize,
    ks: *const usize,
    kinds: *const c_int,
    outs: *const *mut u8,
    first: usize,
    n: usize,
) -> c_int {
    catch_unwind(AssertUnwindSafe(|| fill_all(t, m, ks, kinds, outs, first, n))).map_or(1, |()| 0)
}

unsafe fn fill_all(t: *const Table, m: usize, ks: *const usize, kinds: *const c_int, outs: *const *mut u8, first: usize, n: usize) {
    let fw = &(&*t).fw;
    let ks = slice(ks, m);
    let kinds = slice(kinds, m);
    let outs = slice(outs, m);
    let targets: Vec<Target> = (0..m).map(|j| Target { k: ks[j], kind: kinds[j], out: outs[j] }).collect();
    let workers = threads::resolve(0).min(m).max(1);
    let fill = |chunk: &[Target]| {
        for target in chunk {
            if target.kind == 0 {
                let out = slice_mut(target.out as *mut i32, n);
                for (i, o) in out.iter_mut().enumerate() {
                    let (v, c) = fw.number(first + i, target.k);
                    *o = if c == 0 { v as i32 } else { NA_INTEGER };
                }
            } else {
                let out = slice_mut(target.out as *mut f64, n);
                for (i, o) in out.iter_mut().enumerate() {
                    let (v, c) = fw.number(first + i, target.k);
                    *o = r_double(v, c);
                }
            }
        }
    };
    if workers == 1 {
        fill(&targets);
        return;
    }
    let size = targets.len().div_ceil(workers);
    std::thread::scope(|scope| {
        for chunk in targets.chunks(size) {
            scope.spawn(move || fill(chunk));
        }
    });
}

/// Row `row` of string variable `k`.
///
/// # Safety
/// As for `datparser_kind`.
#[no_mangle]
pub unsafe extern "C" fn datparser_string(t: *const Table, k: usize, row: usize, ptr: *mut *const u8, len: *mut usize) {
    text_out((&*t).fw.string(row, k), ptr, len);
}

/// The number of value labels of variable `k`.
///
/// # Safety
/// `t` came from `datparser_read`; `k` is a variable it read.
#[no_mangle]
pub unsafe extern "C" fn datparser_nlabels(t: *const Table, k: usize) -> usize {
    labels_of(&*t, k).len()
}

/// Variable `k`'s value labels, in code order.
fn labels_of(t: &Table, k: usize) -> &[ValueLabel] {
    t.set_of[k].map_or(&[], |i| &t.sets[i])
}

/// Which of the table's value-label sets variable `k` uses, from 1, or 0
/// for none: variables with the same number share one R vector.
///
/// # Safety
/// `t` came from `datparser_read`; `k` is a variable it read.
#[no_mangle]
pub unsafe extern "C" fn datparser_label_set(t: *const Table, k: usize) -> usize {
    (&*t).set_of[k].map_or(0, |i| i + 1)
}

/// The number of value-label sets the variables read use.
///
/// # Safety
/// `t` came from `datparser_read`.
#[no_mangle]
pub unsafe extern "C" fn datparser_nsets(t: *const Table) -> usize {
    (&*t).sets.len()
}

/// Value label `i` of variable `k`: its code as an R double (`.a` to `.z`
/// tagged) and its text.
///
/// # Safety
/// `t` came from `datparser_read`; `k` is a variable it read; `i` is
/// below its label count.
#[no_mangle]
pub unsafe extern "C" fn datparser_value_label(
    t: *const Table,
    k: usize,
    i: usize,
    code: *mut f64,
    ptr: *mut *const u8,
    len: *mut usize,
) {
    let l = &labels_of(&*t, k)[i];
    *code = r_double(l.value, l.missing);
    text_out(&l.text, ptr, len);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err_of(len: usize, msg: &str) -> Vec<u8> {
        let mut buf = vec![0xffu8; len];
        unsafe { set_err(buf.as_mut_ptr() as *mut c_char, len, msg) };
        let end = buf.iter().position(|&b| b == 0).expect("NUL-terminated");
        buf.truncate(end);
        buf
    }

    #[test]
    fn set_err_writes_plain_text_cut_at_a_character() {
        assert_eq!(err_of(64, "a\x1b]0;b\u{202e}c"), b"a\\u{1b}]0;b\\u{202e}c");
        // Cut before a character, or a `\u{..}`, that does not fit whole.
        assert_eq!(err_of(3, "aé"), b"a");
        assert_eq!(err_of(6, "ab\x1b"), b"ab");
        assert_eq!(err_of(1, "abc"), b"");
        assert_eq!(plain("x\ty\u{200b}"), "x\\u{9}y\\u{200b}");
    }
}
