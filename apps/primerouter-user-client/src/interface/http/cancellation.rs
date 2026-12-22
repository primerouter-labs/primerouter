use crate::domain::error::{UserClientApiStatus, UserClientError};
use crate::ports::provider_api::CompletionCancellation;
use std::io;
use std::net::TcpStream;
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::Instant;

/// Probe only the read side after the complete HTTP request has been consumed.
/// Both orderly TCP EOF (FIN) and reset/write errors indicate the client ended the connection.
/// Do not change O_NONBLOCK or socket timeouts: cloned sockets share those flags
/// with the synchronous response writer.
pub(super) struct TcpCompletionCancellation {
    socket: TcpStream,
    error: Mutex<Option<UserClientError>>,
    started: Instant,
    next_probe_millis: AtomicU64,
}

impl TcpCompletionCancellation {
    pub(super) fn new(stream: &TcpStream) -> io::Result<Self> {
        Ok(Self {
            socket: stream.try_clone()?,
            error: Mutex::new(None),
            started: Instant::now(),
            next_probe_millis: AtomicU64::new(0),
        })
    }
}

impl CompletionCancellation for TcpCompletionCancellation {
    fn cancellation_error(&self) -> Option<UserClientError> {
        if let Some(error) = self
            .error
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
        {
            return Some(error);
        }
        let now = self.started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        let next = self.next_probe_millis.load(Ordering::Acquire);
        if now < next
            || self
                .next_probe_millis
                .compare_exchange(
                    next,
                    now.saturating_add(100),
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_err()
        {
            return None;
        }
        let error = match peek(&self.socket) {
            Ok(Some(0)) => Some(
                UserClientError::new(
                    UserClientApiStatus::SseResponseWriteFailed,
                    "Agent connection closed (EOF)",
                )
                .with_response_write_failure(200, true),
            ),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::ConnectionReset
                        | io::ErrorKind::ConnectionAborted
                        | io::ErrorKind::BrokenPipe
                        | io::ErrorKind::NotConnected
                        | io::ErrorKind::UnexpectedEof
                ) =>
            {
                Some(
                    UserClientError::new(
                        UserClientApiStatus::SseResponseWriteFailed,
                        format!(
                            "Agent connection ended; ioKind={:?}; osError={:?}",
                            error.kind(),
                            error.raw_os_error()
                        ),
                    )
                    .with_response_write_failure(200, true)
                    .with_source(error),
                )
            }
            _ => None,
        };
        if let Some(error) = &error {
            *self.error.lock().unwrap_or_else(|error| error.into_inner()) = Some(error.clone());
        }
        error
    }
}

#[cfg(unix)]
fn peek(stream: &TcpStream) -> io::Result<Option<usize>> {
    use std::os::fd::AsRawFd;
    let mut byte = 0_u8;
    // MSG_DONTWAIT applies only to this syscall, unlike set_nonblocking().
    let result = unsafe {
        libc::recv(
            stream.as_raw_fd(),
            (&mut byte as *mut u8).cast(),
            1,
            libc::MSG_PEEK | libc::MSG_DONTWAIT,
        )
    };
    if result >= 0 {
        return Ok(Some(result as usize));
    }
    let error = io::Error::last_os_error();
    if matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    ) {
        Ok(None)
    } else {
        Err(error)
    }
}

#[cfg(windows)]
fn peek(stream: &TcpStream) -> io::Result<Option<usize>> {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{
        POLLERR, POLLHUP, POLLRDNORM, WSAGetLastError, WSAPOLLFD, WSAPoll,
    };
    let mut poll = WSAPOLLFD {
        fd: stream.as_raw_socket() as _,
        events: POLLRDNORM,
        revents: 0,
    };
    let result = unsafe { WSAPoll(&mut poll, 1, 0) };
    if result < 0 {
        return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }));
    }
    if result == 0 || poll.revents & (POLLRDNORM | POLLHUP | POLLERR) == 0 {
        return Ok(None);
    }
    // No other code reads this connection after HTTP parsing, so readability
    // remains valid until this peek. The synchronous writer can run concurrently.
    stream.peek(&mut [0_u8; 1]).map(Some)
}

#[cfg(not(any(unix, windows)))]
fn peek(_stream: &TcpStream) -> io::Result<Option<usize>> {
    Ok(None)
}
