//! A memory dump of the process when an exception nobody handles is about
//! to end it, next to the crash log, so a crash can be studied in a
//! debugger (WinDbg, Visual Studio) and not from its registers alone.
//!
//! `LARP_CRASH_DUMP`:
//! - unset or `small` (the default): threads and their stacks, the memory
//!   their registers and stacks point at, the modules' data sections (the
//!   title's globals among them) and the address space's layout. About
//!   250 MB on 1.0.2.1 in the world.
//! - `full`: all of the process's memory, as large as the process (often
//!   over 10 GB).
//! - `0`: none.
//!
//! The dump is written by a thread of its own, with a fresh stack (the
//! faulting thread may have none left), while the faulting thread waits.
//! It is written as `….dmp.part` and named `….dmp` only once it is whole,
//! so a process ended while writing (the title's watchdog, during a long
//! `full` dump) leaves no cut-off file that looks like a dump. The newest
//! [`KEEP`] dumps are kept; older ones, and leftover parts, are deleted.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::System::Diagnostics::Debug::{
    EXCEPTION_POINTERS, MINIDUMP_EXCEPTION_INFORMATION, MINIDUMP_TYPE, MiniDumpWithDataSegs,
    MiniDumpWithFullMemory, MiniDumpWithFullMemoryInfo, MiniDumpWithHandleData,
    MiniDumpWithIndirectlyReferencedMemory, MiniDumpWithThreadInfo, MiniDumpWithUnloadedModules,
    MiniDumpWriteDump,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId};

/// Dumps kept in the folder; the oldest beyond these are deleted.
const KEEP: usize = 3;
/// The file names' start, to find our dumps among other files.
const PREFIX: &str = "crash-";
/// A dump being written, until it is whole.
const PART: &str = ".part";
/// The dump thread's stack.
const STACK: usize = 1 << 20;

/// What `LARP_CRASH_DUMP` asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Off,
    Small,
    Full,
}

impl Kind {
    /// From the variable's value; anything unknown is the default.
    pub(crate) fn parse(value: Option<&str>) -> Kind {
        match value.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("0" | "off" | "none") => Kind::Off,
            Some("full") => Kind::Full,
            _ => Kind::Small,
        }
    }

    fn from_env() -> Kind {
        Kind::parse(std::env::var("LARP_CRASH_DUMP").ok().as_deref())
    }

    fn flags(self) -> MINIDUMP_TYPE {
        let common = MiniDumpWithThreadInfo
            | MiniDumpWithUnloadedModules
            | MiniDumpWithHandleData
            | MiniDumpWithFullMemoryInfo;
        match self {
            Kind::Full => common | MiniDumpWithFullMemory,
            _ => common | MiniDumpWithDataSegs | MiniDumpWithIndirectlyReferencedMemory,
        }
    }
}

/// Writes a dump for the exception `info` into `folder`, once per process
/// (a second fault while dumping, or the title's filter after ours, writes
/// none). Returns the file and its size, or why there is none.
///
/// # Safety
/// `info` is null or comes from the system, for an exception being
/// dispatched on this thread.
pub(crate) unsafe fn write(folder: &Path, info: *const EXCEPTION_POINTERS) -> Result<(PathBuf, u64), String> {
    static DONE: AtomicBool = AtomicBool::new(false);
    let kind = Kind::from_env();
    if kind == Kind::Off {
        return Err("off (LARP_CRASH_DUMP=0)".into());
    }
    if DONE.swap(true, Ordering::AcqRel) {
        return Err("one already written by this process".into());
    }
    // The dump names the faulting thread: this one.
    // SAFETY: no arguments.
    let thread = unsafe { GetCurrentThreadId() };
    let owned = folder.to_path_buf();
    let address = info as usize;
    let spawned = std::thread::Builder::new()
        .name("larp-crash-dump".into())
        .stack_size(STACK)
        .spawn(move || {
            // SAFETY: forwarded from the caller; the faulting thread waits
            // in `join` below, so the exception's pointers stay valid.
            unsafe { write_to(&owned, kind, thread, address as *const EXCEPTION_POINTERS) }
        });
    match spawned {
        Ok(handle) => handle.join().unwrap_or_else(|_| Err("the dump's thread panicked".into())),
        // No thread to be had: on this one, then, whatever stack it has left.
        // SAFETY: forwarded from the caller.
        Err(_) => unsafe { write_to(folder, kind, thread, info) },
    }
}

/// Writes the dump of exception `info` on thread `thread` into `folder`.
///
/// # Safety
/// See [`write`]; `info`, if not null, stays valid while this runs.
unsafe fn write_to(
    folder: &Path,
    kind: Kind,
    thread: u32,
    info: *const EXCEPTION_POINTERS,
) -> Result<(PathBuf, u64), String> {
    use std::os::windows::io::AsRawHandle;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    // SAFETY: no arguments.
    let pid = unsafe { GetCurrentProcessId() };
    let path = folder.join(format!("{PREFIX}{now}-{pid}.dmp"));
    let part = folder.join(format!("{PREFIX}{now}-{pid}.dmp{PART}"));
    let file = std::fs::File::create(&part).map_err(|e| format!("{}: {e}", part.display()))?;
    let exception = MINIDUMP_EXCEPTION_INFORMATION {
        ThreadId: thread,
        ExceptionPointers: info.cast_mut(),
        ClientPointers: 0,
    };
    // SAFETY: our own process and an open file; the exception's pointers
    // are in this process (ClientPointers 0) and live while this runs.
    let ok = unsafe {
        MiniDumpWriteDump(
            GetCurrentProcess(),
            pid,
            file.as_raw_handle(),
            kind.flags(),
            if info.is_null() { std::ptr::null() } else { &exception },
            std::ptr::null(),
            std::ptr::null(),
        )
    } != 0;
    if !ok {
        let error = std::io::Error::last_os_error();
        drop(file);
        let _ = std::fs::remove_file(&part);
        return Err(format!("MiniDumpWriteDump: {error}"));
    }
    let size = file.metadata().map_or(0, |m| m.len());
    drop(file);
    std::fs::rename(&part, &path).map_err(|e| format!("{} to {}: {e}", part.display(), path.display()))?;
    prune(folder, KEEP);
    Ok((path, size))
}

/// Deletes all but the newest `keep` of our dumps in `folder` (by name,
/// which starts with the time), and the parts of dumps never finished.
fn prune(folder: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    let mut dumps: Vec<(u64, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            if name.starts_with(PREFIX) && name.ends_with(PART) {
                let _ = std::fs::remove_file(e.path());
                return None;
            }
            let time = name.strip_prefix(PREFIX)?.strip_suffix(".dmp")?.split('-').next()?.parse().ok()?;
            Some((time, e.path()))
        })
        .collect();
    dumps.sort();
    let excess = dumps.len().saturating_sub(keep);
    for (_, path) in dumps.into_iter().take(excess) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert_eq!(Kind::parse(None), Kind::Small);
        assert_eq!(Kind::parse(Some("small")), Kind::Small);
        assert_eq!(Kind::parse(Some(" FULL ")), Kind::Full);
        assert_eq!(Kind::parse(Some("0")), Kind::Off);
        assert_eq!(Kind::parse(Some("off")), Kind::Off);
        assert_eq!(Kind::parse(Some("what")), Kind::Small);
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("larp-dump-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A small dump of this test process, with no exception: a real
    /// minidump file ("MDMP").
    #[test]
    fn writes_a_minidump() {
        let dir = folder("write");
        // SAFETY: no exception pointers.
        let (path, size) = unsafe { write_to(&dir, Kind::Small, GetCurrentThreadId(), std::ptr::null()) }.unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..4], b"MDMP");
        assert_eq!(size, bytes.len() as u64);
        assert_eq!(path.extension().unwrap(), "dmp");
        // Named whole: no part left.
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Through [`write`]: on the dump's own thread, naming this one.
    #[test]
    fn writes_on_its_own_thread() {
        let dir = folder("thread");
        // SAFETY: no exception pointers.
        let (path, _) = unsafe { write(&dir, std::ptr::null()) }.unwrap();
        assert_eq!(&std::fs::read(&path).unwrap()[..4], b"MDMP");
        // SAFETY: as above.
        assert!(unsafe { write(&dir, std::ptr::null()) }.is_err(), "one a process");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keeps_the_newest() {
        let dir = folder("prune");
        for t in [10, 30, 20, 40] {
            std::fs::write(dir.join(format!("{PREFIX}{t}-1.dmp")), b"x").unwrap();
        }
        std::fs::write(dir.join("other.dmp"), b"x").unwrap();
        std::fs::write(dir.join(format!("{PREFIX}50-1.dmp{PART}")), b"x").unwrap();
        prune(&dir, 2);
        let mut left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["crash-30-1.dmp", "crash-40-1.dmp", "other.dmp"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
