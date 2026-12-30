//! Pauses that let a host run a plan one step at a time, as the web's worker does to see newer
//! requests between searches.

use std::future::Future;
use std::pin::{Pin, pin};
use std::task::{Context, Poll, Waker};

/// Pending once, waking at once, so whoever polls the plan gets control back.
pub(crate) struct Pause {
    paused: bool,
}

impl Future for Pause {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        if self.paused {
            Poll::Ready(())
        } else {
            self.paused = true;
            context.waker().wake_by_ref();
            Poll::Pending
        }
    }
}

/// A pause between two steps of a plan.
pub(crate) fn pause() -> Pause {
    Pause { paused: false }
}

/// Runs a plan to its end without stopping at its pauses.
pub(crate) fn run_to_end<Output>(future: impl Future<Output = Output>) -> Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
    }
}
