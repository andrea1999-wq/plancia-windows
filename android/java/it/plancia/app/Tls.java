package it.plancia.app;

import java.io.*;
import java.net.Socket;
import java.nio.ByteBuffer;
import java.security.*;
import java.security.cert.X509Certificate;
import javax.net.ssl.*;

/** TLS sopra un collegamento qualunque, anche dentro un server ponte: niente porte aperte sul telefono. */
final class Tls {
  private static final ByteBuffer NONE = ByteBuffer.allocate(0);
  private final SSLEngine e; private final Way.Duct d; private ByteBuffer net, app; private final ByteBuffer wire; private boolean end;

  /** Accetta qualsiasi certificato: l'identità si controlla dopo, con l'impronta. */
  static SSLContext any() {
    try {
      SSLContext c = SSLContext.getInstance("TLSv1.2"); c.init(null, new TrustManager[] { new X509ExtendedTrustManager() {
        public void checkClientTrusted(X509Certificate[] a, String b) { } public void checkServerTrusted(X509Certificate[] a, String b) { }
        public void checkClientTrusted(X509Certificate[] a, String b, Socket s) { } public void checkServerTrusted(X509Certificate[] a, String b, Socket s) { }
        public void checkClientTrusted(X509Certificate[] a, String b, SSLEngine s) { } public void checkServerTrusted(X509Certificate[] a, String b, SSLEngine s) { }
        public X509Certificate[] getAcceptedIssuers() { return new X509Certificate[0]; } } }, new SecureRandom()); return c;
    } catch (GeneralSecurityException x) { throw new IllegalStateException(x); }
  }
  /** `ctx` null = certificato valido e intestato a quel nome, come in un browser. */
  Tls(Way.Duct d, SSLContext ctx, String host, int port, String... versions) throws IOException {
    this.d = d; boolean strict = ctx == null; try { if (strict) ctx = SSLContext.getDefault(); } catch (NoSuchAlgorithmException x) { throw new IOException(x); }
    e = ctx.createSSLEngine(host, port); e.setUseClientMode(true); if (versions.length > 0) e.setEnabledProtocols(versions); if (strict) { SSLParameters p = e.getSSLParameters(); p.setEndpointIdentificationAlgorithm("HTTPS"); e.setSSLParameters(p); }
    net = ByteBuffer.allocate(e.getSession().getPacketBufferSize()); app = ByteBuffer.allocate(e.getSession().getApplicationBufferSize() + 64); wire = ByteBuffer.allocate(e.getSession().getPacketBufferSize() * 2); net.flip(); app.flip();
    e.beginHandshake(); SSLEngineResult.HandshakeStatus s = e.getHandshakeStatus();
    while (s != SSLEngineResult.HandshakeStatus.FINISHED && s != SSLEngineResult.HandshakeStatus.NOT_HANDSHAKING) switch (s) {
      case NEED_TASK: tasks(); s = e.getHandshakeStatus(); break;
      case NEED_WRAP: s = wrap(NONE); break;
      default: SSLEngineResult r = unwrap(); if (r == null || r.getStatus() == SSLEngineResult.Status.CLOSED) throw new EOFException("handshake"); s = r.getHandshakeStatus();
    }
  }
  String print() throws IOException { try { return Ssh.fingerprint(e.getSession().getPeerCertificates()[0].getEncoded()); } catch (GeneralSecurityException x) { throw new IOException(x); } }
  private void tasks() { for (Runnable r; (r = e.getDelegatedTask()) != null; ) r.run(); }
  private synchronized SSLEngineResult.HandshakeStatus wrap(ByteBuffer src) throws IOException { wire.clear(); SSLEngineResult r = e.wrap(src, wire); wire.flip(); if (wire.hasRemaining()) { d.out.write(wire.array(), 0, wire.remaining()); d.out.flush(); } if (r.getStatus() == SSLEngineResult.Status.CLOSED && src.hasRemaining()) throw new IOException("chiuso"); return r.getHandshakeStatus(); }
  /** Un passo di lettura; null = il collegamento è finito. */
  private SSLEngineResult unwrap() throws IOException {
    while (true) {
      app.compact(); SSLEngineResult r; try { r = e.unwrap(net, app); } finally { app.flip(); }
      if (r.getStatus() == SSLEngineResult.Status.BUFFER_OVERFLOW) { ByteBuffer b = ByteBuffer.allocate(app.capacity() * 2); b.put(app); b.flip(); app = b; continue; }
      if (r.getStatus() != SSLEngineResult.Status.BUFFER_UNDERFLOW) return r;
      net.compact(); if (!net.hasRemaining()) { ByteBuffer b = ByteBuffer.allocate(net.capacity() * 2); net.flip(); b.put(net); net = b; } int n = d.in.read(net.array(), net.position(), net.remaining()); if (n > 0) net.position(net.position() + n); net.flip(); if (n < 0) return null;
    }
  }
  final InputStream in = new InputStream() {
    @Override public int read() throws IOException { byte[] b = new byte[1]; return read(b, 0, 1) < 0 ? -1 : b[0] & 255; }
    @Override public int read(byte[] b, int off, int len) throws IOException {
      if (len == 0) return 0;
      while (!app.hasRemaining()) {
        if (end) return -1; SSLEngineResult r = unwrap(); if (r == null || r.getStatus() == SSLEngineResult.Status.CLOSED) { end = true; if (!app.hasRemaining()) return -1; break; }
        if (r.getHandshakeStatus() == SSLEngineResult.HandshakeStatus.NEED_TASK) tasks(); if (e.getHandshakeStatus() == SSLEngineResult.HandshakeStatus.NEED_WRAP) wrap(NONE);
      }
      int n = Math.min(len, app.remaining()); app.get(b, off, n); return n;
    }
  };
  final OutputStream out = new OutputStream() {
    @Override public void write(int b) throws IOException { write(new byte[] { (byte) b }, 0, 1); }
    @Override public void write(byte[] b, int off, int len) throws IOException { ByteBuffer s = ByteBuffer.wrap(b, off, len); while (s.hasRemaining()) wrap(s); }
    /** Saluto finale: chi riceve sa che il file è intero. */
    @Override public void close() throws IOException { e.closeOutbound(); for (int i = 0; i < 4 && !e.isOutboundDone(); i++) wrap(NONE); d.out.flush(); }
  };
  Way.Duct duct() { return new Way.Duct(in, out, d.sock, d::close); }
}
