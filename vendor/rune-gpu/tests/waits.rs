//! A frame never waits for a thread that Windows leaves without a processor. Needs no graphics
//! card: `cargo test -p rune-gpu --test waits`.

#![cfg(target_os = "windows")]
#![allow(unsafe_code)]

use std::os::windows::io::AsRawHandle;
use std::sync::{Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

use rune_gpu::builtin_dxbc::Kept;
use rune_gpu::dx12::pipeline::CompileTurn;
use rune_win32::Win32::System::Threading::{
    GetCurrentThread, GetThreadPriority, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
    THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL,
};

fn priority() -> i32 {
    // SAFETY: the calling thread's pseudo-handle.
    unsafe { GetThreadPriority(GetCurrentThread()) }
}

fn set(level: i32) {
    // SAFETY: the calling thread's pseudo-handle.
    assert_ne!(unsafe { SetThreadPriority(GetCurrentThread(), level) }, 0);
}

/// The turns are the process's, so the tests that count them run one at a time.
fn alone() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(|e| e.into_inner())
}

fn wait_until(what: &str, mut met: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !met() {
        assert!(Instant::now() < until, "{what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_low_thread_compiles_at_normal_priority_and_goes_back() {
    let _alone = alone();
    let turn = CompileTurn::take();
    assert_eq!(priority(), THREAD_PRIORITY_NORMAL);
    let (low, lowered) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        set(THREAD_PRIORITY_BELOW_NORMAL);
        low.send(()).unwrap();
        let turn = CompileTurn::take();
        let during = priority();
        drop(turn);
        (during, priority())
    });
    lowered.recv().unwrap();
    // Lifted while it still waits, or it could get the lock and then no processor.
    // SAFETY: the worker's own handle, open until it's joined.
    wait_until("it waits below normal", || unsafe {
        GetThreadPriority(worker.as_raw_handle()) == THREAD_PRIORITY_NORMAL
    });
    drop(turn);
    assert_eq!(
        worker.join().unwrap(),
        (THREAD_PRIORITY_NORMAL, THREAD_PRIORITY_BELOW_NORMAL)
    );

    // Under a job that limits priorities, as a test runner's can, this stays at normal.
    set(THREAD_PRIORITY_ABOVE_NORMAL);
    let raised = priority();
    let turn = CompileTurn::take();
    assert_eq!(priority(), raised);
    drop(turn);
    assert_eq!(priority(), raised);
}

#[test]
fn a_low_thread_lets_a_waiting_frame_go_first() {
    static ORDER: Mutex<Vec<&str>> = Mutex::new(Vec::new());
    let _alone = alone();
    let turn = CompileTurn::take();
    let (low, lowered) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        set(THREAD_PRIORITY_BELOW_NORMAL);
        low.send(()).unwrap();
        let _turn = CompileTurn::take();
        ORDER.lock().unwrap().push("worker");
    });
    lowered.recv().unwrap();
    // SAFETY: the worker's own handle, open until it's joined.
    wait_until("the worker never asked", || unsafe {
        GetThreadPriority(worker.as_raw_handle()) == THREAD_PRIORITY_NORMAL
    });
    // The worker asked first, and has had time to queue for the lock if it would.
    std::thread::sleep(Duration::from_millis(50));
    let frame = std::thread::spawn(|| {
        let _turn = CompileTurn::take();
        ORDER.lock().unwrap().push("frame");
    });
    wait_until("the frame never asked", || CompileTurn::ahead() == 2);
    drop(turn);
    frame.join().unwrap();
    worker.join().unwrap();
    assert_eq!(*ORDER.lock().unwrap(), ["frame", "worker"]);
    assert_eq!(CompileTurn::ahead(), 0);
}

#[test]
fn a_shader_in_the_making_holds_up_no_other() {
    static KEPT: Kept = Kept::new();
    let first = KEPT.get(1, || Some(vec![1])).unwrap();
    let (making, started) = mpsc::channel();
    let (finish, finished) = mpsc::channel::<()>();
    let worker = std::thread::spawn(move || {
        KEPT.get(2, || {
            making.send(()).unwrap();
            finished.recv().unwrap();
            Some(vec![2])
        })
        .unwrap()
    });
    started.recv().unwrap();
    // On a thread of its own, so that a wait fails the test instead of hanging it.
    let (done, answers) = mpsc::channel();
    std::thread::spawn(move || {
        let again = KEPT.get(1, || unreachable!("it's kept")).unwrap();
        let other = KEPT.get(3, || Some(vec![3])).unwrap();
        let same = KEPT.get(2, || Some(vec![2])).unwrap();
        done.send((again, other, same)).unwrap();
    });
    let answers = answers.recv_timeout(Duration::from_secs(20));
    finish.send(()).unwrap();
    let late = worker.join().unwrap();
    let (again, other, same) = answers.expect("waited for a shader it doesn't need");
    assert!(std::ptr::eq(again, first));
    assert_eq!(other, [3]);
    assert!(std::ptr::eq(late, same), "both hold the one that was first");
    assert!(KEPT.get(4, || None).is_none());
}
