use std::cell::RefCell;
use std::fs;

use windows::Win32::Foundation::{E_ABORT, E_INVALIDARG};

use super::*;

const PSO: &str = "0123456789abcdef0123456789abcdef";
const A: WindowsIdentity = WindowsIdentity {
    adapter: [0xA1; 32],
    driver: 10,
    pix: false,
};
const BLOB_A: &[u8] = b"driver blob made by A";
const BLOB_B: &[u8] = b"driver blob made by B";

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(format!("larp-pso-test-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Call<T> {
    Accepted(T),
    Rejected(T),
    Compiled,
}

#[derive(Default)]
struct Driver(RefCell<Vec<Call<Vec<u8>>>>);

impl Driver {
    fn request(&self, store: &Store, own: &[u8], warmup: bool) -> bool {
        let (result, skipped) = unless_on_disk(warmup, || {
            pipeline_in(
                Some(store),
                PSO,
                "graphics",
                |cached| {
                    let mut calls = self.0.borrow_mut();
                    match cached {
                        Some(cached) if cached == own => {
                            calls.push(Call::Accepted(cached.to_vec()))
                        }
                        Some(cached) => {
                            calls.push(Call::Rejected(cached.to_vec()));
                            return Err(E_INVALIDARG.into());
                        }
                        None => calls.push(Call::Compiled),
                    }
                    Ok(Arc::<[u8]>::from(own))
                },
                |pso| Ok(pso.clone()),
            )
        });
        if skipped {
            assert_eq!(result.unwrap_err().code(), E_ABORT);
        } else {
            assert_eq!(&*result.unwrap(), own);
        }
        skipped
    }

    fn assert_calls(&self, expected: &[Call<&[u8]>]) {
        let calls = self.0.take();
        let actual: Vec<_> = calls
            .iter()
            .map(|call| match call {
                Call::Accepted(blob) => Call::Accepted(blob.as_slice()),
                Call::Rejected(blob) => Call::Rejected(blob.as_slice()),
                Call::Compiled => Call::Compiled,
            })
            .collect();
        assert_eq!(actual, expected);
    }
}

fn disk(root: &Path, identity: WindowsIdentity) -> Store {
    Store::new(root, Scope::NativeWindows(Some(identity)))
}

fn entry(store: &Store) -> PathBuf {
    path_of(store.entries.as_deref().unwrap(), PSO)
}

fn await_persistence(store: &Store, blob: &[u8]) {
    let path = entry(store);
    let bytes = [header(blob).as_slice(), blob].concat();
    let began = Instant::now();
    loop {
        if fs::read(&path).is_ok_and(|actual| actual == bytes) {
            break;
        }
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "entry did not reach disk: {path:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn resident_warmup_materializes_a_graphics_blob_that_default_warmup_skips() {
    use super::super::make::Pending;

    let scratch = Scratch::new();
    let driver = Driver::default();
    let first_run = disk(&scratch.0, A);
    assert!(!driver.request(&first_run, BLOB_A, true));
    driver.assert_calls(&[Call::Compiled]);
    await_persistence(&first_run, BLOB_A);
    drop(first_run);

    let store = disk(&scratch.0, A);
    let default = Pending::new(Vec::new(), None);
    assert!(driver.request(&store, BLOB_A, default.needs_blob_only(false)));
    driver.assert_calls(&[]);
    assert!(default.release_if_unasked(false));

    let resident = Pending::new(Vec::new(), None);
    assert!(!driver.request(&store, BLOB_A, resident.needs_blob_only(true)));
    driver.assert_calls(&[Call::Accepted(BLOB_A)]);
    assert!(!resident.release_if_unasked(true));
}

fn a_b_a(identity_b: WindowsIdentity) {
    let scratch = Scratch::new();
    let driver = Driver::default();

    let a = disk(&scratch.0, A);
    assert!(
        !driver.request(&a, BLOB_A, true),
        "A's initial warmup must miss"
    );
    driver.assert_calls(&[Call::Compiled]);
    await_persistence(&a, BLOB_A);
    drop(a);

    let b = disk(&scratch.0, identity_b);
    assert!(
        !b.on_disk(PSO),
        "A's on-disk blob must not be a warmup hit for B"
    );
    assert!(!driver.request(&b, BLOB_B, true));
    driver.assert_calls(&[Call::Compiled]);
    await_persistence(&b, BLOB_B);
    drop(b);

    // Reopen with empty in-memory queues. Both entries must survive on disk.
    let a = disk(&scratch.0, A);
    let b = disk(&scratch.0, identity_b);
    for (store, blob) in [(&a, BLOB_A), (&b, BLOB_B)] {
        assert!(
            driver.request(store, blob, true),
            "warmup must find this configuration's file"
        );
        driver.assert_calls(&[]);
        assert!(!driver.request(store, blob, false));
        driver.assert_calls(&[Call::Accepted(blob)]);
    }
}

#[test]
fn adapter_change_preserves_both_blob_sets() {
    a_b_a(WindowsIdentity {
        adapter: [0xB2; 32],
        ..A
    });
}

#[test]
fn driver_change_preserves_both_blob_sets() {
    a_b_a(WindowsIdentity { driver: 20, ..A });
}

#[test]
fn pix_change_preserves_both_blob_sets() {
    a_b_a(WindowsIdentity { pix: true, ..A });
}

#[test]
fn legacy_windows_blobs_are_ignored_and_incomplete_identity_reuses_only_memory() {
    let scratch = Scratch::new();
    let driver = Driver::default();
    let legacy_blobs = [
        ("blobs", b"legacy default blob".as_slice()),
        ("blobs-pix", b"legacy PIX blob".as_slice()),
    ];
    for (folder, blob) in legacy_blobs {
        write(&scratch.0.join(folder), PSO, blob, false);
    }

    let memory = Store::new(&scratch.0, Scope::NativeWindows(None));
    assert!(memory.entries.is_none());
    assert!(!driver.request(&memory, BLOB_A, true));
    driver.assert_calls(&[Call::Compiled]);
    assert!(driver.request(&memory, BLOB_A, true));
    assert!(!driver.request(&memory, BLOB_A, false));
    driver.assert_calls(&[Call::Accepted(BLOB_A)]);
    drop(memory);

    let next_process = Store::new(&scratch.0, Scope::NativeWindows(None));
    assert!(!next_process.on_disk(PSO));
    assert_eq!(
        fs::read_dir(&scratch.0).unwrap().count(),
        legacy_blobs.len()
    );
    assert!(!driver.request(&next_process, BLOB_B, false));
    driver.assert_calls(&[Call::Compiled]);

    for pix in [false, true] {
        let store = disk(&scratch.0, WindowsIdentity { pix, ..A });
        assert!(!driver.request(&store, BLOB_A, true));
        driver.assert_calls(&[Call::Compiled]);
        await_persistence(&store, BLOB_A);
    }
    for (folder, blob) in legacy_blobs {
        assert_eq!(
            fs::read(path_of(&scratch.0.join(folder), PSO)).unwrap(),
            [header(blob).as_slice(), blob].concat()
        );
    }
}

#[test]
fn corrupt_or_refused_blob_is_repaired_once_and_other_scope_stays_warm() {
    let scratch = Scratch::new();
    let driver = Driver::default();
    let identity_b = WindowsIdentity { driver: 20, ..A };
    for (identity, blob) in [(A, BLOB_A), (identity_b, BLOB_B)] {
        let store = disk(&scratch.0, identity);
        driver.request(&store, blob, false);
        driver.assert_calls(&[Call::Compiled]);
        await_persistence(&store, blob);
    }

    let a = disk(&scratch.0, A);
    let path = entry(&a);
    let mut broken = fs::read(&path).unwrap();
    broken[HEADER] ^= 1;
    fs::write(&path, broken).unwrap();
    assert!(
        a.on_disk(PSO),
        "prewarm stat still sees a file of the expected size"
    );
    driver.request(&a, BLOB_A, false);
    driver.assert_calls(&[Call::Compiled]); // The failed checksum stopped the driver call.
    await_persistence(&a, BLOB_A);
    drop(a);

    let a = disk(&scratch.0, A);
    driver.request(&a, BLOB_A, false);
    driver.assert_calls(&[Call::Accepted(BLOB_A)]);

    let incompatible = b"intact blob the test driver will reject";
    write(a.entries.as_deref().unwrap(), PSO, incompatible, true);
    driver.request(&a, BLOB_A, false);
    driver.assert_calls(&[Call::Rejected(incompatible), Call::Compiled]);
    await_persistence(&a, BLOB_A);
    drop(a);

    let a = disk(&scratch.0, A);
    let b = disk(&scratch.0, identity_b);
    driver.request(&a, BLOB_A, false);
    driver.request(&b, BLOB_B, false);
    driver.assert_calls(&[Call::Accepted(BLOB_A), Call::Accepted(BLOB_B)]);
}

#[test]
fn wine_preserves_existing_blob_paths_and_reads() {
    let scratch = Scratch::new();
    let driver = Driver::default();
    let build = "0123456789abcdef";
    for (pix, vkd3d, folder) in [
        (false, None, "blobs"),
        (false, Some(build), "blobs-0123456789abcdef"),
        (true, Some(build), "blobs-pix"),
    ] {
        let legacy = scratch.0.join(folder);
        write(&legacy, PSO, BLOB_A, false);
        let store = Store::new(&scratch.0, Scope::Wine { pix, vkd3d });
        assert_eq!(store.entries.as_deref(), Some(legacy.as_path()));
        assert!(driver.request(&store, BLOB_A, true));
        driver.assert_calls(&[]);
        driver.request(&store, BLOB_A, false);
        driver.assert_calls(&[Call::Accepted(BLOB_A)]);
    }
}

#[test]
fn pipeline_blobs_switch_turns_off_only_on_zero_or_off() {
    assert!(blobs_switch(None));
    assert!(blobs_switch(Some("1")));
    assert!(blobs_switch(Some("")));
    assert!(!blobs_switch(Some("0")));
    assert!(!blobs_switch(Some(" 0 ")));
    assert!(!blobs_switch(Some("OFF")));
}

#[test]
fn queue_budget_allows_oversized_empty_blob_rejects_when_full_and_recovers() {
    let budget = QueueBudget::new(1024);
    assert!(budget.try_acquire(4096));
    assert!(!budget.try_acquire(1));
    budget.release(4096);
    assert!(budget.try_acquire(512));
    assert!(budget.try_acquire(512));
    assert!(!budget.try_acquire(1));
    budget.release(512);
    assert!(budget.try_acquire(256));
}

fn dropped_serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[test]
fn blobs_skip_persistence_without_blocking_when_budget_is_saturated() {
    let _serial = dropped_serial();
    let scratch = Scratch::new();
    let store = disk(&scratch.0, A);
    let budget = Arc::new(QueueBudget::new(1024));
    assert!(budget.try_acquire(1024));

    let blob: Arc<[u8]> = Arc::from(BLOB_A);
    assert!(!keep_with_budget(&store, &budget, PSO, blob.clone(), false));
    assert!(!entry(&store).exists());
    assert!(store.pending.lock().unwrap_or_else(|e| e.into_inner()).is_empty());
    assert_eq!(budget.used(), 1024);

    // Process-only stores without a disk scope still retain blobs in memory.
    let mem_only = Store::new(&scratch.0, Scope::NativeWindows(None));
    assert!(keep_with_budget(&mem_only, &budget, PSO, blob, false));
    assert!(mem_only.pending.lock().unwrap_or_else(|e| e.into_inner()).contains_key(PSO));
    budget.release(1024);
    assert_eq!(budget.used(), 0);
}

#[test]
fn writer_releases_injected_budget_on_success_failure_and_shutdown() {
    let scratch = Scratch::new();
    let blob: Arc<[u8]> = Arc::from(BLOB_A);

    // 1. End-to-end successful write through the background writer releases the injected budget.
    let store = disk(&scratch.0, A);
    let budget = Arc::new(QueueBudget::new(1024));
    assert!(keep_with_budget(&store, &budget, PSO, blob.clone(), false));
    await_persistence(&store, BLOB_A);
    let began = Instant::now();
    while budget.used() != 0 {
        assert!(began.elapsed() < Duration::from_secs(5), "writer did not release injected budget");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(store.pending.lock().unwrap_or_else(|e| e.into_inner()).is_empty());

    // 2. Missing writer (sender == None) and disconnected receiver both release both
    //    `pending` and the reservation immediately without leaking budget.
    let send_fail_store = disk(&scratch.0, WindowsIdentity { driver: 20, ..A });
    assert!(!keep_with_sender(&send_fail_store, BudgetRef::Shared(Arc::clone(&budget)), None, PSO, blob.clone(), false));
    assert_eq!(budget.used(), 0);
    assert!(send_fail_store.pending.lock().unwrap_or_else(|e| e.into_inner()).is_empty());

    let (tx, rx) = std::sync::mpsc::channel::<Job>();
    drop(rx);
    let tx = Mutex::new(tx);
    assert!(!keep_with_sender(
        &send_fail_store,
        BudgetRef::Shared(Arc::clone(&budget)),
        Some(&tx),
        PSO,
        blob.clone(),
        false,
    ));
    assert_eq!(budget.used(), 0);
    assert!(send_fail_store.pending.lock().unwrap_or_else(|e| e.into_inner()).is_empty());

    // 3. Writer I/O failure (entries dir points to a regular file) still calls `forget`
    //    and returns used bytes and `pending` back to empty/0.
    let blocking_file = scratch.0.join("not-a-directory");
    fs::write(&blocking_file, b"occupies path").unwrap();
    let mut bad_store = disk(&scratch.0, WindowsIdentity { driver: 30, ..A });
    bad_store.entries = Some(blocking_file);
    let (tx, rx) = std::sync::mpsc::channel::<Job>();
    let tx = Mutex::new(tx);
    assert!(keep_with_sender(
        &bad_store,
        BudgetRef::Shared(Arc::clone(&budget)),
        Some(&tx),
        PSO,
        blob.clone(),
        false,
    ));
    assert_eq!(budget.used(), blob.len());
    run_job(rx.recv().unwrap());
    assert_eq!(budget.used(), 0);
    assert!(bad_store.pending.lock().unwrap_or_else(|e| e.into_inner()).is_empty());

    // 4. Receiver shutdown before draining queued jobs drops `Reservation` tokens
    //    and returns used bytes to 0.
    assert!(keep_with_sender(
        &send_fail_store,
        BudgetRef::Shared(Arc::clone(&budget)),
        Some(&tx),
        PSO,
        blob.clone(),
        false,
    ));
    assert_eq!(budget.used(), blob.len());
    drop(rx);
    assert_eq!(budget.used(), 0);
}

#[test]
fn budget_has_room_tracks_limit_and_recovery() {
    assert_eq!(WRITER_BUDGET.limit, 64 << 20);
    assert!(budget_has_room());

    let budget = QueueBudget::new(1024);
    assert!(budget.has_room());
    assert!(budget.try_acquire(512));
    assert!(budget.has_room());
    assert!(budget.try_acquire(512));
    assert!(!budget.has_room());
    budget.release(512);
    assert!(budget.has_room());
    budget.release(512);
    assert!(budget.has_room());

    // An oversized empty-queue write also saturates `has_room` until drained.
    assert!(budget.try_acquire(4096));
    assert!(!budget.has_room());
    budget.release(4096);
    assert!(budget.has_room());
}

#[test]
fn dropped_counter_increments_on_saturation_and_appears_in_counts_log() {
    let _serial = dropped_serial();
    let scratch = Scratch::new();
    let store = disk(&scratch.0, A);
    let budget = Arc::new(QueueBudget::new(1024));
    let blob: Arc<[u8]> = Arc::from(BLOB_A);
    let before = COUNTS.dropped.load(Relaxed);

    assert!(budget.try_acquire(1024));
    assert!(!budget.has_room());
    assert!(!keep_with_budget(&store, &budget, PSO, blob.clone(), false));
    assert_eq!(COUNTS.dropped.load(Relaxed), before + 1);
    assert!(!keep_with_budget(&store, &budget, PSO, blob.clone(), false));
    assert_eq!(COUNTS.dropped.load(Relaxed), before + 2);

    // Memory-only stores and non-budget send failures do not count as budget drops.
    let mem_only = Store::new(&scratch.0, Scope::NativeWindows(None));
    assert!(keep_with_budget(&mem_only, &budget, PSO, blob.clone(), false));
    assert_eq!(COUNTS.dropped.load(Relaxed), before + 2);

    budget.release(1024);
    assert!(budget.has_room());
    assert!(!keep_with_sender(
        &store,
        BudgetRef::Shared(Arc::clone(&budget)),
        None,
        PSO,
        blob.clone(),
        false,
    ));
    assert_eq!(COUNTS.dropped.load(Relaxed), before + 2);

    let (tx, rx) = std::sync::mpsc::channel::<Job>();
    drop(rx);
    let tx = Mutex::new(tx);
    assert!(!keep_with_sender(
        &store,
        BudgetRef::Shared(Arc::clone(&budget)),
        Some(&tx),
        PSO,
        blob,
        false,
    ));
    assert_eq!(COUNTS.dropped.load(Relaxed), before + 2);

    struct DroppedField(Option<u64>);
    impl tracing::field::Visit for DroppedField {
        fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
            if field.name() == "dropped" {
                self.0 = Some(value);
            }
        }

        fn record_debug(
            &mut self,
            _field: &tracing::field::Field,
            _value: &dyn std::fmt::Debug,
        ) {
        }
    }

    struct Capture(Arc<Mutex<Option<u64>>>);
    impl tracing::Subscriber for Capture {
        fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
            *metadata.level() <= tracing::Level::DEBUG
        }

        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }

        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

        fn event(&self, event: &tracing::Event<'_>) {
            let mut visitor = DroppedField(None);
            event.record(&mut visitor);
            if let Some(dropped) = visitor.0 {
                *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(dropped);
            }
        }

        fn enter(&self, _: &tracing::span::Id) {}

        fn exit(&self, _: &tracing::span::Id) {}
    }

    let logged = Arc::new(Mutex::new(None));
    tracing::subscriber::with_default(Capture(Arc::clone(&logged)), || say("saturation test"));
    assert_eq!(*logged.lock().unwrap_or_else(|e| e.into_inner()), Some(before + 2));
}

/// The only user of [`in_play`] among the tests, so no other test writes
/// these counters.
#[test]
fn in_play_splits_creations_from_their_blob_and_compiled() {
    let scratch = Scratch::new();
    let store = disk(&scratch.0, A);
    let driver = Driver::default();
    let (before_from_blob, before_compiled) = in_play_counts();

    // No entry yet: compiled without one, its blob kept for the next.
    in_play(|| driver.request(&store, BLOB_A, false));
    // The kept blob: created from it.
    in_play(|| driver.request(&store, BLOB_A, false));
    driver.assert_calls(&[Call::Compiled, Call::Accepted(BLOB_A)]);

    let (from_blob, compiled) = in_play_counts();
    assert_eq!(compiled.n, before_compiled.n + 1);
    assert_eq!(from_blob.n, before_from_blob.n + 1);
    assert!(compiled.total_ms >= before_compiled.total_ms);
    assert!(from_blob.total_ms >= before_from_blob.total_ms);

    // Outside `in_play` a creation is not counted.
    driver.request(&store, BLOB_A, false);
    driver.assert_calls(&[Call::Accepted(BLOB_A)]);
    assert_eq!(in_play_counts(), (from_blob, compiled));
}
