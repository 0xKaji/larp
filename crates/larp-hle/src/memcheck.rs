//! One validator of title memory: whether `[at, at + len)` may be read
//! or written now, with a short-lived cache of what `VirtualQuery` said,
//! and a copy that survives a page taken away under it.
//!
//! Why: a hook that follows the title's pointers must not fault on one the
//! title just freed, and a `VirtualQuery` per pointer is slow in the
//! title's big pools (about 2 ms a query: the kernel walks the pages to
//! size the region; `larp_gpu::host` measured it). Several checks per
//! call, every frame, cost whole frames; a kept answer costs a lookup.
//!
//! What is kept, and what is guaranteed:
//! - A region is what `VirtualQuery` answered: `[BaseAddress, BaseAddress +
//!   RegionSize)`, its protection and its type. Only committed regions
//!   are kept, for [`TTL_MS`] (200 ms), at most [`MOST_REGIONS`], shared
//!   by every thread.
//! - Nothing is read outside a committed, readable region, and never a
//!   guard page (`PAGE_GUARD` or `PAGE_NOACCESS` refuse).
//! - [`readable`] (the caller then reads the bytes itself) takes a kept
//!   region only if it is not a mapped view (`MEM_MAPPED`): views are
//!   mapped and taken away by the runtime as the title streams, private
//!   memory and the image stay. A view is asked again each time.
//! - [`read`] (of [`Plain`] values only: every bit pattern valid) /
//!   [`read_bytes`] take any kept region, mapped views too, and
//!   copy the bytes with one instruction a vectored handler watches: if the
//!   page went away since it was asked, the copy fails (no crash), the
//!   region is forgotten and the answer is "not readable".
//! - [`writable`] takes a kept region only if it is private memory
//!   (`MEM_PRIVATE`: the title's heaps and stacks, whose protection only
//!   the title sets, and it never changes one). The layer makes views
//!   read-only to see the title's writes (`larp_gpu::watch`), so a view is
//!   asked again before every write.

use std::sync::{LazyLock, RwLock};
use std::time::Instant;

use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_MAPPED, MEM_PRIVATE, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE,
    PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE, PAGE_WRITECOPY, VirtualQuery,
};

/// How long a region stays kept, in ms.
pub const TTL_MS: u64 = 200;
/// Regions kept at most.
pub const MOST_REGIONS: usize = 64;

const READ_FLAGS: u32 =
    PAGE_READONLY | PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
const WRITE_FLAGS: u32 = PAGE_READWRITE | PAGE_EXECUTE_READWRITE;
/// The lowest and past-the-highest user addresses a check accepts.
const LOWEST: usize = 0x1_0000;
const HIGHEST: usize = 0x8000_0000_0000;

const TTL_US: u64 = TTL_MS * 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Region {
    start: usize,
    end: usize,
    protect: u32,
    kind: u32,
    at_us: u64,
}

static REGIONS: RwLock<Vec<Region>> = RwLock::new(Vec::new());

fn now_us() -> u64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed().as_micros() as u64
}

/// What the bytes are checked for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Use {
    /// The caller reads them itself: a kept view is not enough.
    Raw,
    /// [`read`]: the copy itself survives a page gone.
    Guarded,
    /// The caller writes them: only kept private memory.
    Write,
}

fn protect_reads(protect: u32) -> bool {
    protect & (PAGE_GUARD | PAGE_NOACCESS) == 0 && protect & READ_FLAGS != 0
}

fn protect_writes(protect: u32) -> bool {
    protect & (PAGE_GUARD | PAGE_NOACCESS) == 0 && protect & WRITE_FLAGS != 0
}

/// Whether a kept region may answer for `use_`.
fn may_answer(r: &Region, use_: Use) -> bool {
    match use_ {
        Use::Guarded => true,
        Use::Raw => r.kind != MEM_MAPPED,
        Use::Write => r.kind == MEM_PRIVATE,
    }
}

fn answers(r: &Region, use_: Use) -> bool {
    match use_ {
        Use::Write => protect_writes(r.protect),
        Use::Raw | Use::Guarded => protect_reads(r.protect),
    }
}

fn kept(at: usize, end: usize, use_: Use, now: u64, ttl: u64) -> Option<Region> {
    let regions = REGIONS.read().unwrap_or_else(|e| e.into_inner());
    regions
        .iter()
        .find(|r| r.start <= at && end <= r.end && now.saturating_sub(r.at_us) < ttl && may_answer(r, use_))
        .copied()
}

fn keep(r: Region, now: u64, ttl: u64) {
    let mut regions = REGIONS.write().unwrap_or_else(|e| e.into_inner());
    regions.retain(|k| now.saturating_sub(k.at_us) < ttl && !(k.start == r.start && k.end == r.end));
    if regions.len() >= MOST_REGIONS {
        // The oldest goes.
        if let Some(i) = regions.iter().enumerate().min_by_key(|(_, k)| k.at_us).map(|(i, _)| i) {
            regions.swap_remove(i);
        }
    }
    regions.push(r);
}

/// The kernel's answer for the page of `at` (committed only), kept.
fn query(at: usize, now: u64, ttl: u64) -> Option<Region> {
    // SAFETY: plain data, filled by the call.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a query of our own process's address space into a value of ours.
    let got = unsafe { VirtualQuery(at as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) };
    if got == 0 || info.State != MEM_COMMIT {
        return None;
    }
    let start = info.BaseAddress as usize;
    let r = Region {
        start,
        end: start.saturating_add(info.RegionSize),
        protect: info.Protect,
        kind: info.Type,
        at_us: now,
    };
    if ttl > 0 && protect_reads(r.protect) {
        keep(r, now, ttl);
    }
    Some(r)
}

fn check(at: usize, len: usize, use_: Use) -> bool {
    let len = len.max(1);
    let Some(end) = at.checked_add(len) else { return false };
    if at < LOWEST || end > HIGHEST {
        return false;
    }
    let ttl = TTL_US;
    let now = now_us();
    if ttl > 0
        && let Some(r) = kept(at, end, use_, now, ttl)
    {
        return answers(&r, use_);
    }
    match query(at, now, ttl) {
        Some(r) => end <= r.end && answers(&r, use_),
        None => false,
    }
}

/// `[at, at + len)` is committed, readable memory, no guard page: the
/// caller may read it at once. A kept answer is taken only for memory that
/// is not a mapped view (see the module's text).
pub fn readable(at: usize, len: usize) -> bool {
    check(at, len, Use::Raw)
}

/// `[at, at + len)` is committed memory this process may write (read-write
/// or execute-read-write), no guard page. A kept answer is taken only for
/// private memory.
pub fn writable(at: usize, len: usize) -> bool {
    check(at, len, Use::Write)
}

/// Forgets every kept region holding `at` (a copy there failed).
pub fn forget(at: usize) {
    let mut regions = REGIONS.write().unwrap_or_else(|e| e.into_inner());
    regions.retain(|r| !(r.start <= at && at < r.end));
}

/// Copies `buf.len()` bytes at `at` into `buf` after the check; false if
/// the memory is not readable or the copy faulted (then the region is
/// forgotten; part of `buf` may be written).
pub fn read_bytes(at: usize, buf: &mut [u8]) -> bool {
    if buf.is_empty() {
        return true;
    }
    if !check(at, buf.len(), Use::Guarded) {
        return false;
    }
    if guarded_copy(at as *const u8, buf.as_mut_ptr(), buf.len()) {
        return true;
    }
    forget(at);
    forget(at + buf.len() - 1);
    false
}

mod sealed {
    pub trait Sealed {}
}

/// Plain data [`read`] may return: every bit pattern of its size is a valid
/// value (integers, floats, and arrays of them). Sealed: a `bool`, `char`,
/// enum or reference read from title memory could be an invalid value.
pub trait Plain: Copy + sealed::Sealed {}

macro_rules! plain {
    ($($t:ty),*) => {
        $(impl sealed::Sealed for $t {} impl Plain for $t {})*
    };
}
plain!(u8, u16, u32, u64, u128, usize, i8, i16, i32, i64, i128, isize, f32, f64);
impl<T: Plain, const N: usize> sealed::Sealed for [T; N] {}
impl<T: Plain, const N: usize> Plain for [T; N] {}

/// A [`Plain`] value (integers, floats, pointers as integers, arrays of
/// them) at `at`, read after the check through the watched copy.
pub fn read<T: Plain>(at: usize) -> Option<T> {
    let mut value = std::mem::MaybeUninit::<T>::zeroed();
    // SAFETY: the value's own bytes, `size_of::<T>()` of them.
    let bytes = unsafe { std::slice::from_raw_parts_mut(value.as_mut_ptr().cast::<u8>(), size_of::<T>()) };
    if !read_bytes(at, bytes) {
        return None;
    }
    // SAFETY: every byte written by the copy, and `T: Plain` makes any bytes
    // a valid value.
    Some(unsafe { value.assume_init() })
}

// ---------------------------------------------------------------------------
// The watched copy (as `larp_gpu::safecopy`'s, with names of its own).
// ---------------------------------------------------------------------------

#[cfg(target_arch = "x86_64")]
std::arch::global_asm!(
    ".section .text,\"xr\"",
    ".p2align 4",
    ".globl larp_hle_memcheck_copy",
    ".def larp_hle_memcheck_copy; .scl 2; .type 32; .endef",
    ".seh_proc larp_hle_memcheck_copy",
    "larp_hle_memcheck_copy:",
    "push rdi",
    ".seh_pushreg rdi",
    "push rsi",
    ".seh_pushreg rsi",
    ".seh_endprologue",
    "mov rdi, rcx",
    "mov rsi, rdx",
    "mov rcx, r8",
    ".globl larp_hle_memcheck_copy_at",
    "larp_hle_memcheck_copy_at:",
    "rep movsb",
    "xor eax, eax",
    "pop rsi",
    "pop rdi",
    "ret",
    ".globl larp_hle_memcheck_copy_fault",
    "larp_hle_memcheck_copy_fault:",
    "mov eax, 1",
    "pop rsi",
    "pop rdi",
    "ret",
    ".seh_endproc",
);

#[cfg(target_arch = "x86_64")]
unsafe extern "C" {
    /// Copies `len` bytes from `src` to `dst`; 0 if done, 1 if a page
    /// faulted (part of `dst` may be written).
    fn larp_hle_memcheck_copy(dst: *mut u8, src: *const u8, len: usize) -> u32;
    static larp_hle_memcheck_copy_at: u8;
    static larp_hle_memcheck_copy_fault: u8;
}

#[cfg(target_arch = "x86_64")]
fn install_handler() {
    use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, EXCEPTION_IN_PAGE_ERROR, NTSTATUS};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn on_fault(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system passes the exception being dispatched and the
        // faulting thread's context.
        unsafe {
            let r = &*(*info).ExceptionRecord;
            let code = r.ExceptionCode;
            // A guard page's exception is not ours to take (the check refuses
            // guard pages; one made since is its owner's).
            if code != EXCEPTION_ACCESS_VIOLATION as NTSTATUS && code != EXCEPTION_IN_PAGE_ERROR as NTSTATUS {
                return EXCEPTION_CONTINUE_SEARCH;
            }
            let context = &mut *(*info).ContextRecord;
            if context.Rip as usize != std::ptr::addr_of!(larp_hle_memcheck_copy_at) as usize {
                return EXCEPTION_CONTINUE_SEARCH;
            }
            context.Rip = std::ptr::addr_of!(larp_hle_memcheck_copy_fault) as u64;
            EXCEPTION_CONTINUE_EXECUTION
        }
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: the handler moves only a thread that faulted on our copy
    // instruction to that routine's failure return.
    ONCE.call_once(|| unsafe {
        AddVectoredExceptionHandler(1, Some(on_fault));
    });
}

fn guarded_copy(src: *const u8, dst: *mut u8, len: usize) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        install_handler();
        // SAFETY: `dst` is the caller's writable buffer of `len` bytes; a
        // fault reading the source goes to the failure return.
        unsafe { larp_hle_memcheck_copy(dst, src, len) == 0 }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (src, dst, len);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests that allocate and free pages run one at a time (a freed
    /// address could be another test's next allocation).
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn own_memory_reads_and_writes() {
        let data = vec![0x11u8, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
        let at = data.as_ptr() as usize;
        assert!(readable(at, data.len()));
        assert!(writable(at, data.len()));
        assert_eq!(read::<u32>(at), Some(0x4433_2211));
        // Asked twice: the second is a kept answer (private heap memory).
        assert!(readable(at + 4, 4));
        let mut buf = [0u8; 8];
        assert!(read_bytes(at, &mut buf));
        assert_eq!(buf.as_slice(), data.as_slice());
        assert_eq!(read::<[u8; 8]>(at), Some([0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]));
        assert_eq!(read::<[u16; 2]>(at), Some([0x2211, 0x4433]));
    }

    #[test]
    fn low_and_wrapping_addresses_refused() {
        assert!(!readable(0, 4));
        assert!(!readable(0x1000, 4));
        assert!(!readable(usize::MAX - 2, 8));
        assert_eq!(read::<u64>(0x10), None);
    }

    #[test]
    fn reserved_memory_refused_and_a_faulting_copy_survives() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_DECOMMIT, MEM_RELEASE, MEM_RESERVE, VirtualAlloc, VirtualFree};
        // SAFETY: a fresh reservation of ours (it stays ours to the end, so
        // no other test gets these addresses).
        let base = unsafe { VirtualAlloc(std::ptr::null(), 0x20000, MEM_RESERVE, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0);
        assert!(!readable(base, 4));
        assert_eq!(read::<u32>(base), None);
        // Commit the first page, read it (kept), then decommit it: the kept
        // answer is used and the copy fails instead of crashing.
        // SAFETY: inside our reservation.
        let page = unsafe { VirtualAlloc(base as *const _, 0x1000, MEM_COMMIT, PAGE_READWRITE) } as usize;
        assert_eq!(page, base);
        // SAFETY: committed just above.
        unsafe { (base as *mut u32).write(7) };
        assert_eq!(read::<u32>(base), Some(7));
        // SAFETY: our own page, no reference into it remains.
        assert_ne!(unsafe { VirtualFree(base as *mut _, 0x1000, MEM_DECOMMIT) }, 0);
        assert_eq!(read::<u32>(base), None, "a copy from a page gone fails");
        assert!(!readable(base, 4));
        assert_eq!(read::<u32>(base), None);
        // SAFETY: our own reservation.
        unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
        forget(base);
    }

    #[test]
    fn guard_and_no_access_refused() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, VirtualAlloc, VirtualFree};
        for protect in [PAGE_NOACCESS, PAGE_READWRITE | PAGE_GUARD] {
            // SAFETY: a fresh allocation of ours.
            let base = unsafe { VirtualAlloc(std::ptr::null(), 0x1000, MEM_RESERVE | MEM_COMMIT, protect) } as usize;
            assert_ne!(base, 0);
            assert!(!readable(base, 4));
            assert!(!writable(base, 4));
            assert_eq!(read::<u32>(base), None);
            // SAFETY: our own allocation.
            unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
            forget(base);
        }
    }

    #[test]
    fn read_only_is_readable_not_writable() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, VirtualAlloc, VirtualFree};
        // SAFETY: a fresh allocation of ours.
        let base = unsafe { VirtualAlloc(std::ptr::null(), 0x1000, MEM_RESERVE | MEM_COMMIT, PAGE_READONLY) } as usize;
        assert_ne!(base, 0);
        assert!(readable(base, 4));
        assert!(!writable(base, 4));
        assert_eq!(read::<u32>(base), Some(0));
        // SAFETY: our own allocation.
        unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
        forget(base);
    }
}
