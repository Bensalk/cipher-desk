//! The connection to the other computer once a session runs: a helper thread
//! takes in what arrives, so the session's own thread can wait for data and
//! for the person's input at the same time. Without it a mouse movement had to
//! wait until the next picture had arrived, and the pointer moved in steps.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

/// Most bytes taken in ahead of the session. Then the helper waits, and with
/// it (through TCP) the sender.
const AHEAD_MOST: usize = 256 * 1024;
/// Bytes taken from the system in one go.
const PIECE: usize = 64 * 1024;

#[derive(Debug, Default)]
struct Arrived {
    bytes: Vec<u8>,
    /// How much of `bytes` was handed on already.
    taken: usize,
    /// The connection ended: with an error, or closed by the other side.
    ended: Option<Option<io::ErrorKind>>,
    /// Input waits to be sent.
    woken: bool,
    /// Nobody reads any more.
    closed: bool,
}

#[derive(Debug, Default)]
struct Inbox {
    arrived: Mutex<Arrived>,
    /// Something arrived, ended, or input waits.
    news: Condvar,
    /// There is room again.
    room: Condvar,
}

impl Inbox {
    fn lock(&self) -> MutexGuard<'_, Arrived> {
        self.arrived.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The helper thread: takes in what arrives until the connection ends.
    fn fill(&self, mut tcp: &TcpStream) {
        let mut piece = vec![0; PIECE];
        loop {
            let read = tcp.read(&mut piece);
            let mut a = self.lock();
            match read {
                Ok(0) => a.ended = Some(None),
                Ok(n) => {
                    while a.bytes.len() - a.taken >= AHEAD_MOST && !a.closed {
                        a = self.room.wait(a).unwrap_or_else(PoisonError::into_inner);
                    }
                    if a.taken > 0 {
                        let taken = std::mem::take(&mut a.taken);
                        a.bytes.drain(..taken);
                    }
                    a.bytes.extend_from_slice(&piece[..n]);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => a.ended = Some(Some(e.kind())),
            }
            let done = a.ended.is_some() || a.closed;
            drop(a);
            self.news.notify_all();
            if done {
                return;
            }
        }
    }
}

/// Tells a running session that input waits, from any thread.
#[derive(Debug, Clone, Default)]
pub struct Wake(Arc<Mutex<Weak<Inbox>>>);

impl Wake {
    /// The session looks after waiting input right away instead of waiting
    /// for the other computer first. Without a session: nothing.
    pub fn wake(&self) {
        let inbox = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .upgrade();
        if let Some(inbox) = inbox {
            inbox.lock().woken = true;
            inbox.news.notify_all();
        }
    }
}

/// The connection's two ends as one stream. Plain TCP until
/// [`Wire::take_in_ahead`].
#[derive(Debug)]
pub(crate) struct Wire {
    tcp: TcpStream,
    inbox: Option<Arc<Inbox>>,
    /// Longest wait for data in one read.
    patience: Duration,
    /// When data was last handed on.
    last_data: Instant,
}

impl Wire {
    pub(crate) fn new(tcp: TcpStream) -> Self {
        Self {
            tcp,
            inbox: None,
            patience: Duration::ZERO,
            last_data: Instant::now(),
        }
    }

    pub(crate) const fn tcp(&self) -> &TcpStream {
        &self.tcp
    }

    /// From now on a helper thread takes in what arrives, and a read waits
    /// at most `patience` (then: `WouldBlock`). The socket itself must have
    /// no read timeout.
    pub(crate) fn take_in_ahead(&mut self, patience: Duration) -> io::Result<()> {
        let inbox = Arc::new(Inbox::default());
        let (theirs, tcp) = (Arc::clone(&inbox), self.tcp.try_clone()?);
        std::thread::Builder::new()
            .name("rdp-arrivals".into())
            .spawn(move || theirs.fill(&tcp))?;
        self.inbox = Some(inbox);
        self.patience = patience;
        self.last_data = Instant::now();
        Ok(())
    }

    /// `wake` ends this connection's waiting from now on.
    pub(crate) fn woken_by(&self, wake: &Wake) {
        *wake.0.lock().unwrap_or_else(PoisonError::into_inner) =
            self.inbox.as_ref().map_or_else(Weak::new, Arc::downgrade);
    }

    /// True once after [`Wake::wake`].
    pub(crate) fn take_woken(&self) -> bool {
        self.inbox
            .as_ref()
            .is_some_and(|i| std::mem::take(&mut i.lock().woken))
    }

    /// Nothing has arrived for a whole read's wait.
    pub(crate) fn is_quiet(&self) -> bool {
        self.last_data.elapsed() >= self.patience
    }
}

impl Read for Wire {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(inbox) = &self.inbox else {
            return (&self.tcp).read(buf);
        };
        // A wait that input cut short goes on where it was, so a quiet moment
        // is noticed as soon as before while the mouse moves.
        let waited = self.last_data.elapsed();
        let wait = if waited < self.patience {
            self.patience - waited
        } else {
            self.patience
        };
        let until = Instant::now() + wait;
        let mut a = inbox.lock();
        loop {
            let waiting = a.bytes.len() - a.taken;
            if waiting > 0 {
                let n = waiting.min(buf.len());
                let from = a.taken;
                buf[..n].copy_from_slice(&a.bytes[from..from + n]);
                a.taken += n;
                if a.taken == a.bytes.len() {
                    a.bytes.clear();
                    a.taken = 0;
                }
                drop(a);
                inbox.room.notify_all();
                self.last_data = Instant::now();
                return Ok(n);
            }
            if let Some(end) = a.ended {
                return end.map_or(Ok(0), |kind| Err(kind.into()));
            }
            let left = until.saturating_duration_since(Instant::now());
            // The mark stays: the caller asks for it.
            if a.woken || left.is_zero() {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            a = inbox
                .news
                .wait_timeout(a, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&self.tcp).write(buf)
    }

    fn write_vectored(&mut self, bufs: &[io::IoSlice<'_>]) -> io::Result<usize> {
        (&self.tcp).write_vectored(bufs)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&self.tcp).flush()
    }
}

impl Drop for Wire {
    fn drop(&mut self) {
        // The helper has its own handle: end its waiting, or it would keep
        // the connection open.
        if let Some(inbox) = &self.inbox {
            inbox.lock().closed = true;
            inbox.room.notify_all();
            let _ = self.tcp.shutdown(Shutdown::Both);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    const PATIENCE: Duration = Duration::from_millis(300);

    fn pair() -> (Wire, TcpStream) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let near = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (far, _) = listener.accept().unwrap();
        let mut wire = Wire::new(near);
        wire.take_in_ahead(PATIENCE).unwrap();
        (wire, far)
    }

    #[test]
    fn input_ends_the_waiting_at_once() {
        let (mut wire, _far) = pair();
        let wake = Wake::default();
        wake.wake(); // No session yet: nothing happens.
        wire.woken_by(&wake);
        let other = wake.clone();
        let started = Instant::now();
        let helper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            other.wake();
        });
        let e = wire.read(&mut [0; 8]).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::WouldBlock);
        assert!(started.elapsed() < Duration::from_millis(250));
        assert!(!wire.is_quiet());
        assert!(wire.take_woken());
        assert!(!wire.take_woken());
        helper.join().unwrap();
        // The rest of the wait, not a new one: then it is quiet.
        let e = wire.read(&mut [0; 8]).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::WouldBlock);
        assert!(wire.is_quiet());
    }

    #[test]
    fn input_that_came_before_the_read_is_not_missed() {
        let (mut wire, _far) = pair();
        let wake = Wake::default();
        wire.woken_by(&wake);
        wake.wake();
        let started = Instant::now();
        assert!(wire.read(&mut [0; 8]).is_err());
        assert!(started.elapsed() < Duration::from_millis(200));
        assert!(wire.take_woken());
    }

    #[test]
    fn everything_arrives_in_order_also_to_a_slow_reader() {
        let (mut wire, mut far) = pair();
        let sent: Vec<u8> = (0..3_000_000_u32).map(|i| (i * 7 / 3) as u8).collect();
        let copy = sent.clone();
        let sender = std::thread::spawn(move || {
            far.write_all(&copy).unwrap();
        });
        let wake = Wake::default();
        wire.woken_by(&wake);
        let (mut got, mut buf, mut rounds) = (Vec::new(), vec![0; 40_000], 0);
        loop {
            rounds += 1;
            if rounds % 5 == 0 {
                wake.wake();
                std::thread::sleep(Duration::from_millis(1));
            }
            match wire.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => got.extend_from_slice(&buf[..n]),
                Err(e) => {
                    assert_eq!(e.kind(), io::ErrorKind::WouldBlock);
                    let _ = wire.take_woken();
                }
            }
        }
        sender.join().unwrap();
        assert!(got == sent);
    }

    #[test]
    fn letting_go_closes_the_connection() {
        let (wire, mut far) = pair();
        far.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        drop(wire);
        assert_eq!(far.read(&mut [0; 8]).unwrap(), 0);
    }
}
