//! Bounded networksetup subprocesses; sysproxy still validates arguments and exit status.
use std::{
    io::{self, Read},
    os::unix::io::AsRawFd,
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

pub struct SystemProxyRunner;
impl sysproxy::macos::CommandRunner for SystemProxyRunner {
    fn run(&mut self, args: &[&str]) -> io::Result<Output> {
        capture(
            Command::new("/usr/sbin/networksetup")
                .args(args)
                .env("LC_ALL", "C"),
            Duration::from_secs(5),
        )
    }
}

fn drain(pipe: &mut (impl Read + AsRawFd), bytes: &mut Vec<u8>) -> io::Result<bool> {
    let mut buf = [0; 8192];
    loop {
        match pipe.read(&mut buf) {
            Ok(0) => return Ok(true),
            Ok(n) => {
                if bytes.len() + n > 1024 * 1024 {
                    return Err(io::Error::other("networksetup output exceeded limit"));
                }
                bytes.extend_from_slice(&buf[..n]);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

fn nonblocking(pipe: &impl AsRawFd) -> io::Result<()> {
    // Owned pipe descriptors, not shared with any other reader.
    let flags = unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_GETFL) };
    if flags < 0
        || unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn capture(command: &mut Command, timeout: Duration) -> io::Result<Output> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let result = (|| {
        nonblocking(&stdout)?;
        nonblocking(&stderr)?;
        let deadline = Instant::now() + timeout;
        loop {
            let stdout_closed = drain(&mut stdout, &mut out)?;
            let stderr_closed = drain(&mut stderr, &mut err)?;
            if let Some(status) = child.try_wait()? {
                drain(&mut stdout, &mut out)?;
                drain(&mut stderr, &mut err)?;
                return Ok(Output {
                    status,
                    stdout: out,
                    stderr: err,
                });
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "networksetup timed out",
                ));
            }
            if stdout_closed && stderr_closed {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            }
            // poll wakes as soon as either pipe has output, without a fixed per-call sleep.
            let mut fds = [
                libc::pollfd {
                    fd: if stdout_closed {
                        -1
                    } else {
                        stdout.as_raw_fd()
                    },
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: if stderr_closed {
                        -1
                    } else {
                        stderr.as_raw_fd()
                    },
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            unsafe {
                libc::poll(fds.as_mut_ptr(), 2, 10);
            }
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stalled_command_times_out_and_is_reaped() {
        let started = Instant::now();
        let error = capture(
            Command::new("/bin/sleep").arg("10"),
            Duration::from_millis(40),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(1));
    }
    #[test]
    fn output_and_nonzero_status_are_preserved() {
        let output = capture(
            Command::new("/bin/sh").args(["-c", "printf output; printf error >&2; exit 3"]),
            Duration::from_secs(1),
        )
        .unwrap();
        assert_eq!(output.stdout, b"output");
        assert_eq!(output.stderr, b"error");
        assert_eq!(output.status.code(), Some(3));
    }
}
