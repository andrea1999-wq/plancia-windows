//! Files go on the disk while they are still arriving. Each one must be there before it gets its name, and without this
//! the whole wait comes at the end of the file: seconds in which nothing seems to happen.
use futures_util::future::BoxFuture;
use std::{
    io,
    pin::Pin,
    task::{Context, Poll, ready},
};
use tokio::io::AsyncWrite;

/// After how many bytes the disk is asked again, and how many it may be behind: a slow one holds up the sender instead of
/// collecting the wait for later.
const STEP: u64 = if cfg!(test) { 64 << 10 } else { 32 << 20 };
const MOST: u64 = STEP * 2;

/// It promises nothing: whoever writes still has to flush at the end, and only that says whether all of it is there.
pub struct Steady<'a, W, F> {
    io: W,
    /// Puts on the disk what has been written up to now. After the first `false` it isn't asked any more.
    settle: F,
    able: bool,
    under_way: Option<BoxFuture<'a, bool>>,
    sent: u64,
    asked: u64,
    there: u64,
}
impl<'a, W: AsyncWrite + Unpin, F: FnMut() -> BoxFuture<'a, bool> + Unpin> Steady<'a, W, F> {
    pub fn new(io: W, settle: F) -> Self {
        Self { io, settle, able: true, under_way: None, sent: 0, asked: 0, there: 0 }
    }
    fn poll_settled(&mut self, c: &mut Context) -> Poll<()> {
        if let Some(f) = &mut self.under_way {
            self.able = ready!(f.as_mut().poll(c));
            self.under_way = None;
            self.there = self.asked
        }
        Poll::Ready(())
    }
}
impl<'a, W: AsyncWrite + Unpin, F: FnMut() -> BoxFuture<'a, bool> + Unpin> AsyncWrite for Steady<'a, W, F> {
    fn poll_write(mut self: Pin<&mut Self>, c: &mut Context, b: &[u8]) -> Poll<io::Result<usize>> {
        let me = &mut *self;
        let mut waits = me.poll_settled(c).is_pending();
        if !waits && me.able && me.sent - me.there >= STEP {
            me.asked = me.sent;
            me.under_way = Some((me.settle)());
            // Only looking at it makes it start.
            waits = me.poll_settled(c).is_pending()
        }
        if waits && me.sent - me.there >= MOST {
            return Poll::Pending;
        }
        let r = Pin::new(&mut me.io).poll_write(c, b);
        if let Poll::Ready(Ok(n)) = r {
            me.sent += n as u64
        }
        r
    }
    fn poll_flush(mut self: Pin<&mut Self>, c: &mut Context) -> Poll<io::Result<()>> {
        ready!(self.poll_settled(c));
        Pin::new(&mut self.io).poll_flush(c)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, c: &mut Context) -> Poll<io::Result<()>> {
        ready!(self.poll_settled(c));
        Pin::new(&mut self.io).poll_shutdown(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst},
    };
    use tokio::{io::AsyncWriteExt, sync::Semaphore};

    /// Counts what has been written.
    struct Count(Arc<AtomicU64>);
    impl AsyncWrite for Count {
        fn poll_write(self: Pin<&mut Self>, _: &mut Context, b: &[u8]) -> Poll<io::Result<usize>> {
            self.0.fetch_add(b.len() as u64, SeqCst);
            Poll::Ready(Ok(b.len()))
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }
    const PIECE: [u8; 4096] = [7; 4096];

    /// A disk that is behind holds up the sender, and lets it go on as soon as it has caught up.
    #[tokio::test]
    async fn never_far_behind() {
        let (sent, disk, asked) = (Arc::new(AtomicU64::new(0)), Semaphore::new(0), AtomicUsize::new(0));
        let settle = || -> BoxFuture<bool> {
            asked.fetch_add(1, SeqCst);
            Box::pin(async { disk.acquire().await.map(|p| p.forget()).is_ok() })
        };
        let mut w = Steady::new(Count(sent.clone()), settle);
        let all = async {
            for _ in 0..STEP * 10 / 4096 {
                w.write_all(&PIECE).await.unwrap()
            }
            w.flush().await.unwrap()
        };
        let watch = async {
            for n in 1..20 {
                for _ in 0..100 {
                    tokio::task::yield_now().await
                }
                let (sent, asked) = (sent.load(SeqCst), asked.load(SeqCst) as u64);
                // The n-th request is being waited for: what the ones before have covered is on the disk.
                assert!(asked == n && sent <= STEP * (n + 1) + 4096 * n, "{n}: {asked}, {sent}");
                disk.add_permits(1);
                if sent == STEP * 10 {
                    break;
                }
            }
            disk.add_permits(9)
        };
        tokio::join!(all, watch);
        assert_eq!(sent.load(SeqCst), STEP * 10)
    }
    /// Windows renames nothing that is still open, and what the disk is being asked for holds the file.
    #[tokio::test]
    async fn the_end_waits() {
        let disk = Semaphore::new(0);
        let settle = || -> BoxFuture<bool> { Box::pin(async { disk.acquire().await.is_ok() }) };
        let mut w = Steady::new(Count(Arc::default()), settle);
        for _ in 0..=STEP / 4096 {
            w.write_all(&PIECE).await.unwrap()
        }
        let soon = std::time::Duration::from_millis(50);
        assert!(tokio::time::timeout(soon, w.flush()).await.is_err());
        disk.add_permits(1);
        w.flush().await.unwrap()
    }
    /// Where the disk can't be asked everything arrives all the same.
    #[tokio::test]
    async fn without_the_disk() {
        let (sent, asked) = (Arc::new(AtomicU64::new(0)), AtomicUsize::new(0));
        let mut w = Steady::new(Count(sent.clone()), || -> BoxFuture<bool> {
            asked.fetch_add(1, SeqCst);
            Box::pin(async { false })
        });
        for _ in 0..STEP * 10 / 4096 {
            w.write_all(&PIECE).await.unwrap()
        }
        w.flush().await.unwrap();
        assert_eq!((sent.load(SeqCst), asked.load(SeqCst)), (STEP * 10, 1))
    }
    /// A small file costs no request more.
    #[tokio::test]
    async fn small() {
        let sent = Arc::new(AtomicU64::new(0));
        let mut w = Steady::new(Count(sent.clone()), || -> BoxFuture<bool> { panic!("chiesto") });
        w.write_all(&PIECE).await.unwrap();
        w.flush().await.unwrap()
    }
}
