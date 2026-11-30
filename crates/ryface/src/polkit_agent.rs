//! A terminal polkit agent for the duration of a command, the way `systemctl` does it:
//! when the CLI runs on a terminal outside a graphical session (tmux, SSH, a TTY), polkit
//! can then ask for the password right there instead of refusing.

use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::process::{Child, Command, Stdio};

/// Kills the agent when dropped.
#[derive(Debug)]
pub struct Agent(Child);

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts `pkttyagent` for this process if stdin is a terminal and the tool exists.
/// Returns once the agent has registered (or failed to start).
pub fn start() -> Option<Agent> {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        return None;
    }
    let mut fds = [0i32; 2];
    // SAFETY: pipe2 fills two descriptors.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return None;
    }
    // SAFETY: freshly created descriptors we own.
    let (mut read_end, write_end) = unsafe {
        (
            std::fs::File::from_raw_fd(fds[0]),
            OwnedFd::from_raw_fd(fds[1]),
        )
    };
    let wfd = write_end.as_raw_fd();
    let mut cmd = Command::new("pkttyagent");
    cmd.args([
        "--notify-fd",
        &wfd.to_string(),
        "--fallback",
        "--process",
        &std::process::id().to_string(),
    ])
    .stdout(Stdio::null());
    // SAFETY: only async-signal-safe calls between fork and exec: clear CLOEXEC on the pipe.
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(move || {
            let flags = libc::fcntl(wfd, libc::F_GETFD);
            if flags >= 0 {
                libc::fcntl(wfd, libc::F_SETFD, flags & !libc::FD_CLOEXEC);
            }
            Ok(())
        });
    }
    let child = cmd.spawn().ok()?;
    drop(write_end);
    // pkttyagent closes the notify fd once registered.
    let mut b = [0u8; 1];
    let _ = read_end.read(&mut b);
    Some(Agent(child))
}
