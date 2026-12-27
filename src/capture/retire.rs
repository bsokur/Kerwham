//! Finish one synchronous WGC close without blocking the notification window.
//! This worker borrows an agile session only. It never sees a frame, a D3D
//! context, a callback or replay state.
use crate::Error;
use std::{
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc::{RecvTimeoutError, SyncSender, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Graphics::Capture::GraphicsCaptureSession,
    Win32::{
        System::{
            Com::{CoCancelCall, CoDisableCallCancellation, CoEnableCallCancellation},
            Threading::GetCurrentThreadId,
        },
        UI::WindowsAndMessaging::{MSG, PM_NOREMOVE, PM_QS_SENDMESSAGE, PeekMessageW},
    },
};

pub(super) fn close(session: &GraphicsCaptureSession) -> Result<(), Error> {
    // The projection implements Sync for the agile WinRT session. The MTA
    // owner retains it and the pool until the scoped borrow is joined.
    pump_close(|| session.Close(), Duration::from_secs(2))
}

struct Cancellation(SyncSender<()>);
impl Drop for Cancellation {
    fn drop(&mut self) {
        // Rendezvous even if the closure unwinds. The worker ID cannot be
        // reused until the owner stops requesting cancellation.
        let _ = self.0.send(());
        // SAFETY: paired with a successful enable on this worker, still
        // inside the same initialized MTA. No cancellation on media calls.
        unsafe {
            let _ = CoDisableCallCancellation(None);
        }
    }
}

fn pump_close(
    close: impl FnOnce() -> windows::core::Result<()> + Send,
    budget: Duration,
) -> Result<(), Error> {
    let id = AtomicU32::new(0);
    thread::scope(|scope| {
        let (finished, wait) = sync_channel(0);
        let worker_id = &id;
        let worker = thread::Builder::new().spawn_scoped(scope, move || -> Result<(), Error> {
            let _apartment = crate::initialize()?;
            // SAFETY: this worker enables cancellation before its single
            // outbound call. The null argument is reserved. No COM interface
            // or thread handle is transferred to the waiting owner.
            unsafe {
                CoEnableCallCancellation(None)?;
                worker_id.store(GetCurrentThreadId(), Ordering::Release);
            }
            let _cancel = Cancellation(finished);
            close().map_err(Error::from)
        })?;
        let start = Instant::now();
        let mut late = false;
        while let Err(RecvTimeoutError::Timeout) = wait.recv_timeout(Duration::from_millis(5)) {
            let mut msg = MSG::default();
            // SAFETY: process synchronous sends on the window owner only.
            // Do not dequeue posted saves or call the replay coordinator.
            unsafe {
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
            }
            let target = id.load(Ordering::Acquire);
            if !late && target != 0 && start.elapsed() >= budget {
                late = true;
                // SAFETY: only the dedicated closing worker can be targeted.
                // A zero timeout requests cancellation without waiting for
                // the server. It cannot guarantee a particular RPC will stop.
                // Never detach a native owner or free resources in flight.
                let _ = unsafe { CoCancelCall(target, 0) };
                let _ = std::io::Write::write_all(
                    &mut std::io::stderr(),
                    b"Kerwham is waiting for Windows to close capture. Recovery disabled.\n",
                );
            }
        }
        worker.join().map_err(|_| Error::CaptureShutdown)??;
        if late || start.elapsed() >= budget {
            return Err(Error::CaptureShutdown);
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM, WPARAM},
            UI::WindowsAndMessaging::*,
        },
        core::w,
    };

    #[test]
    fn timeout_prevents_recovery_and_joins_even_a_non_rpc_call() -> Result<(), Error> {
        let _mta = crate::initialize()?;
        let mut completed = false;
        let result = pump_close(
            || {
                thread::sleep(Duration::from_millis(90));
                completed = true;
                Ok(())
            },
            Duration::from_millis(15),
        );
        assert!(completed);
        assert!(matches!(result, Err(Error::CaptureShutdown)));
        Ok(())
    }

    #[test]
    #[ignore = "creates an invisible test window for one synchronous Win32 send"]
    fn synchronous_send_during_close_cannot_block_the_owner() -> Result<(), Error> {
        let _mta = crate::initialize()?;
        // SAFETY: system class, no application data, created and destroyed
        // on this test owner. The test sends no message to another app.
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!(""),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )?
        };
        let address = window.0.expose_provenance();
        let outcome = pump_close(
            move || {
                let borrowed = HWND(std::ptr::with_exposed_provenance_mut(address));
                // SAFETY: the owning thread joins us before DestroyWindow.
                // WM_NULL uses no payload and the send has its own upper bound.
                let sent = unsafe {
                    SendMessageTimeoutW(
                        borrowed,
                        WM_NULL,
                        WPARAM(0),
                        LPARAM(0),
                        SMTO_BLOCK,
                        750,
                        None,
                    )
                };
                if sent.0 == 0 {
                    return Err(windows::core::Error::from_thread());
                }
                Ok(())
            },
            Duration::from_secs(2),
        );
        // SAFETY: the scoped sender has already joined.
        unsafe { DestroyWindow(window)? };
        outcome
    }
}
