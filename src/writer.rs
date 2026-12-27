//! One bounded handoff to one writer. Closing the channel without an explicit
//! successful seal abandons the job. A packet is never silently discarded.
use crate::{
    Error,
    avc::Avc,
    encoder::Packet,
    mux::{self, Mux},
    output::Temp,
    stop,
    timing::{END, SECOND},
};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, SyncSender, TrySendError},
    thread,
};

enum Message {
    Frame(Packet),
    Seal,
}
pub(crate) struct Input(SyncSender<Message>);
impl Input {
    fn send(&self, msg: Message) -> Result<(), Error> {
        self.0.try_send(msg).map_err(|e| match e {
            TrySendError::Full(_) => Error::Backlog,
            TrySendError::Disconnected(_) => Error::Writer,
        })
    }
    pub(crate) fn push(&self, packet: Packet) -> Result<(), Error> {
        self.send(Message::Frame(packet))
    }
}

/// Control never waits on file I/O during capture. Stop joins this worker
/// after native inputs retire. Only the caller can publish its verified file.
pub(crate) fn run(
    dir: PathBuf,
    produce: impl FnOnce(&Input) -> Result<(), Error>,
) -> Result<(), Error> {
    // 8 x 4 MiB queued, one in transit and one pending. Scratch and AVPacket
    // each at most 8 MiB. No unbounded interleave, no shared replay payload.
    let (tx, rx) = mpsc::sync_channel(8);
    let input = Input(tx);
    let worker = thread::Builder::new().spawn(move || consume(dir, rx))?;
    let active = produce(&input).and_then(|()| input.send(Message::Seal));
    drop(input);
    let job = worker.join().map_err(|_| Error::Writer)?;
    if let Err(e) = active {
        if matches!(e, Error::Writer) {
            return Err(job.err().unwrap_or(e));
        }
        return Err(e);
    }
    job?.publish(stop::cancelled)
}

fn consume(dir: PathBuf, rx: Receiver<Message>) -> Result<Temp, Error> {
    let mut avc = Avc::default();
    let mut sample = Vec::new();
    // Drop the handle before attempting cleanup on every error path.
    let mut temp = None;
    let mut writer = None;
    let mut count = 0;
    let mut pending: Option<Packet> = None;
    loop {
        let item = rx.recv().map_err(|_| Error::Cancelled)?;
        if stop::cancelled() {
            return Err(Error::Cancelled);
        }
        let next = match item {
            Message::Frame(v) => Some(v),
            Message::Seal => None,
        };
        if let Some(packet) = pending.take() {
            let end = next.as_ref().map_or(END, |p| p.pts);
            let duration = end.checked_sub(packet.pts).ok_or(Error::Clock)?;
            if !(0..END).contains(&packet.pts)
                || duration <= 0
                || duration > SECOND / 4
                || end > END
            {
                return Err(Error::Clock);
            }
            let idr = avc.convert(&packet.bytes, &mut sample)?;
            if count == 0 {
                if packet.pts != 0 {
                    return Err(Error::Clock);
                }
                let (guard, file) = Temp::create(&dir)?;
                temp = Some(guard);
                writer = Some(Mux::new(file, &avc.config()?, &[])?);
            }
            writer
                .as_mut()
                .ok_or(Error::Writer)?
                .write(0, &sample, packet.pts, duration, idr)?;
            count += 1;
        }
        if next.is_none() {
            break;
        }
        pending = next;
    }
    let temp = temp.ok_or(Error::Clock)?;
    writer.ok_or(Error::Writer)?.finish()?;
    if stop::cancelled() {
        return Err(Error::Cancelled);
    }
    println!("Kerwham checking MP4, full decode and seeks.");
    mux::verify(temp.reopen()?, count, &[])?;
    Ok(temp)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lost_window_aborts_before_publication() -> Result<(), Error> {
        let dir = std::env::temp_dir().join(format!("kerwham-loss-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let result = run(dir.clone(), |input| {
            input.push(Packet {
                pts: 0,
                bytes: vec![0, 0, 1, 101, 1],
            })?;
            Err(crate::picker::Error::SourceLost.into())
        });
        assert!(matches!(
            result,
            Err(Error::Source(crate::picker::Error::SourceLost))
        ));
        assert_eq!(std::fs::read_dir(&dir)?.count(), 0);
        std::fs::remove_dir(dir)?;
        Ok(())
    }
    #[test]
    fn saturated_writer_rejects_without_waiting() -> Result<(), Error> {
        let (tx, _rx) = mpsc::sync_channel(1);
        let input = Input(tx);
        input.push(Packet {
            pts: 0,
            bytes: vec![1],
        })?;
        assert!(matches!(
            input.push(Packet {
                pts: 100,
                bytes: vec![2]
            }),
            Err(Error::Backlog)
        ));
        Ok(())
    }
}
