//! Chi c'è dall'altra parte di un collegamento su 127.0.0.1? Le porte locali le può aprire o chiamare qualunque utente dello stesso computer: qui si controlla a chi appartengono davvero.
use std::net::SocketAddr;
use tokio::net::TcpStream;

fn ends(c: &TcpStream) -> Option<(u16, u16)> { match (c.peer_addr().ok()?, c.local_addr().ok()?) { (SocketAddr::V4(far), SocketAddr::V4(me)) if far.ip().is_loopback() => Some((far.port(), me.port())), _ => None } }

/// Utente che tiene l'altro capo. Va chiesto quando l'altro ha già chiamato o risposto: un collegamento non ancora accettato risulta di root.
#[cfg(target_os = "linux")]
pub fn owner(c: &TcpStream) -> Option<u32> { let (far, me) = ends(c)?; find(&std::fs::read_to_string("/proc/net/tcp").ok()?, far, me) }
#[cfg(target_os = "linux")]
fn find(table: &str, far: u16, me: u16) -> Option<u32> {
    let (a, b) = (format!("0100007F:{far:04X}"), format!("0100007F:{me:04X}"));
    table.lines().skip(1).find_map(|l| { let f: Vec<&str> = l.split_whitespace().collect(); (f.get(1) == Some(&&*a) && f.get(2) == Some(&&*b)).then(|| f.get(7)?.parse().ok()).flatten() })
}
/// È un programma di questo stesso utente (o dell'amministratore)?
#[cfg(target_os = "linux")]
pub fn mine(c: &TcpStream) -> bool { owner(c).is_some_and(|u| u == 0 || u == unsafe { libc::geteuid() }) } // SAFETY: legge un numero, non può fallire.

/// Programma che tiene l'altro capo.
#[cfg(windows)]
pub fn process(c: &TcpStream) -> Option<u32> {
    use windows_sys::Win32::{NetworkManagement::IpHelper::{GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL}, Networking::WinSock::AF_INET}; let (far, me) = ends(c)?; let mut size = 1u32 << 16;
    for _ in 0..5 {
        // A gruppi di quattro byte: la tabella comincia con un numero e continua con righe fatte solo di numeri a 32 bit.
        let mut b = vec![0u32; size as usize / 4 + 1]; let mut n = (b.len() * 4) as u32;
        // SAFETY: Windows scrive al massimo `n` byte nel blocco, allineato e lungo proprio `n`.
        let r = unsafe { GetExtendedTcpTable(b.as_mut_ptr().cast(), &mut n, 0, AF_INET as u32, TCP_TABLE_OWNER_PID_ALL, 0) }; if r == 122 { size = n + 4096; continue } if r != 0 { return None }
        let port = |v: u32| u16::from_be(v as u16); let row = size_of::<MIB_TCPROW_OWNER_PID>() / 4; let home = u32::from_ne_bytes([127, 0, 0, 1]);
        // Stato, indirizzo e porta da questa parte, indirizzo e porta dall'altra, programma.
        return b[1..].chunks_exact(row).take(b[0] as usize).find(|r| r[1] == home && port(r[2]) == far && r[3] == home && port(r[4]) == me).map(|r| r[5])
    } None
}
/// Stessa sessione di Windows: su un server con più utenti collegati ognuno ha la sua.
#[cfg(windows)]
pub fn mine(c: &TcpStream) -> bool {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId; let session = |p: u32| { let mut s = 0; (unsafe { ProcessIdToSessionId(p, &mut s) } != 0).then_some(s) }; // SAFETY: scrive un solo numero, in una variabile nostra.
    process(c).and_then(session).is_some_and(|s| Some(s) == session(std::process::id()))
}

#[cfg(all(test, target_os = "linux"))]
mod tests { use super::*;
    #[tokio::test] async fn altro_capo() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(); let a = TcpStream::connect(l.local_addr().unwrap()).await.unwrap(); let (b, _) = l.accept().await.unwrap(); let me = unsafe { libc::geteuid() }; assert_eq!((owner(&a), owner(&b)), (Some(me), Some(me))); assert!(mine(&a) && mine(&b));
        let t = "  sl  local_address rem_address\n   0: 0100007F:1F90 0100007F:C350 01 00000000:00000000 00:00000000 00000000  1001 0 1 1\n   1: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0 0 1 1"; assert_eq!((find(t, 8080, 50000), find(t, 50000, 8080)), (Some(1001), None))
    }
}
