//! Who is at the other end of a connection on 127.0.0.1? Any user of the same computer can open or call local ports:
//! here it is checked who they really belong to.
use std::net::SocketAddr;
use tokio::net::TcpStream;

fn ends(c: &TcpStream) -> Option<(u16, u16)> {
    match (c.peer_addr().ok()?, c.local_addr().ok()?) {
        (SocketAddr::V4(far), SocketAddr::V4(me)) if far.ip().is_loopback() => Some((far.port(), me.port())),
        _ => None,
    }
}

/// The user who holds the other end. To be asked once the other has already called or answered: a connection not
/// accepted yet appears to belong to root.
#[cfg(target_os = "linux")]
pub fn owner(c: &TcpStream) -> Option<u32> {
    let (far, me) = ends(c)?;
    find(&std::fs::read_to_string("/proc/net/tcp").ok()?, far, me)
}
#[cfg(target_os = "linux")]
fn find(table: &str, far: u16, me: u16) -> Option<u32> {
    let (a, b) = (format!("0100007F:{far:04X}"), format!("0100007F:{me:04X}"));
    table.lines().skip(1).find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        let uid = (f.get(1) == Some(&&*a) && f.get(2) == Some(&&*b)).then(|| f.get(7)?.parse().ok()).flatten();
        // Once closed it appears to belong to root on older kernels, whoever had opened it. Newer ones still say who.
        uid.filter(|u| *u != 0 || f[3] == "01")
    })
}
/// Is it a program of this same user (or of the administrator)?
#[cfg(target_os = "linux")]
pub fn mine(c: &TcpStream) -> bool {
    owner(c).is_some_and(|u| u == 0 || u == unsafe { libc::geteuid() })
} // SAFETY: reads a number, it can't fail.

/// The program that holds the other end.
#[cfg(windows)]
pub fn process(c: &TcpStream) -> Option<u32> {
    use windows_sys::Win32::{
        NetworkManagement::IpHelper::{GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL},
        Networking::WinSock::AF_INET,
    };
    let (far, me) = ends(c)?;
    let mut size = 1u32 << 16;
    for _ in 0..5 {
        // In groups of four bytes: the table starts with a number and goes on with rows made only of 32-bit numbers.
        let mut b = vec![0u32; size as usize / 4 + 1];
        let mut n = (b.len() * 4) as u32;
        // SAFETY: Windows writes at most `n` bytes in the block, which is aligned and exactly `n` long.
        let r = unsafe {
            GetExtendedTcpTable(b.as_mut_ptr().cast(), &mut n, 0, AF_INET as u32, TCP_TABLE_OWNER_PID_ALL, 0)
        };
        if r == 122 {
            size = n + 4096;
            continue;
        }
        if r != 0 {
            return None;
        }
        let port = |v: u32| u16::from_be(v as u16);
        let row = size_of::<MIB_TCPROW_OWNER_PID>() / 4;
        let home = u32::from_ne_bytes([127, 0, 0, 1]);
        // State, address and port on this side, address and port on the other, program.
        return b[1..]
            .chunks_exact(row)
            .take(b[0] as usize)
            .find(|r| r[1] == home && port(r[2]) == far && r[3] == home && port(r[4]) == me)
            .map(|r| r[5]);
    }
    None
}
/// The same Windows session: on a server with several users connected each has their own.
#[cfg(windows)]
pub fn mine(c: &TcpStream) -> bool {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    let session = |p: u32| {
        let mut s = 0;
        (unsafe { ProcessIdToSessionId(p, &mut s) } != 0).then_some(s)
    }; // SAFETY: writes a single number, in a variable of ours.
    process(c).and_then(session).is_some_and(|s| Some(s) == session(std::process::id()))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    #[tokio::test]
    async fn other_end() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a = TcpStream::connect(l.local_addr().unwrap()).await.unwrap();
        let (b, _) = l.accept().await.unwrap();
        let me = unsafe { libc::geteuid() };
        assert_eq!((owner(&a), owner(&b)), (Some(me), Some(me)));
        assert!(mine(&a) && mine(&b));
        // Called and gone: a newer kernel still knows who it was, an older one doesn't. Never does it pass for root.
        drop(a);
        assert!(me == 0 || owner(&b) != Some(0));
        let t = "  sl  local_address rem_address\n   0: 0100007F:1F90 0100007F:C350 01 00000000:00000000 00:00000000 00000000  1001 0 1 1\n   1: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0 0 1 1";
        assert_eq!((find(t, 8080, 50000), find(t, 50000, 8080)), (Some(1001), None));
        let root =
            |state: &str| find(&t.replace("C350 01", &format!("C350 {state}")).replace("1001", "0"), 8080, 50000);
        assert_eq!((root("01"), root("04"), root("06")), (Some(0), None, None))
    }
}
