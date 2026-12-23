package it.plancia.app;

import java.io.*;
import java.net.*;
import java.security.SecureRandom;
import java.util.*;
import org.bouncycastle.tls.*;
import org.bouncycastle.tls.Certificate;
import org.bouncycastle.tls.crypto.*;
import org.bouncycastle.tls.crypto.impl.bc.*;

/**
 * Collegamento a un server RDP: TCP (o dentro un ponte SSH), primo saluto, poi TLS. Senza dipendenze da Android.
 * Il protocollo RDP vero lo parla IronRDP nella pagina: qui passano solo i byte, e nessuna porta si apre sul telefono.
 */
public final class Rdp extends Feed {
  /** I certificati RDP di Windows non dichiarano "digitalSignature": è normale, l'identità si controlla con l'impronta. */
  private static final class Crypto extends BcTlsCrypto {
    Crypto() { super(new SecureRandom()); }
    @Override public TlsCertificate createCertificate(short type, byte[] der) throws IOException {
      return type != CertificateType.X509 ? super.createCertificate(type, der) : new BcTlsCertificate(this, der) { @Override protected boolean supportsKeyUsage(int bits) { return true; } };
    }
  }
  private final Ssh.Ui ui; private final Way way; private volatile Way.Duct duct; private InputStream in; private OutputStream out; private volatile TlsClientProtocol tls;
  public volatile String version = "";
  public byte[] answer; public final List<byte[]> chain = new ArrayList<>();
  public Rdp(Ssh.Ui ui, List<Ssh.Hop> via, Vpn.Profile vpn) { this.ui = ui; way = new Way(ui, via, vpn); }

  /** Al ritorno `answer` è la risposta del server; `chain` è vuota se il server ha rifiutato il tipo di sicurezza. */
  public void open(final String host, final int port, byte[] hello, final boolean legacy) throws Exception {
    try {
      greet(host, port, hello, legacy, () -> { String k = ui.known("rdp:" + host + ":" + port); return k != null && k.equals(look(host, port, legacy)); }); if (answer[11] == 3) return;
      String label = host + ":" + port, now = Ssh.fingerprint(chain.get(0)), known = ui.known("rdp:" + label);
      if (!now.equals(known) && !ui.trust("rdp:" + label, known, now)) throw new Way.Trouble(T.r("Certificato di {0} non accettato", label));
      if (closed) throw new Way.Trouble(T.r("Annullato")); pump(tls.getInputStream());
    } catch (Exception e) { close(); throw e; }
  }
  /** TCP, primo saluto e TLS: alla fine `chain` contiene il certificato del server. */
  private void greet(String host, int port, byte[] hello, boolean legacy, Way.Near near) throws IOException {
    // Prima TLS 1.2 con cifrature moderne: Windows Server 2025 chiude il TLS 1.3 di questa libreria. L'1.3 serve solo a chi accetta quello soltanto.
    IOException first = null;
    for (boolean tls13 : new boolean[] { false, true }) {
      if (closed) throw new Way.Trouble(T.r("Annullato")); duct = near == null ? Way.tcp(host, port, 1500) : way.dial(host, port, near); in = duct.in; out = duct.out; duct.patience(near == null ? 4000 : 20000);
      out.write(hello); out.flush(); answer = tpkt(); if (answer[11] == 3) return;
      if (answer[11] != 2 || (answer[15] | answer[16] | answer[17] | answer[18]) == 0) throw new Way.Trouble(T.r("Il server offre solo la vecchia sicurezza RDP senza TLS: attiva TLS o NLA sul server"));
      try { secure(host, legacy, tls13); first = null; break; } catch (IOException e) { if (closed) throw e; if (first == null) first = e; way.done(duct); chain.clear(); }
    }
    if (first != null) throw first; duct.patience(0); if (chain.isEmpty()) throw new Way.Trouble(T.r("Il server RDP non ha presentato un certificato"));
  }
  /** Impronta di chi risponde a quell'indirizzo senza VPN. */
  private static String look(String host, int port, boolean legacy) throws IOException {
    Rdp r = new Rdp(null, Collections.<Ssh.Hop>emptyList(), null); try { r.greet(host, port, new byte[] { 3, 0, 0, 19, 14, (byte) 0xe0, 0, 0, 0, 0, 0, 1, 0, 8, 0, 3, 0, 0, 0 }, legacy, null); return r.chain.isEmpty() ? null : Ssh.fingerprint(r.chain.get(0)); } finally { r.close(); if (r.duct != null) r.duct.close(); }
  }
  @Override void hangup() { way.close(); }
  @Override OutputStream sink() { return tls.getOutputStream(); }
  private byte[] tpkt() throws IOException {
    DataInputStream d = new DataInputStream(in); byte[] h = new byte[4];
    try { d.readFully(h); if (h[0] != 3) throw new Way.Trouble(T.r("Su questa porta non risponde un server RDP")); int n = (h[2] & 255) << 8 | h[3] & 255; if (n < 11 || n > 1024) throw new Way.Trouble(T.r("Risposta RDP non valida")); byte[] b = new byte[Math.max(n, 19)]; System.arraycopy(h, 0, b, 0, 4); d.readFully(b, 4, n - 4); return n < 19 ? b : Arrays.copyOf(b, n); }
    catch (EOFException e) { throw new Way.Trouble(T.r("Il server RDP ha chiuso la connessione")); } catch (SocketTimeoutException e) { throw new Way.Trouble(T.r("Il server RDP non risponde")); }
  }
  private void secure(final String host, final boolean legacy, final boolean tls13) throws IOException {
    tls = new TlsClientProtocol(in, out);
    try {
      tls.connect(new DefaultTlsClient(new Crypto()) {
        @Override protected ProtocolVersion[] getSupportedVersions() { return (tls13 ? ProtocolVersion.TLSv13 : ProtocolVersion.TLSv12).downTo(legacy ? ProtocolVersion.TLSv10 : ProtocolVersion.TLSv12); }
        @Override protected int[] getSupportedCipherSuites() {
          // Elenco esplicito: quello predefinito non propone AES-256-GCM, che molti Windows Server richiedono.
          int[] base = { CipherSuite.TLS_AES_256_GCM_SHA384, CipherSuite.TLS_AES_128_GCM_SHA256, CipherSuite.TLS_CHACHA20_POLY1305_SHA256,
            CipherSuite.TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384, CipherSuite.TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256, CipherSuite.TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384, CipherSuite.TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256, CipherSuite.TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256,
            CipherSuite.TLS_DHE_RSA_WITH_AES_256_GCM_SHA384, CipherSuite.TLS_DHE_RSA_WITH_AES_128_GCM_SHA256, CipherSuite.TLS_ECDHE_RSA_WITH_AES_256_CBC_SHA384, CipherSuite.TLS_ECDHE_RSA_WITH_AES_128_CBC_SHA256 };
          if (!legacy) return base;
          int[] old = { CipherSuite.TLS_ECDHE_RSA_WITH_AES_256_CBC_SHA, CipherSuite.TLS_ECDHE_RSA_WITH_AES_128_CBC_SHA, CipherSuite.TLS_RSA_WITH_AES_256_GCM_SHA384, CipherSuite.TLS_RSA_WITH_AES_128_GCM_SHA256, CipherSuite.TLS_RSA_WITH_AES_256_CBC_SHA, CipherSuite.TLS_RSA_WITH_AES_128_CBC_SHA };
          int[] all = Arrays.copyOf(base, base.length + old.length); System.arraycopy(old, 0, all, base.length, old.length); return all;
        }
        @Override protected Vector getSNIServerNames() { if (host.indexOf(':') >= 0 || host.matches("[0-9.]+")) return null; Vector<ServerName> v = new Vector<>(); v.add(new ServerName(NameType.host_name, host.getBytes(java.nio.charset.StandardCharsets.US_ASCII))); return v; }
        @Override public TlsAuthentication getAuthentication() { return new TlsAuthentication() {
          public void notifyServerCertificate(TlsServerCertificate c) throws IOException { for (TlsCertificate x : c.getCertificate().getCertificateList()) if (chain.size() < 8) chain.add(x.getEncoded()); }
          public TlsCredentials getClientCredentials(CertificateRequest r) { return null; }
        }; }
        @Override public boolean requiresExtendedMasterSecret() { return false; }
        @Override public void notifyAlertRaised(short level, short code, String m, Throwable t) { if (code != AlertDescription.close_notify) why += " avviso inviato: " + AlertDescription.getText(code) + (m == null ? "" : " " + m) + (t == null ? "" : " " + t); }
        @Override public void notifyAlertReceived(short level, short code) { why += " avviso ricevuto: " + AlertDescription.getText(code); }
        @Override public void notifyServerVersion(ProtocolVersion v) throws IOException { super.notifyServerVersion(v); version = v.toString(); }
      });
    } catch (IOException e) {
      String m = String.valueOf(e.getMessage()); if (!legacy && (e instanceof TlsFatalAlertReceived || e instanceof EOFException || m.contains("protocol_version") || m.contains("handshake_failure") || m.contains("closed"))) throw new Way.Trouble(T.r("Il server non accetta TLS 1.2. Se è un Windows vecchio, attiva \"Permetti cifrature vecchie\" nella sessione"));
      throw new Way.Trouble(T.r("TLS con il server RDP non riuscito: {0}", m));
    }
  }
}
