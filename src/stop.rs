//! One process, one selection. The console handler only touches static storage.
//! The WinRT delegate keeps its own admission state even after revocation.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use windows::{
    Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler},
    core::BOOL,
};

static CANCEL: AtomicBool = AtomicBool::new(false);

extern "system" fn control(event: u32) -> BOOL {
    // No allocations, user callbacks, COM, locks or fallible work on the OS thread.
    let stop = matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT);
    if stop {
        CANCEL.store(true, Ordering::SeqCst);
    }
    stop.into()
}

thread_local! {
    // Media owners observe this selection's cancellation on their own MTAs.
    // A sealed writer keeps its own permits and can finish independently.
    static SESSION: std::cell::RefCell<Option<std::sync::Arc<AtomicBool>>> = const {std::cell::RefCell::new(None)};
}

pub(crate) fn scoped<T>(flag: std::sync::Arc<AtomicBool>, work: impl FnOnce() -> T) -> T {
    struct Restore(Option<std::sync::Arc<AtomicBool>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            SESSION.set(self.0.take());
        }
    }
    let _restore = Restore(SESSION.replace(Some(flag)));
    work()
}

pub(crate) fn cancelled() -> bool {
    CANCEL.load(Ordering::SeqCst)
        || SESSION.with_borrow(|flag| flag.as_ref().is_some_and(|f| f.load(Ordering::Acquire)))
}

pub(crate) struct Console;
impl Console {
    pub(crate) fn install() -> windows::core::Result<Self> {
        // SAFETY: static code and storage outlive any in-flight console notification.
        unsafe { SetConsoleCtrlHandler(Some(control), true)? };
        Ok(Self)
    }
}
impl Drop for Console {
    fn drop(&mut self) {
        // SAFETY: revoke precisely the handler installed by this guard.
        let _ = unsafe { SetConsoleCtrlHandler(Some(control), false) };
    }
}

const CLOSED: usize = 1 << (usize::BITS - 1);
#[derive(Default)]
pub(crate) struct Gate {
    state: AtomicUsize,
    lost: AtomicBool,
}

struct Visit<'a>(&'a Gate);
impl Drop for Visit<'_> {
    fn drop(&mut self) {
        self.0.state.fetch_sub(1, Ordering::Release);
    }
}

impl Gate {
    fn enter(&self) -> Option<Visit<'_>> {
        self.state
            .try_update(Ordering::AcqRel, Ordering::Acquire, |s| {
                (s < CLOSED - 1).then(|| s + 1)
            })
            .ok()
            .map(|_| Visit(self))
    }
    pub(crate) fn source_closed(&self) {
        if let Some(_admitted) = self.enter() {
            self.lost.store(true, Ordering::Release);
        }
    }
    pub(crate) fn lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }
    pub(crate) fn stop(&self) {
        self.state.fetch_or(CLOSED, Ordering::AcqRel);
    }
    pub(crate) fn retire(&self) {
        while self.state.load(Ordering::Acquire) != CLOSED {
            std::thread::yield_now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn stop_rejects_late_delivery_and_waits_for_admitted_one() {
        let gate = Gate::default();
        let pause = Barrier::new(2);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let visit = gate.enter();
                pause.wait();
                pause.wait();
                drop(visit);
            });
            pause.wait();
            gate.stop();
            gate.source_closed();
            let state = gate.state.load(Ordering::Acquire);
            pause.wait();
            gate.retire();
            assert_eq!(state, CLOSED + 1);
            assert!(!gate.lost());
        });
    }
    #[test]
    fn source_close_is_latched() {
        let gate = Gate::default();
        gate.source_closed();
        gate.stop();
        gate.retire();
        assert!(gate.lost());
    }
}
