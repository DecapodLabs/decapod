//! One synchronous subprocess owner, with bounded nonblocking output capture.
//!
//! No pipe-drain thread, background watchdog, shell expansion or global signal
//! handler by default. SignalCancellationGuard opts one public invocation into
//! a scoped SIGINT/SIGTERM bridge. Unix
//! process groups are mandatory: unsupported platforms fail before spawning.
use std::io::{self, Read, Write};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

// This module is also included by the separate native Laya workspace.
#[path = "bounded_process/signal.rs"]
mod signal;
pub use signal::SignalCancellationGuard;

pub const CONTROL_TIMEOUT: Duration = Duration::from_secs(15);
pub const BUILD_TIMEOUT: Duration = Duration::from_secs(600);
const MAX_OUTPUT_BYTES: usize = 64 * 1024 * 1024;
pub(crate) const RECOMMENDED_NOFILE_CEILING: u64 = 65_536;
pub(crate) const LOW_NOFILE_WARNING_THRESHOLD: u64 = 4_096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NofileLimits {
    pub soft: u64,
    pub hard: Option<u64>,
}

impl NofileLimits {
    pub(crate) fn hard_display(&self) -> String {
        self.hard
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unlimited".to_string())
    }
}

pub(crate) fn current_nofile_limits() -> io::Result<NofileLimits> {
    #[cfg(unix)]
    {
        let mut rlim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut rlim) } != 0 {
            return Err(io::Error::last_os_error());
        }
        #[allow(clippy::unnecessary_cast)]
        let hard = if rlim.rlim_max == libc::RLIM_INFINITY {
            None
        } else {
            Some(rlim.rlim_max as u64)
        };
        #[allow(clippy::unnecessary_cast)]
        Ok(NofileLimits {
            soft: rlim.rlim_cur as u64,
            hard,
        })
    }
    #[cfg(not(unix))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "RLIMIT_NOFILE inspection requires a Unix adapter",
        ))
    }
}

#[cfg(unix)]
pub(crate) fn target_nofile_soft_limit(current: NofileLimits, ceiling: u64) -> Option<u64> {
    let bounded = match current.hard {
        Some(hard) => ceiling.min(hard),
        None => ceiling,
    };
    (bounded > current.soft).then_some(bounded)
}

#[cfg(unix)]
pub(crate) fn raise_nofile_soft_limit_in_child(ceiling: u64) {
    let mut rlim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut rlim) } != 0 {
        return;
    }
    #[allow(clippy::unnecessary_cast)]
    let hard = if rlim.rlim_max == libc::RLIM_INFINITY {
        None
    } else {
        Some(rlim.rlim_max as u64)
    };
    #[allow(clippy::unnecessary_cast)]
    let current = NofileLimits {
        soft: rlim.rlim_cur as u64,
        hard,
    };
    let Some(primary) = target_nofile_soft_limit(current, ceiling) else {
        return;
    };
    // Try target first; on macOS with RLIM_INFINITY hard limit and lower
    // kern.maxfilesperproc/OPEN_MAX caps, fall back gracefully without failing spawn.
    for candidate in [primary, 10_240, 4_096] {
        let clamped = match hard {
            Some(h) => candidate.min(h),
            None => candidate,
        };
        if clamped <= current.soft {
            continue;
        }
        let desired = libc::rlimit {
            rlim_cur: clamped as libc::rlim_t,
            rlim_max: rlim.rlim_max,
        };
        if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &desired) } == 0 {
            break;
        }
    }
}

/// Configure a child process to raise its soft `RLIMIT_NOFILE` toward
/// `min(hard_limit, 65536)` on Unix before exec so concurrent test harnesses
/// do not fail under low default soft limits (e.g., macOS default 256).
pub(crate) fn configure_child_nofile_limit(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            command.pre_exec(|| {
                raise_nofile_soft_limit_in_child(RECOMMENDED_NOFILE_CEILING);
                Ok(())
            });
        }
    }
    #[cfg(not(unix))]
    {
        let _ = command;
    }
}

#[derive(Debug, Clone, Default)]
pub struct Cancellation {
    local: Arc<AtomicBool>,
    signal_generation: Option<usize>,
}
impl Cancellation {
    pub fn cancel(&self) {
        self.local.store(true, Ordering::Release);
    }
    pub fn is_cancelled(&self) -> bool {
        self.local.load(Ordering::Acquire)
            || self.signal_generation.is_some_and(signal::is_cancelled)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ProcessLimits {
    pub timeout: Duration,
    /// Per stream. Exceeding the limit is failure, never successful truncation.
    pub max_output_bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Termination {
    Exited,
    TimedOut,
    Cancelled,
    OutputLimit,
}

#[derive(Debug)]
pub struct ProcessCapture {
    pub output: Output,
    pub termination: Termination,
    pub duration: Duration,
}

#[derive(Debug, Clone, Copy)]
pub struct StreamLimits {
    pub timeout: Duration,
    /// Total stdout bytes permitted across the entire stream (bounded by caller I/O budget).
    pub max_stream_bytes: u64,
    /// Per-stream stderr ceiling. Exceeding the limit fails closed.
    pub max_stderr_bytes: usize,
}

#[derive(Debug)]
pub struct StreamCapture {
    pub status: ExitStatus,
    pub stdout_bytes: u64,
    pub stderr: Vec<u8>,
    pub termination: Termination,
    pub duration: Duration,
}

pub trait BoundedCommand {
    fn bounded_output(&mut self, timeout: Duration) -> io::Result<Output>;
    fn bounded_capture(
        &mut self,
        limits: ProcessLimits,
        cancel: &Cancellation,
    ) -> io::Result<ProcessCapture>;
    /// Same bounded process-group execution as `bounded_capture`, with
    /// nonblocking delivery of `stdin_bytes` before closing stdin.
    fn bounded_capture_with_stdin(
        &mut self,
        stdin_bytes: &[u8],
        limits: ProcessLimits,
        cancel: &Cancellation,
    ) -> io::Result<ProcessCapture>;
    /// Separate bounded allowance for a declared, authenticated artifact body.
    /// Callers must validate the fixed transport request and expected byte count.
    /// Ordinary subprocess capture retains its original 64 MiB ceiling.
    fn bounded_artifact_capture(
        &mut self,
        limits: ProcessLimits,
        cancel: &Cancellation,
    ) -> io::Result<ProcessCapture>;
    /// Same bounded process-group execution as `bounded_capture`, streaming
    /// stdout in fixed-size chunks to `on_stdout` bounded by `max_stream_bytes`
    /// without buffering the entire stdout stream in memory.
    fn bounded_stream_stdout(
        &mut self,
        limits: StreamLimits,
        cancel: &Cancellation,
        on_stdout: &mut dyn FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<StreamCapture>;
}

struct OwnedChild {
    child: Child,
    reaped: bool,
}
impl OwnedChild {
    fn reap(&mut self) -> io::Result<ExitStatus> {
        match self.child.wait() {
            Ok(status) => {
                self.reaped = true;
                Ok(status)
            }
            Err(error) => {
                #[cfg(unix)]
                if error.raw_os_error() == Some(libc::ECHILD) {
                    self.reaped = true;
                }
                Err(error)
            }
        }
    }

    /// Reap the entire child process group (`SIGTERM` -> bounded grace -> `SIGKILL`)
    /// before the leader PID is reaped (`WNOWAIT` retains PID ownership until `reap()`).
    fn terminate_group(&mut self, leader_exited: bool, grace: Duration) {
        // WNOWAIT retains ownership of the leader PID until this signal. Never
        // use a PID loaded from disk, or signal after reaping it.
        #[cfg(unix)]
        {
            let pgid = self.child.id() as libc::pid_t;
            if pgid > 0 {
                unsafe {
                    libc::killpg(pgid, libc::SIGTERM);
                }
                if !grace.is_zero() {
                    let deadline = Instant::now() + grace;
                    if leader_exited {
                        // Leader is already a zombie in `pgid`; allow a bounded
                        // grace slice for any descendants in the group to handle
                        // SIGTERM cleanly (e.g., closing PTYs/FIFOs) before SIGKILL.
                        std::thread::sleep(grace);
                    } else {
                        while Instant::now() < deadline {
                            let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
                            let rc = unsafe {
                                libc::waitid(
                                    libc::P_PID,
                                    self.child.id(),
                                    info.as_mut_ptr(),
                                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                                )
                            };
                            if rc == 0 && unsafe { info.assume_init().si_pid() != 0 } {
                                // Leader handled SIGTERM and exited; allow a brief
                                // slice for descendants before final SIGKILL sweep.
                                let remaining = deadline
                                    .saturating_duration_since(Instant::now())
                                    .min(Duration::from_millis(25));
                                if !remaining.is_zero() {
                                    std::thread::sleep(remaining);
                                }
                                break;
                            }
                            if rc != 0
                                && io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD)
                            {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(5));
                        }
                    }
                }
                unsafe {
                    libc::killpg(pgid, libc::SIGKILL);
                }
            }
        }
        let _ = self.child.kill();
    }

    fn terminate(&mut self) {
        self.terminate_group(false, Duration::from_millis(50));
    }
}
impl Drop for OwnedChild {
    fn drop(&mut self) {
        if !self.reaped {
            self.terminate();
            let _ = self.reap();
        }
    }
}

#[cfg(unix)]
fn nonblocking(fd: &impl std::os::fd::AsRawFd) -> io::Result<()> {
    let raw = fd.as_raw_fd();
    let flags = unsafe { libc::fcntl(raw, libc::F_GETFL) };
    if flags == -1 || unsafe { libc::fcntl(raw, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

// Bounded work per poll prevents an infinite writer starving cancellation/deadlines.
#[cfg(unix)]
fn drain(
    pipe: &mut impl Read,
    bytes: &mut Vec<u8>,
    limit: usize,
    reads: usize,
) -> io::Result<(bool, bool)> {
    let mut buffer = [0; 8192];
    for _ in 0..reads {
        match pipe.read(&mut buffer) {
            Ok(0) => return Ok((false, true)),
            Ok(n) => {
                let keep = n.min(limit.saturating_sub(bytes.len()));
                bytes.extend_from_slice(&buffer[..keep]);
                if keep < n {
                    return Ok((true, false));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok((false, true)),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok((false, false))
}

#[cfg(unix)]
fn drain_final(pipe: &mut impl Read, bytes: &mut Vec<u8>, limit: usize) -> io::Result<bool> {
    let deadline = Instant::now() + Duration::from_millis(200);
    loop {
        let (overflow, drained) = drain(pipe, bytes, limit, 8)?;
        if overflow || drained {
            return Ok(overflow);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "bounded final output capture did not finish",
            ));
        }
    }
}

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StreamDrain {
    Overflow,
    Eof,
    Pending,
}

#[cfg(unix)]
fn drain_stream(
    pipe: &mut impl Read,
    streamed: &mut u64,
    limit: u64,
    reads: usize,
    on_stdout: &mut dyn FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<StreamDrain> {
    let mut buffer = [0; 65536];
    for _ in 0..reads {
        match pipe.read(&mut buffer) {
            Ok(0) => return Ok(StreamDrain::Eof),
            Ok(n) => {
                let next = streamed.saturating_add(n as u64);
                if next > limit {
                    return Ok(StreamDrain::Overflow);
                }
                *streamed = next;
                on_stdout(&buffer[..n])?;
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                return Ok(StreamDrain::Pending);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(StreamDrain::Pending)
}

#[cfg(unix)]
fn drain_stream_final(
    pipe: &mut impl Read,
    streamed: &mut u64,
    limit: u64,
    on_stdout: &mut dyn FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<bool> {
    let deadline = Instant::now() + Duration::from_millis(200);
    loop {
        match drain_stream(pipe, streamed, limit, 8, on_stdout)? {
            StreamDrain::Overflow => return Ok(true),
            StreamDrain::Eof => return Ok(false),
            StreamDrain::Pending => {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "bounded final output stream did not reach EOF",
                    ));
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

impl BoundedCommand for Command {
    fn bounded_output(&mut self, timeout: Duration) -> io::Result<Output> {
        let capture = self.bounded_capture(
            ProcessLimits {
                timeout,
                max_output_bytes: MAX_OUTPUT_BYTES,
            },
            &Cancellation::default(),
        )?;
        match capture.termination {
            Termination::Exited => Ok(capture.output),
            Termination::TimedOut => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "subprocess deadline exceeded; owned group terminated and child reaped",
            )),
            Termination::Cancelled => Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "subprocess cancelled; owned group terminated and child reaped",
            )),
            Termination::OutputLimit => Err(io::Error::other(
                "subprocess output exceeded limit; owned group terminated and child reaped",
            )),
        }
    }

    fn bounded_capture(
        &mut self,
        limits: ProcessLimits,
        cancel: &Cancellation,
    ) -> io::Result<ProcessCapture> {
        self.capture_with_ceiling(None, limits, cancel, MAX_OUTPUT_BYTES, None, Duration::ZERO)
    }
    fn bounded_capture_with_stdin(
        &mut self,
        stdin_bytes: &[u8],
        limits: ProcessLimits,
        cancel: &Cancellation,
    ) -> io::Result<ProcessCapture> {
        self.capture_with_ceiling(
            Some(stdin_bytes),
            limits,
            cancel,
            MAX_OUTPUT_BYTES,
            None,
            Duration::ZERO,
        )
    }
    fn bounded_artifact_capture(
        &mut self,
        limits: ProcessLimits,
        cancel: &Cancellation,
    ) -> io::Result<ProcessCapture> {
        self.capture_with_ceiling(
            None,
            limits,
            cancel,
            256 * 1024 * 1024 + 64 * 1024,
            None,
            Duration::ZERO,
        )
    }
    fn bounded_stream_stdout(
        &mut self,
        limits: StreamLimits,
        cancel: &Cancellation,
        on_stdout: &mut dyn FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<StreamCapture> {
        if limits.timeout.is_zero()
            || limits.max_stream_bytes == 0
            || limits.max_stderr_bytes == 0
            || limits.max_stderr_bytes > MAX_OUTPUT_BYTES
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid subprocess stream budget",
            ));
        }
        if cancel.is_cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "cancelled before spawn",
            ));
        }
        #[cfg(not(unix))]
        {
            let _ = on_stdout;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "bounded process-group streaming requires a Unix adapter",
            ))
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            self.stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .process_group(0);
            #[cfg(target_os = "linux")]
            let parent_pid = std::process::id() as libc::pid_t;
            unsafe {
                self.pre_exec(move || {
                    raise_nofile_soft_limit_in_child(RECOMMENDED_NOFILE_CEILING);
                    #[cfg(target_os = "linux")]
                    {
                        if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                            return Err(io::Error::last_os_error());
                        }
                        if libc::getppid() != parent_pid {
                            return Err(io::Error::new(
                                io::ErrorKind::Interrupted,
                                "subprocess parent exited",
                            ));
                        }
                    }
                    Ok(())
                });
            }
            let started = Instant::now();
            let mut child = OwnedChild {
                child: self.spawn()?,
                reaped: false,
            };
            let mut stdout = child
                .child
                .stdout
                .take()
                .ok_or_else(|| io::Error::other("stdout unavailable"))?;
            let mut stderr = child
                .child
                .stderr
                .take()
                .ok_or_else(|| io::Error::other("stderr unavailable"))?;
            nonblocking(&stdout)?;
            nonblocking(&stderr)?;
            let mut stdout_bytes = 0u64;
            let mut err = Vec::new();
            let termination = loop {
                if cancel.is_cancelled() {
                    break Termination::Cancelled;
                }
                if started.elapsed() >= limits.timeout {
                    break Termination::TimedOut;
                }
                let previous_progress = stdout_bytes.saturating_add(err.len() as u64);
                let noisy_out = drain_stream(
                    &mut stdout,
                    &mut stdout_bytes,
                    limits.max_stream_bytes,
                    8,
                    on_stdout,
                )? == StreamDrain::Overflow;
                let (noisy_err, _) = drain(&mut stderr, &mut err, limits.max_stderr_bytes, 8)?;
                if noisy_out || noisy_err {
                    break Termination::OutputLimit;
                }
                let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
                let result = unsafe {
                    libc::waitid(
                        libc::P_PID,
                        child.child.id(),
                        info.as_mut_ptr(),
                        libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                    )
                };
                if result != 0 {
                    let error = io::Error::last_os_error();
                    if error.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    if error.raw_os_error() == Some(libc::ECHILD) {
                        child.reaped = true;
                    }
                    return Err(error);
                }
                if unsafe { info.assume_init().si_pid() != 0 } {
                    break Termination::Exited;
                }
                if stdout_bytes.saturating_add(err.len() as u64) == previous_progress {
                    std::thread::sleep(Duration::from_millis(2));
                }
            };
            let grace = if termination == Termination::Exited {
                Duration::ZERO
            } else {
                Duration::from_millis(250)
            };
            child.terminate_group(termination == Termination::Exited, grace);
            let status = child.reap()?;
            let mut noisy_out = false;
            if termination == Termination::Exited {
                noisy_out = drain_stream_final(
                    &mut stdout,
                    &mut stdout_bytes,
                    limits.max_stream_bytes,
                    on_stdout,
                )?;
            }
            let noisy_err = drain_final(&mut stderr, &mut err, limits.max_stderr_bytes)?;
            let termination = if termination == Termination::Exited && (noisy_out || noisy_err) {
                Termination::OutputLimit
            } else {
                termination
            };
            Ok(StreamCapture {
                status,
                stdout_bytes,
                stderr: err,
                termination,
                duration: started.elapsed(),
            })
        }
    }
}
pub(crate) type ProcessCheck<'a> = &'a mut dyn FnMut() -> io::Result<()>;

// The standalone Laya crate also includes this module, without controlled proofs.
#[allow(dead_code)]
pub(crate) fn bounded_capture_with_check(
    command: &mut Command,
    limits: ProcessLimits,
    cancel: &Cancellation,
    process_check: ProcessCheck<'_>,
) -> io::Result<ProcessCapture> {
    command.capture_with_ceiling(
        None,
        limits,
        cancel,
        MAX_OUTPUT_BYTES,
        Some(process_check),
        Duration::from_millis(200),
    )
}

/// Bounded process-group capture with explicit `SIGTERM` -> bounded grace -> `SIGKILL`
/// group reaping on normal exit, failure, timeout, and cancellation (`#2763`).
#[allow(dead_code)]
pub(crate) fn bounded_capture_with_group_grace<'a, 'b>(
    command: &mut Command,
    limits: ProcessLimits,
    cancel: &Cancellation,
    exit_grace: Duration,
    process_check: Option<&'a mut (dyn FnMut() -> io::Result<()> + 'b)>,
) -> io::Result<ProcessCapture> {
    command.capture_with_ceiling(
        None,
        limits,
        cancel,
        MAX_OUTPUT_BYTES,
        process_check,
        exit_grace,
    )
}

trait CaptureWithCeiling {
    fn capture_with_ceiling<'a, 'b>(
        &mut self,
        stdin_bytes: Option<&[u8]>,
        limits: ProcessLimits,
        cancel: &Cancellation,
        ceiling: usize,
        process_check: Option<&'a mut (dyn FnMut() -> io::Result<()> + 'b)>,
        exit_grace: Duration,
    ) -> io::Result<ProcessCapture>;
}
impl CaptureWithCeiling for Command {
    fn capture_with_ceiling<'a, 'b>(
        &mut self,
        stdin_bytes: Option<&[u8]>,
        limits: ProcessLimits,
        cancel: &Cancellation,
        ceiling: usize,
        process_check: Option<&'a mut (dyn FnMut() -> io::Result<()> + 'b)>,
        exit_grace: Duration,
    ) -> io::Result<ProcessCapture> {
        let mut process_check = process_check;
        if limits.timeout.is_zero()
            || limits.max_output_bytes == 0
            || limits.max_output_bytes > ceiling
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid subprocess budget",
            ));
        }
        if cancel.is_cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "cancelled before spawn",
            ));
        }
        if let Some(check) = process_check.as_mut() {
            check()?;
        }
        #[cfg(not(unix))]
        {
            let _ = stdin_bytes;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "bounded process-group execution requires a Unix adapter",
            ))
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let has_stdin = stdin_bytes.is_some();
            self.stdin(if has_stdin {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
            #[cfg(target_os = "linux")]
            let parent_pid = std::process::id() as libc::pid_t;
            unsafe {
                self.pre_exec(move || {
                    raise_nofile_soft_limit_in_child(RECOMMENDED_NOFILE_CEILING);
                    #[cfg(target_os = "linux")]
                    {
                        if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                            return Err(io::Error::last_os_error());
                        }
                        if libc::getppid() != parent_pid {
                            return Err(io::Error::new(
                                io::ErrorKind::Interrupted,
                                "subprocess parent exited",
                            ));
                        }
                    }
                    Ok(())
                });
            }
            let started = Instant::now();
            let mut child = OwnedChild {
                child: self.spawn()?,
                reaped: false,
            };
            let mut stdin_pipe = if has_stdin {
                let pipe = child
                    .child
                    .stdin
                    .take()
                    .ok_or_else(|| io::Error::other("stdin unavailable"))?;
                nonblocking(&pipe)?;
                Some(pipe)
            } else {
                None
            };
            let stdin_payload = stdin_bytes.unwrap_or(&[]);
            let mut stdin_written = 0usize;
            if stdin_payload.is_empty() {
                stdin_pipe = None;
            }
            let mut stdout = child
                .child
                .stdout
                .take()
                .ok_or_else(|| io::Error::other("stdout unavailable"))?;
            let mut stderr = child
                .child
                .stderr
                .take()
                .ok_or_else(|| io::Error::other("stderr unavailable"))?;
            nonblocking(&stdout)?;
            nonblocking(&stderr)?;
            let mut out = Vec::new();
            let mut err = Vec::new();
            let check_interval = Duration::from_millis(250);
            let mut last_check = started;
            let termination = loop {
                if cancel.is_cancelled() {
                    break Termination::Cancelled;
                }
                if started.elapsed() >= limits.timeout {
                    break Termination::TimedOut;
                }
                if let Some(check) = process_check.as_mut()
                    && last_check.elapsed() >= check_interval
                {
                    // Returning early drops the owned group and reaps its leader.
                    check()?;
                    last_check = Instant::now();
                }
                let previous_progress = out.len() + err.len() + stdin_written;
                if let Some(pipe) = stdin_pipe.as_mut() {
                    for _ in 0..8 {
                        if stdin_written >= stdin_payload.len() {
                            break;
                        }
                        match pipe.write(&stdin_payload[stdin_written..]) {
                            Ok(0) => {
                                stdin_pipe = None;
                                break;
                            }
                            Ok(n) => {
                                stdin_written += n;
                            }
                            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {
                                stdin_pipe = None;
                                break;
                            }
                            Err(error) => return Err(error),
                        }
                    }
                    if stdin_written >= stdin_payload.len() {
                        stdin_pipe = None;
                    }
                }
                let (noisy_out, _) = drain(&mut stdout, &mut out, limits.max_output_bytes, 8)?;
                let (noisy_err, _) = drain(&mut stderr, &mut err, limits.max_output_bytes, 8)?;
                if noisy_out || noisy_err {
                    break Termination::OutputLimit;
                }
                let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
                let result = unsafe {
                    libc::waitid(
                        libc::P_PID,
                        child.child.id(),
                        info.as_mut_ptr(),
                        libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                    )
                };
                if result != 0 {
                    let error = io::Error::last_os_error();
                    if error.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    if error.raw_os_error() == Some(libc::ECHILD) {
                        child.reaped = true;
                    }
                    return Err(error);
                }
                if unsafe { info.assume_init().si_pid() != 0 } {
                    break Termination::Exited;
                }
                if out.len() + err.len() + stdin_written == previous_progress {
                    std::thread::sleep(Duration::from_millis(2));
                }
            };
            drop(stdin_pipe);
            let grace = if termination == Termination::Exited {
                exit_grace
            } else {
                exit_grace.max(Duration::from_millis(250))
            };
            child.terminate_group(termination == Termination::Exited, grace);
            let status = child.reap()?;
            if termination == Termination::Exited
                && let Some(check) = process_check.as_mut()
            {
                check()?;
            }
            // At most a pipe's buffered data remains after group termination. We
            // never wait for EOF, so inherited writers cannot hold up cleanup.
            let noisy_out = drain_final(&mut stdout, &mut out, limits.max_output_bytes)?;
            let noisy_err = drain_final(&mut stderr, &mut err, limits.max_output_bytes)?;
            let termination = if termination == Termination::Exited && (noisy_out || noisy_err) {
                Termination::OutputLimit
            } else {
                termination
            };
            Ok(ProcessCapture {
                output: Output {
                    status,
                    stdout: out,
                    stderr: err,
                },
                termination,
                duration: started.elapsed(),
            })
        }
    }
}

#[cfg(test)]
mod artifact_budget_tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn live_process_check_terminates_and_reaps_owned_child() {
        let directory = tempfile::tempdir().unwrap();
        let leader = directory.path().join("leader");
        let mut command = Command::new("/bin/sh");
        command
            .args([
                "-c",
                "printf '%s\\n' \"$$\" > \"$1\"; exec sleep 30",
                "fixture",
            ])
            .arg(&leader);
        let capture = bounded_capture_with_check(
            &mut command,
            ProcessLimits {
                timeout: Duration::from_secs(10),
                max_output_bytes: 1024,
            },
            &Cancellation::default(),
            &mut || {
                if std::fs::read_to_string(&leader).is_ok_and(|text| !text.is_empty()) {
                    return Err(io::Error::other("fixture reserve crossed"));
                }
                Ok(())
            },
        );
        assert_eq!(capture.unwrap_err().to_string(), "fixture reserve crossed");
        let pid: libc::pid_t = std::fs::read_to_string(leader)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
    }
    #[test]
    fn artifact_allowance_does_not_expand_ordinary_process_capture() {
        let limits = ProcessLimits {
            timeout: Duration::from_secs(1),
            max_output_bytes: MAX_OUTPUT_BYTES + 1,
        };
        let cancel = Cancellation::default();
        assert_eq!(
            Command::new("/no-spawn")
                .bounded_capture(limits, &cancel)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        cancel.cancel();
        // Validation accepts the declared artifact allowance, then cancellation
        // prevents spawn. No large allocation or external program is required.
        assert_eq!(
            Command::new("/no-spawn")
                .bounded_artifact_capture(limits, &cancel)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        let too_large = ProcessLimits {
            max_output_bytes: 256 * 1024 * 1024 + 64 * 1024 + 1,
            ..limits
        };
        assert_eq!(
            Command::new("/no-spawn")
                .bounded_artifact_capture(too_large, &cancel)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[cfg(unix)]
    #[test]
    fn bounded_stream_stdout_bounds_chunks_and_preserves_nonzero_failure() {
        let cancel = Cancellation::default();
        let limits = StreamLimits {
            timeout: Duration::from_secs(5),
            max_stream_bytes: 512 * 1024,
            max_stderr_bytes: 16 * 1024,
        };
        let mut max_chunk = 0usize;
        let mut total = 0u64;
        let capture = Command::new("/bin/sh")
            .args(["-c", "dd if=/dev/zero bs=4096 count=64 2>/dev/null"])
            .bounded_stream_stdout(limits, &cancel, &mut |chunk| {
                max_chunk = max_chunk.max(chunk.len());
                total += chunk.len() as u64;
                Ok(())
            })
            .unwrap();
        assert_eq!(capture.termination, Termination::Exited);
        assert!(capture.status.success());
        assert_eq!(capture.stdout_bytes, 256 * 1024);
        assert_eq!(total, 256 * 1024);
        assert!(
            max_chunk <= 65536,
            "stream chunks must remain bounded at <= 64 KiB, saw {max_chunk}"
        );

        // Partial output followed by non-zero exit must surface non-zero status
        let fail_capture = Command::new("/bin/sh")
            .args(["-c", "printf 'partial-bytes'; exit 7"])
            .bounded_stream_stdout(limits, &cancel, &mut |_chunk| Ok(()))
            .unwrap();
        assert_eq!(fail_capture.termination, Termination::Exited);
        assert_eq!(fail_capture.status.code(), Some(7));
        assert_eq!(fail_capture.stdout_bytes, 13);

        // Stream exceeding max_stream_bytes fails closed with OutputLimit
        let overflow_limits = StreamLimits {
            max_stream_bytes: 32 * 1024,
            ..limits
        };
        let overflow_capture = Command::new("/bin/sh")
            .args(["-c", "dd if=/dev/zero bs=4096 count=32 2>/dev/null"])
            .bounded_stream_stdout(overflow_limits, &cancel, &mut |_chunk| Ok(()))
            .unwrap();
        assert_eq!(overflow_capture.termination, Termination::OutputLimit);
    }

    #[cfg(unix)]
    #[test]
    fn bounded_capture_with_group_grace_reaps_leaked_grandchild_on_normal_exit() {
        let dir = tempfile::tempdir().unwrap();
        let grandchild_pid_file = dir.path().join("grandchild.pid");
        let mut command = Command::new("/bin/sh");
        command
            .args([
                "-c",
                "sleep 30 >/dev/null 2>&1 & printf '%s\\n' \"$!\" > \"$1\"; exit 0",
                "fixture-reap",
            ])
            .arg(&grandchild_pid_file);
        let capture = bounded_capture_with_group_grace(
            &mut command,
            ProcessLimits {
                timeout: Duration::from_secs(5),
                max_output_bytes: 16 * 1024,
            },
            &Cancellation::default(),
            Duration::from_millis(100),
            None,
        )
        .unwrap();
        assert_eq!(capture.termination, Termination::Exited);
        assert!(capture.output.status.success());

        let grandchild_pid: libc::pid_t = std::fs::read_to_string(&grandchild_pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // Give the OS kernel a brief moment to clear the SIGKILLed grandchild table entry.
        let mut alive = true;
        for _ in 0..20 {
            if unsafe { libc::kill(grandchild_pid, 0) } == -1
                && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
            {
                alive = false;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            !alive,
            "leaked grandchild pid {grandchild_pid} must be reaped when leader exits (#2763)"
        );
    }

    #[cfg(unix)]
    #[test]
    fn bounded_capture_with_group_grace_delivers_sigterm_before_sigkill_on_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let trap_marker = dir.path().join("sigterm.seen");
        let leader_pid_file = dir.path().join("leader.pid");
        let mut command = Command::new("/bin/sh");
        command
            .args([
                "-c",
                "printf '%s\\n' \"$$\" > \"$1\"; trap 'printf sigterm-seen > \"$2\"' TERM; while :; do sleep 1; done",
                "fixture-term-kill",
            ])
            .arg(&leader_pid_file)
            .arg(&trap_marker);
        let capture = bounded_capture_with_group_grace(
            &mut command,
            ProcessLimits {
                timeout: Duration::from_millis(250),
                max_output_bytes: 16 * 1024,
            },
            &Cancellation::default(),
            Duration::from_millis(200),
            None,
        )
        .unwrap();
        assert_eq!(capture.termination, Termination::TimedOut);
        assert_eq!(
            std::fs::read_to_string(&trap_marker).unwrap_or_default(),
            "sigterm-seen",
            "child must receive SIGTERM before SIGKILL escalation (#2763)"
        );
        let leader_pid: libc::pid_t = std::fs::read_to_string(&leader_pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_eq!(unsafe { libc::kill(leader_pid, 0) }, -1);
        assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/core/bounded_process_tests.rs"]
mod tests;
