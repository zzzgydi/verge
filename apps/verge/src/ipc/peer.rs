//! Unix socket 对端身份校验。
//!
//! 守护进程只接受同一用户的连接。macOS 上用 `LOCAL_PEERCRED` 取对端 uid，
//! Linux 上用 `SO_PEERCRED` 取对端 uid；Windows 使用每会话随机密钥校验。

#[cfg(unix)]
use std::io;
#[cfg(unix)]
use std::os::unix::net::UnixStream;

/// 取对端进程 uid。macOS 上通过 `getsockopt(LOCAL_PEERCRED)` 获得。
#[cfg(all(unix, target_os = "macos"))]
pub fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    use std::os::fd::AsRawFd;

    let mut credential: libc::xucred = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::xucred>() as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERCRED,
            &mut credential as *mut _ as *mut libc::c_void,
            &mut length,
        )
    };
    if result == 0 {
        Ok(credential.cr_uid)
    } else {
        Err(io::Error::last_os_error())
    }
}

/// 取对端进程 uid。Linux 上通过 `getsockopt(SO_PEERCRED)` 获得。
#[cfg(all(unix, target_os = "linux"))]
pub fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    use std::os::fd::AsRawFd;

    let mut credential: libc::ucred = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut credential as *mut _ as *mut libc::c_void,
            &mut length,
        )
    };
    if result == 0 {
        Ok(credential.uid)
    } else {
        Err(io::Error::last_os_error())
    }
}

/// 其它 Unix 平台暂不支持对端校验。
#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
pub fn peer_uid(_stream: &UnixStream) -> io::Result<u32> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "peer uid verification is only supported on macOS and Linux",
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn peer_uid_matches_current_user_for_self_connection() {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            use std::os::unix::net::UnixStream;

            let (a, b) = UnixStream::pair().unwrap();
            let uid = super::peer_uid(&a).unwrap();
            let expected = unsafe { libc::geteuid() };
            assert_eq!(uid, expected);
            drop(b);
        }
    }
}
