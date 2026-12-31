//! The operating system's TLS (OpenSSL on Linux, Schannel on Windows), only for remote desktops up to Windows Server
//! 2012 R2: with an RSA certificate they know no cipher that rustls accepts. It comes into play only if the session
//! allows the old encryption and rustls has already found nothing in common with the server.
use crate::{ssh::Boxed, tr};
use std::{io, time::Duration};
use tokio::time::timeout;

/// Attempts, from the best to the oldest. The server chooses among what it is offered, and an old one may prefer the
/// worse: that is why each attempt adds only a little.
/// 0 = TLS 1.2 with a new key for each connection, so a recording can't be decrypted later with the server's key.
/// 1 = the same, but also with SHA-1 and from TLS 1.0. 2 = also RSA key exchange, without that protection.
/// Schannel is less strict: it offers RSA key exchange with AES-GCM from the first attempt, even though it isn't in the
/// list we give it. ECDHE comes before it, but on Windows a server that insists on RSA can still get it.
pub const STEPS: usize = 3;

/// TLS on `raw`, with the server's certificate. As with rustls, the certificate is not judged here: whoever calls
/// checks its fingerprint. The exchange proves that the server owns its key. The kind of error matters: a line that
/// dropped or a server that is slow says nothing about its ciphers.
pub async fn connect(raw: Boxed, host: &str, step: usize) -> io::Result<(Boxed, Vec<u8>)> {
    // On Windows also the search for the certificate's chain is in here, and without internet it takes its time.
    let patience = Duration::from_secs(if cfg!(windows) { 60 } else { 20 });
    timeout(patience, open(raw, host, step)).await.unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
}
fn no_certificate() -> io::Error {
    io::Error::other(tr!("Il server RDP non ha presentato un certificato"))
}
/// Only a name is sent in the greeting, never an address.
fn has_name(host: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_err() && !host.contains(':')
}

#[cfg(target_os = "linux")]
async fn open(raw: Boxed, host: &str, step: usize) -> io::Result<(Boxed, Vec<u8>)> {
    let mut s = settings(step)?;
    if has_name(host) {
        s.set_hostname(host)?
    }
    let mut t = tokio_openssl::SslStream::new(s, raw)?;
    std::pin::Pin::new(&mut t).connect().await.map_err(|e| {
        let text = e.to_string();
        match e.into_io_error() {
            Ok(e) => e,
            // OpenSSL 3 has an error of its own for whoever closes without a word.
            Err(e) if e.code() == openssl::ssl::ErrorCode::SYSCALL || text.contains("unexpected eof") => {
                io::Error::new(io::ErrorKind::UnexpectedEof, text)
            }
            Err(_) => io::Error::other(text),
        }
    })?;
    let c = t.ssl().peer_certificate().ok_or_else(no_certificate)?.to_der()?;
    Ok((Box::new(t), c))
}
#[cfg(target_os = "linux")]
fn settings(step: usize) -> Result<openssl::ssl::Ssl, openssl::error::ErrorStack> {
    use openssl::ssl::{Ssl, SslContext, SslMethod, SslOptions, SslVerifyMode, SslVersion};
    let mut c = SslContext::builder(SslMethod::tls_client())?;
    c.set_verify(SslVerifyMode::NONE);
    c.set_min_proto_version(Some(if step == 0 { SslVersion::TLS1_2 } else { SslVersion::TLS1 }))?;
    c.set_max_proto_version(Some(SslVersion::TLS1_2))?;
    // With the usual security level OpenSSL would refuse SHA-1 and TLS 1.0.
    c.set_cipher_list(match step {
        0 => "ECDHE+AESGCM:DHE+AESGCM:ECDHE+AES:DHE+AES:!aNULL:!eNULL:!SHA1",
        1 => "ECDHE+AESGCM:DHE+AESGCM:ECDHE+AES:DHE+AES:!aNULL:!eNULL:@SECLEVEL=0",
        _ => "ECDHE+AESGCM:DHE+AESGCM:ECDHE+AES:DHE+AES:RSA+AESGCM:RSA+AES:!aNULL:!eNULL:@SECLEVEL=0",
    })?;
    // In TLS 1.0 OpenSSL sends an empty record first, and Microsoft's RDP server drops the connection: FreeRDP and
    // rdesktop turn it off too.
    c.set_options(SslOptions::DONT_INSERT_EMPTY_FRAGMENTS);
    Ssl::new(&c.build())
}

#[cfg(windows)]
use windows_side::open;
#[cfg(windows)]
mod windows_side {
    use super::*;
    use schannel::{
        schannel_cred::{Algorithm, Direction, Protocol, SchannelCred},
        tls_stream::{Builder, HandshakeError, MidHandshakeTlsStream, TlsStream},
    };
    use std::{
        io::{ErrorKind::WouldBlock, Read, Write},
        pin::Pin,
        task::{Context, Poll, ready},
    };
    use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};

    /// Schannel reads and writes here, the network is on the other side: this way it never has to wait.
    #[derive(Default)]
    pub struct Wire {
        arrived: Vec<u8>,
        leaving: Vec<u8>,
        over: bool,
    }
    impl Read for Wire {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            if self.arrived.is_empty() && !self.over {
                return Err(WouldBlock.into());
            }
            let n = b.len().min(self.arrived.len());
            b[..n].copy_from_slice(&self.arrived[..n]);
            self.arrived.drain(..n);
            Ok(n)
        }
    }
    impl Write for Wire {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.leaving.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    struct Channel {
        tls: TlsStream<Wire>,
        raw: Boxed,
        closing: bool,
    }
    impl Channel {
        fn drain(&mut self, c: &mut Context) -> Poll<io::Result<()>> {
            while !self.tls.get_ref().leaving.is_empty() {
                let n = ready!(Pin::new(&mut self.raw).poll_write(c, &self.tls.get_ref().leaving))?;
                if n == 0 {
                    return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
                }
                self.tls.get_mut().leaving.drain(..n);
            }
            Poll::Ready(Ok(()))
        }
    }
    impl AsyncRead for Channel {
        fn poll_read(mut self: Pin<&mut Self>, c: &mut Context, b: &mut ReadBuf) -> Poll<io::Result<()>> {
            loop {
                let before = self.tls.get_ref().leaving.len();
                match self.tls.read(b.initialize_unfilled()) {
                    Ok(n) => {
                        b.advance(n);
                        return Poll::Ready(Ok(()));
                    }
                    // The server wants to negotiate again halfway through: like rustls, no.
                    Err(e) if e.kind() == WouldBlock && self.tls.get_ref().leaving.len() > before => {
                        return Poll::Ready(Err(io::ErrorKind::Unsupported.into()));
                    }
                    Err(e) if e.kind() == WouldBlock => {}
                    Err(e) => return Poll::Ready(Err(e)),
                }
                let mut space = [0; 16384];
                let mut got = ReadBuf::new(&mut space);
                ready!(Pin::new(&mut self.raw).poll_read(c, &mut got))?;
                let wire = self.tls.get_mut();
                wire.over = got.filled().is_empty();
                wire.arrived.extend_from_slice(got.filled())
            }
        }
    }
    impl AsyncWrite for Channel {
        fn poll_write(mut self: Pin<&mut Self>, c: &mut Context, b: &[u8]) -> Poll<io::Result<usize>> {
            // What was encrypted before leaves first: no unlimited queue if the network is slow.
            ready!(self.drain(c))?;
            let n = self.tls.write(b)?;
            if let Poll::Ready(Err(e)) = self.drain(c) {
                return Poll::Ready(Err(e));
            }
            Poll::Ready(Ok(n))
        }
        fn poll_flush(mut self: Pin<&mut Self>, c: &mut Context) -> Poll<io::Result<()>> {
            ready!(self.drain(c))?;
            Pin::new(&mut self.raw).poll_flush(c)
        }
        fn poll_shutdown(mut self: Pin<&mut Self>, c: &mut Context) -> Poll<io::Result<()>> {
            if !self.closing {
                self.closing = true;
                let _ = self.tls.shutdown();
            }
            ready!(self.drain(c))?;
            Pin::new(&mut self.raw).poll_shutdown(c)
        }
    }

    enum Hand {
        Done(TlsStream<Wire>),
        Waits(MidHandshakeTlsStream<Wire>),
    }
    /// Schannel builds the certificate's chain even though nobody judges it, and may look for it on the network: not on
    /// the threads that serve everyone.
    async fn work(
        f: impl FnOnce() -> Result<TlsStream<Wire>, HandshakeError<Wire>> + Send + 'static,
    ) -> io::Result<Hand> {
        match tokio::task::spawn_blocking(f).await.map_err(io::Error::other)? {
            Ok(t) => Ok(Hand::Done(t)),
            Err(HandshakeError::Interrupted(m)) => Ok(Hand::Waits(m)),
            Err(HandshakeError::Failure(e)) => Err(e),
        }
    }
    async fn handshake(raw: &mut Boxed, host: &str, step: usize) -> io::Result<TlsStream<Wire>> {
        use Algorithm::*;
        let mut can = vec![EcdhEphem, DhEphem, RsaSign, Aes128, Aes256, Sha256, Sha384];
        if step > 0 {
            can.push(Sha1)
        }
        if step > 1 {
            can.push(RsaKeyx)
        }
        let old = [Protocol::Tls12, Protocol::Tls11, Protocol::Tls10];
        let cred = SchannelCred::builder()
            .enabled_protocols(if step == 0 { &old[..1] } else { &old })
            .supported_algorithms(&can)
            .acquire(Direction::Outbound)?;
        let mut b = Builder::new();
        b.domain(host).use_sni(has_name(host)).accept_invalid_hostnames(true).verify_callback(|_| Ok(()));
        let mut h = work(move || b.connect(cred, Wire::default())).await?;
        loop {
            let wire = match &mut h {
                Hand::Done(t) => t.get_mut(),
                Hand::Waits(m) => m.get_mut(),
            };
            raw.write_all(&std::mem::take(&mut wire.leaving)).await?;
            raw.flush().await?;
            match h {
                Hand::Done(t) => return Ok(t),
                Hand::Waits(mut m) => {
                    let mut space = vec![0; 16384];
                    let n = timeout(Duration::from_secs(20), raw.read(&mut space)).await??;
                    let wire = m.get_mut();
                    wire.over = n == 0;
                    wire.arrived.extend_from_slice(&space[..n]);
                    h = work(move || m.handshake()).await?
                }
            }
        }
    }
    pub async fn open(mut raw: Boxed, host: &str, step: usize) -> io::Result<(Boxed, Vec<u8>)> {
        let tls = handshake(&mut raw, host, step).await?;
        let cert = tls.peer_certificate().map_err(|_| no_certificate())?.to_der().to_vec();
        Ok((Box::new(Channel { tls, raw, closing: false }), cert))
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use openssl::{asn1::Asn1Time, hash::MessageDigest, pkey::PKey, rsa::Rsa, ssl, x509::X509};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    /// A server with these ciphers: what each of the two sides sees at the end.
    async fn meet(ciphers: &str, max: ssl::SslVersion, step: Option<usize>) -> Result<String, String> {
        let key = PKey::from_rsa(Rsa::generate(2048).unwrap()).unwrap();
        let mut x = X509::builder().unwrap();
        x.set_pubkey(&key).unwrap();
        x.set_not_before(&Asn1Time::days_from_now(0).unwrap()).unwrap();
        x.set_not_after(&Asn1Time::days_from_now(9).unwrap()).unwrap();
        x.sign(&key, MessageDigest::sha256()).unwrap();
        let x = x.build();
        let mut c = ssl::SslContext::builder(ssl::SslMethod::tls_server()).unwrap();
        c.set_min_proto_version(Some(ssl::SslVersion::TLS1)).unwrap();
        c.set_max_proto_version(Some(max)).unwrap();
        c.set_cipher_list(&format!("{ciphers}:@SECLEVEL=0")).unwrap();
        c.set_options(ssl::SslOptions::CIPHER_SERVER_PREFERENCE);
        c.set_certificate(&x).unwrap();
        c.set_private_key(&key).unwrap();
        let (a, b) = tokio::io::duplex(1 << 16);
        let mut server = tokio_openssl::SslStream::new(ssl::Ssl::new(&c.build()).unwrap(), a).unwrap();
        tokio::spawn(async move {
            if std::pin::Pin::new(&mut server).accept().await.is_ok() {
                let s = server.ssl();
                let said = format!("{} {}", s.version_str(), s.current_cipher().unwrap().name());
                let _ = server.write_all(said.as_bytes()).await;
                let _ = server.shutdown().await;
            }
        });
        let mut said = String::new();
        match step {
            None => crate::rdp::tls(crate::rdp::tls_config(false, false), Box::new(b), "server.test")
                .await
                .map_err(|e| e.to_string())?
                .read_to_string(&mut said)
                .await
                .map_err(|e| e.to_string())?,
            Some(n) => {
                let (mut t, cert) = connect(Box::new(b), "server.test", n).await.map_err(|e| e.to_string())?;
                assert_eq!(cert, x.to_der().unwrap());
                t.read_to_string(&mut said).await.map_err(|e| e.to_string())?
            }
        };
        Ok(said)
    }
    /// The ciphers that Microsoft documents for Windows Server 2012 R2 and an RSA certificate, in its order.
    const R2: &str = "ECDHE-RSA-AES256-SHA384:ECDHE-RSA-AES128-SHA256:ECDHE-RSA-AES256-SHA:ECDHE-RSA-AES128-SHA:\
                      DHE-RSA-AES256-GCM-SHA384:DHE-RSA-AES128-GCM-SHA256:AES256-GCM-SHA384:AES128-GCM-SHA256:AES256-SHA";
    #[tokio::test]
    async fn server_2012_r2() {
        assert!(meet(R2, ssl::SslVersion::TLS1_2, None).await.is_err(), "rustls is enough: this module can go");
        assert_eq!(meet(R2, ssl::SslVersion::TLS1_2, Some(0)).await.unwrap(), "TLSv1.2 ECDHE-RSA-AES256-SHA384");
    }
    #[tokio::test]
    async fn older_only_at_the_end() {
        for (ciphers, max, want) in [
            ("AES256-GCM-SHA384", ssl::SslVersion::TLS1_2, "TLSv1.2 AES256-GCM-SHA384"),
            ("ECDHE-RSA-AES256-SHA", ssl::SslVersion::TLS1, "TLSv1 ECDHE-RSA-AES256-SHA"),
            ("AES128-SHA", ssl::SslVersion::TLS1, "TLSv1 AES128-SHA"),
        ] {
            let mut got = vec![];
            for step in 0..STEPS {
                got.extend(meet(ciphers, max, Some(step)).await)
            }
            assert_eq!(got.len(), if want.contains("ECDHE") { 2 } else { 1 }, "{ciphers}");
            assert_eq!(got[0], want);
        }
        // Even a server that would rather use the old exchange doesn't get it, if it knows a better one.
        for (ciphers, max, step, want) in [
            (
                "AES256-GCM-SHA384:ECDHE-RSA-AES256-SHA384",
                ssl::SslVersion::TLS1_2,
                0,
                "TLSv1.2 ECDHE-RSA-AES256-SHA384",
            ),
            ("AES256-SHA:ECDHE-RSA-AES256-SHA", ssl::SslVersion::TLS1_2, 1, "TLSv1.2 ECDHE-RSA-AES256-SHA"),
            ("AES256-SHA:ECDHE-RSA-AES256-SHA", ssl::SslVersion::TLS1, 1, "TLSv1 ECDHE-RSA-AES256-SHA"),
        ] {
            for before in 0..step {
                assert!(meet(ciphers, max, Some(before)).await.is_err(), "{ciphers}")
            }
            assert_eq!(meet(ciphers, max, Some(step)).await.unwrap(), want);
        }
    }
    #[tokio::test]
    async fn nothing_weaker() {
        for ciphers in ["RC4-SHA:AECDH-AES128-SHA:NULL-SHA", "DES-CBC3-SHA:NULL-SHA"] {
            for step in 0..STEPS {
                assert!(meet(ciphers, ssl::SslVersion::TLS1_2, Some(step)).await.is_err(), "{ciphers}")
            }
        }
    }
    /// Only what the server says counts as an answer: not a line that drops, not silence.
    #[tokio::test]
    async fn dropped_is_not_refused() {
        let (a, b) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            let mut a = a;
            let _ = a.read(&mut [0; 4096]).await;
        });
        assert_eq!(connect(Box::new(b), "server.test", 0).await.err().unwrap().kind(), io::ErrorKind::UnexpectedEof);
        let (a, b) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            let mut a = a;
            let _ = a.read(&mut [0; 4096]).await;
            let _ = a.write_all(&[21, 3, 3, 0, 2, 2, 40]).await; // handshake_failure
            let _ = a.shutdown().await;
        });
        assert_eq!(connect(Box::new(b), "server.test", 0).await.err().unwrap().kind(), io::ErrorKind::Other);
    }
}
