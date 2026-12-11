//! `--status-socket PATH`: the heard position for NPLAY, as JSON lines on a
//! Unix socket (mode 0600, in a directory NPLAY keeps private).
//!
//! A client gets the current status at once and then one line per change
//! (see `clock.rs` and docs/STATUS.md). Nothing is read from clients. Writes
//! never block the receiver: a client that does not keep up is dropped.

use crate::clock::Status;
use log::{info, warn};
use std::io::Write;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// At most this many readers (NPLAY, a diagnostic).
const MAX_CLIENTS: usize = 8;

struct Shared {
    clients: Vec<UnixStream>,
    last: String,
}

pub struct StatusServer {
    path: PathBuf,
    shared: Arc<Mutex<Shared>>,
}

impl StatusServer {
    /// Listen at `path`. An old socket there (a receiver that died) is
    /// replaced; anything else is refused.
    pub fn bind(path: &Path) -> Result<StatusServer, String> {
        if let Ok(m) = std::fs::symlink_metadata(path) {
            if !m.file_type().is_socket() {
                return Err(format!(
                    "--status-socket {}: exists and is not a socket",
                    path.display()
                ));
            }
            let _ = std::fs::remove_file(path);
        }
        let listener = UnixListener::bind(path)
            .map_err(|e| format!("--status-socket {}: {e}", path.display()))?;
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        let shared = Arc::new(Mutex::new(Shared {
            clients: Vec::new(),
            last: Status::default().line(),
        }));
        let sh = shared.clone();
        std::thread::Builder::new()
            .name("niruspot-status".into())
            .spawn(move || {
                for conn in listener.incoming() {
                    let Ok(mut c) = conn else { continue };
                    if !same_user(&c) {
                        continue;
                    }
                    let Ok(mut g) = sh.lock() else { break };
                    if g.clients.len() >= MAX_CLIENTS {
                        continue;
                    }
                    let _ = c.set_nonblocking(true);
                    if c.write_all(g.last.as_bytes()).is_ok() {
                        g.clients.push(c);
                    }
                }
            })
            .map_err(|e| format!("status thread: {e}"))?;
        info!("status socket: {}", path.display());
        Ok(StatusServer {
            path: path.to_path_buf(),
            shared,
        })
    }

    /// Send a status to every reader.
    pub fn publish(&self, s: &Status) {
        let line = s.line();
        let Ok(mut g) = self.shared.lock() else {
            return;
        };
        g.clients.retain_mut(|c| match c.write(line.as_bytes()) {
            Ok(n) if n == line.len() => true,
            Err(e) if e.kind() != std::io::ErrorKind::WouldBlock => false,
            _ => {
                warn!("status socket: dropped a reader that did not keep up");
                false
            }
        });
        g.last = line;
    }
}

impl Drop for StatusServer {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Only the receiver's own user may read (the socket's mode already says
/// so; this also covers a directory with a wider mode).
fn same_user(c: &UnixStream) -> bool {
    use std::os::fd::AsRawFd;
    let mut cred = libc::ucred {
        pid: 0,
        uid: u32::MAX,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: a valid socket and a ucred-sized buffer.
    let r = unsafe {
        libc::getsockopt(
            c.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    r == 0 && cred.uid == unsafe { libc::getuid() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::State;
    use std::io::{BufRead, BufReader};

    #[test]
    fn readers_get_the_current_status_and_every_change() {
        let d = std::env::temp_dir().join(format!("niruspot-status-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("s.sock");
        std::fs::write(&p, b"x").unwrap();
        assert!(
            StatusServer::bind(&p).is_err(),
            "a regular file is not replaced"
        );
        std::fs::remove_file(&p).unwrap();
        let srv = StatusServer::bind(&p).unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&p).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0);
        }
        let mut s = Status {
            state: State::Playing,
            track: "spotify:track:x".into(),
            position_ms: 5,
            at_ns: 7,
            latency_ms: 1,
            duration_ms: 9,
        };
        srv.publish(&s);
        let mut r = BufReader::new(UnixStream::connect(&p).unwrap());
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        assert!(line.contains("\"position_ms\":5"), "{line}");
        // The reader is registered once its first line is sent.
        for _ in 0..100 {
            if srv.shared.lock().unwrap().clients.len() == 1 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        s.position_ms = 6;
        srv.publish(&s);
        line.clear();
        r.read_line(&mut line).unwrap();
        assert!(line.contains("\"position_ms\":6"), "{line}");
        drop(srv);
        assert!(!p.exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
