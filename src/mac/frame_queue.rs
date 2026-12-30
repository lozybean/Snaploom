//! One queued frame between the serial screen callback and the worker.
//! Reserve the slot before locking, allocating or converting a pixel buffer.
use snaploom::{Image, Result};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    time::{Duration, Instant},
};
type Frame = (Image, Instant);

pub struct Producer {
    busy: Arc<AtomicBool>,
    tx: SyncSender<Frame>,
}

pub struct Frames {
    busy: Arc<AtomicBool>,
    rx: Receiver<Frame>,
}

pub fn channel() -> (Producer, Frames) {
    let (tx, rx) = mpsc::sync_channel(1);
    let busy = Arc::new(AtomicBool::new(false));
    (
        Producer {
            tx,
            busy: busy.clone(),
        },
        Frames { rx, busy },
    )
}

impl Producer {
    pub fn offer(&self, convert: impl FnOnce() -> Result<Option<Image>>) -> Result<()> {
        if self.busy.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let at = Instant::now();
        let result = convert();
        if let Ok(Some(image)) = result {
            // Once sent, only the receiver may release this reservation.
            if self.tx.try_send((image, at)).is_ok() {
                return Ok(());
            }
        } else if let Err(e) = result {
            self.busy.store(false, Ordering::Release);
            return Err(e);
        }
        self.busy.store(false, Ordering::Release);
        Ok(())
    }
}
impl Frames {
    pub fn recv_timeout(&self, timeout: Duration) -> std::result::Result<Frame, RecvTimeoutError> {
        let frame = self.rx.recv_timeout(timeout)?;
        self.busy.store(false, Ordering::Release);
        Ok(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backpressure_precedes_pixel_conversion_and_recovers() {
        let (sender, frames) = channel();
        let pixel = || {
            Ok(Some(Image {
                width: 1,
                height: 1,
                rgb: vec![7, 8, 9],
            }))
        };
        sender.offer(pixel).unwrap();
        for _ in 0..100 {
            sender
                .offer(|| panic!("should not convert a dropped frame"))
                .unwrap();
        }
        assert_eq!(
            frames.recv_timeout(Duration::ZERO).unwrap().0.rgb,
            [7, 8, 9]
        );
        sender.offer(|| Ok(None)).unwrap();
        assert!(sender.offer(|| Err("invalid frame".into())).is_err());
        sender.offer(pixel).unwrap();
        assert_eq!(
            frames.recv_timeout(Duration::ZERO).unwrap().0.rgb,
            [7, 8, 9]
        );
    }
}
