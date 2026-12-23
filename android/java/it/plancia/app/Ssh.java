package it.plancia.app;

import com.jcraft.jsch.*;
import java.io.*;
import java.net.Socket;
import java.nio.*;
import java.nio.charset.*;
import java.security.MessageDigest;
import java.util.*;

/** Connessione SSH, senza dipendenze da Android: si prova anche su un normale Java. */
public final class Ssh implements Shell {
  public static final class Hop { public String host, user, password, key, passphrase, name; public int port; public boolean legacy; }
  public interface Ui {
    /** Impronta nota per questo server, o null. */
    String known(String label);
    /** Chiede conferma dell'identità. Blocca finché l'utente non risponde. */
    boolean trust(String label, String known, String now);
    /** Domande del server (password, codici). null = annullato. */
    String[] ask(String title, String text, String[] labels, boolean[] secret);
    void data(String text) throws InterruptedException;
    void closed(String why);
    /** Si passa da questa VPN. */
    default void via(String vpn) { }
  }
  static {
    String bc = "com.jcraft.jsch.bc.";
    // Android non ha queste funzioni nella sua libreria: si usano sempre quelle di Bouncy Castle incluse nell'app.
    JSch.setConfig("ssh-ed25519", bc + "SignatureEd25519"); JSch.setConfig("ssh-ed448", bc + "SignatureEd448");
    JSch.setConfig("keypairgen.eddsa", bc + "KeyPairGenEdDSA"); JSch.setConfig("keypairgen_fromprivate.eddsa", bc + "KeyPairGenEdDSA");
    JSch.setConfig("xdh", bc + "XDH"); JSch.setConfig("mlkem768", bc + "MLKEM768"); JSch.setConfig("mlkem1024", bc + "MLKEM1024");
    JSch.setConfig("chacha20-poly1305@openssh.com", bc + "ChaCha20Poly1305");
  }

  private final Ui ui; private final List<Session> sessions = new ArrayList<>();
  private volatile ChannelShell shell; private volatile OutputStream out; private volatile boolean closed, cancelled; private final Way way; private Session last;
  public Ssh(Ui ui, Vpn.Profile vpn) { this.ui = ui; way = new Way(ui, Collections.<Hop>emptyList(), vpn); }

  public static String fingerprint(byte[] key) {
    try { String b = Base64.getEncoder().encodeToString(MessageDigest.getInstance("SHA-256").digest(key)); return "SHA256:" + b.replaceAll("=+$", ""); }
    catch (Exception e) { throw new IllegalStateException(e); }
  }

  /** Blocca fino alla fine della connessione: va chiamata da un thread dedicato. */
  public void run(List<Hop> hops, int cols, int rows, Runnable ready) {
    String why = T.r("Sessione terminata");
    try {
      enter(hops); ChannelShell sh = (ChannelShell) last.openChannel("shell"); shell = sh; sh.setPtyType("xterm-256color", cols, rows, 0, 0);
      InputStream in = sh.getInputStream(); out = sh.getOutputStream(); sh.connect(20000); ready.run();
      CharsetDecoder dec = StandardCharsets.UTF_8.newDecoder().onMalformedInput(CodingErrorAction.REPLACE).onUnmappableCharacter(CodingErrorAction.REPLACE);
      ByteBuffer b = ByteBuffer.allocate(16384); CharBuffer c = CharBuffer.allocate(16384);
      for (int n; (n = in.read(b.array(), b.position(), b.remaining())) >= 0; ) {
        b.position(b.position() + n); b.flip(); dec.decode(b, c, false); b.compact(); c.flip(); if (c.hasRemaining()) ui.data(c.toString()); c.clear();
      }
    } catch (Exception e) { if (!closed) why = explain(e, hops); }
    close(); ui.closed(why);
  }

  private void enter(List<Hop> hops) throws Exception { Session previous = null; for (Hop h : hops) { previous = login(h, previous); if (closed) throw new JSchException("Annullato"); } last = previous; }
  /** Entra in tutti i server della catena senza aprire un terminale. */
  void join(List<Hop> hops) throws IOException { try { enter(hops); } catch (Exception e) { String m = explain(e, hops); close(); throw new Way.Trouble(m); } }
  /** Dopo `join`: collegamento verso host:port visto dall'ultimo server. */
  Way.Duct channel(String host, int port) throws IOException {
    final Through x = new Through(last); try { x.connect(null, host, port, 0); } catch (Exception e) { x.close(); throw new Way.Trouble(last.isConnected() ? T.r("Il server ponte non raggiunge {0}", host + ":" + port) : T.r("Connessione interrotta")); }
    return new Way.Duct(x.in, x.out, null, x::close);
  }
  /** Dopo `join`: canale per i file. */
  ChannelSftp sftp() throws IOException { try { ChannelSftp c = (ChannelSftp) last.openChannel("sftp"); c.connect(20000); return c; } catch (JSchException e) { throw new Way.Trouble(last.isConnected() ? T.r("Il server non offre SFTP") : T.r("Connessione interrotta")); } }
  boolean alive() { Session s = last; return s != null && s.isConnected(); }

  /** Impronta di chi risponde a quell'indirizzo senza VPN. Non si arriva a mandare né utente né password. */
  static String look(String host, int port, boolean legacy) throws Exception {
    final String[] seen = { null }; Way.Duct d = Way.tcp(host, port, 1500); JSch j = new JSch(); j.setHostKeyRepository(new Keys() { public int check(String h, byte[] key) { seen[0] = fingerprint(key); return NOT_INCLUDED; } });
    Session s = j.getSession("plancia", host, port); s.setConfig("StrictHostKeyChecking", "yes"); old(s, legacy); s.setProxy(new Direct(d)); try { s.connect(4000); } catch (JSchException e) { /* si voleva solo la chiave */ } finally { s.disconnect(); d.close(); } return seen[0];
  }
  private abstract static class Keys implements HostKeyRepository {
    public void add(HostKey k, UserInfo u) { }
    public void remove(String a, String t) { }
    public void remove(String a, String t, byte[] k) { }
    public String getKnownHostsRepositoryID() { return "Plancia"; }
    public HostKey[] getHostKey() { return new HostKey[0]; }
    public HostKey[] getHostKey(String a, String t) { return new HostKey[0]; }
  }
  /** Fa usare a JSch un collegamento già aperto. */
  private static class Direct implements Proxy {
    Way.Duct d; Direct(Way.Duct d) { this.d = d; }
    public void connect(SocketFactory f, String host, int port, int timeout) throws Exception { }
    public InputStream getInputStream() { return d.in; }
    public OutputStream getOutputStream() { return d.out; }
    public Socket getSocket() { return d.sock; }
    public void close() { if (d != null) d.close(); }
  }
  /** Di norma niente SHA-1; le cifrature superate solo per gli apparati che lo richiedono. */
  private static void old(Session s, boolean legacy) {
    if (legacy) for (String[] x : new String[][] { { "kex", "diffie-hellman-group-exchange-sha1,diffie-hellman-group14-sha1,diffie-hellman-group1-sha1" }, { "server_host_key", "ssh-rsa" }, { "PubkeyAcceptedAlgorithms", "ssh-rsa" }, { "cipher.s2c", "aes256-cbc,aes192-cbc,aes128-cbc,3des-cbc" }, { "cipher.c2s", "aes256-cbc,aes192-cbc,aes128-cbc,3des-cbc" } }) s.setConfig(x[0], s.getConfig(x[0]) + "," + x[1]);
    else for (String k : new String[] { "mac.s2c", "mac.c2s" }) { StringBuilder m = new StringBuilder(); for (String x : s.getConfig(k).split(",")) if (!x.contains("sha1") && !x.contains("md5")) m.append(m.length() > 0 ? "," : "").append(x); s.setConfig(k, m.toString()); }
  }

  private Session login(final Hop h, Session via) throws Exception {
    final String label = h.host + ":" + h.port; JSch j = new JSch();
    if (h.user == null || h.user.isEmpty()) { String[] a = ui.ask(T.r("Utente per {0}", h.name), null, new String[] { T.r("Utente") }, new boolean[] { false }); if (a == null || a[0].isEmpty()) { cancelled = true; throw new JSchException("Annullato"); } h.user = a[0]; }
    final String target = h.user + "@" + h.host;
    if (h.key != null) {
      byte[] pass = h.passphrase == null ? null : h.passphrase.getBytes(StandardCharsets.UTF_8);
      KeyPair k = KeyPair.load(j, h.key.getBytes(StandardCharsets.UTF_8), null);
      if (k.isEncrypted() && !k.decrypt(pass)) { String[] a = ui.ask(T.r("Passphrase della chiave per {0}", h.name), null, new String[] { "Passphrase" }, new boolean[] { true }); if (a == null) { cancelled = true; throw new JSchException("Annullato"); } pass = a[0].getBytes(StandardCharsets.UTF_8); }
      k.dispose(); j.addIdentity(h.name, h.key.getBytes(StandardCharsets.UTF_8), null, pass);
    }
    j.setHostKeyRepository(new Keys() { public int check(String host, byte[] key) { String now = fingerprint(key), known = ui.known(label); return now.equals(known) || ui.trust(label, known, now) ? OK : NOT_INCLUDED; } });
    Session s = j.getSession(h.user, h.host, h.port); synchronized (this) { sessions.add(s); }
    s.setConfig("StrictHostKeyChecking", "yes"); s.setConfig("PreferredAuthentications", h.key != null ? "publickey,keyboard-interactive,password" : "password,keyboard-interactive"); s.setConfig("MaxAuthTries", "4");
    old(s, h.legacy);
    if (h.password != null) s.setPassword(h.password);
    s.setUserInfo(new Info(h, target)); s.setServerAliveInterval(20000); s.setServerAliveCountMax(4);
    if (via != null) s.setProxy(new Through(via)); else s.setProxy(new Direct(null) { @Override public void connect(SocketFactory f, String host, int port, int timeout) throws Exception { d = way.dial(h.host, h.port, () -> { String k = ui.known(label); return k != null && k.equals(look(h.host, h.port, h.legacy)); }); } });
    s.connect(90000); return s;
  }

  private final class Info implements UserInfo, UIKeyboardInteractive {
    final Hop h; final String target; String typed; boolean savedUsed;
    Info(Hop h, String target) { this.h = h; this.target = target; }
    public String getPassphrase() { return h.passphrase; }
    public String getPassword() { return typed; }
    public boolean promptPassword(String m) { String[] a = cancelled ? null : ui.ask(T.r("Password per {0}", target), null, new String[] { T.r("Password") }, new boolean[] { true }); if (a == null) { cancelled = true; return false; } typed = a[0]; return true; }
    public boolean promptPassphrase(String m) { return false; }
    public boolean promptYesNo(String m) { return false; }
    public void showMessage(String m) { }
    public String[] promptKeyboardInteractive(String d, String name, String text, String[] prompt, boolean[] echo) {
      if (prompt.length == 0) return new String[0];
      if (prompt.length == 1 && h.password != null && !savedUsed && prompt[0].toLowerCase(Locale.ROOT).matches("(?s).*(pass|kennwort).*")) { savedUsed = true; return new String[] { h.password }; }
      boolean[] secret = new boolean[echo.length]; String[] labels = new String[prompt.length];
      for (int i = 0; i < echo.length; i++) { secret[i] = !echo[i]; labels[i] = prompt[i].replaceAll(":\\s*$", ""); }
      String[] a = cancelled ? null : ui.ask(name == null || name.isEmpty() ? T.r("Accesso a {0}", target) : name, text, labels, secret); if (a == null) cancelled = true; return a;
    }
  }
  /** Porta la connessione dentro quella del server ponte, senza aprire porte sul telefono. */
  private static final class Through implements Proxy {
    final Session via; ChannelDirectTCPIP c; InputStream in; OutputStream out;
    Through(Session v) { via = v; }
    public void connect(SocketFactory f, String host, int port, int timeout) throws Exception { c = (ChannelDirectTCPIP) via.openChannel("direct-tcpip"); c.setHost(host); c.setPort(port); in = c.getInputStream(); out = c.getOutputStream(); c.connect(20000); }
    public InputStream getInputStream() { return in; }
    public OutputStream getOutputStream() { return out; }
    public Socket getSocket() { return null; }
    public void close() { if (c != null) c.disconnect(); }
  }

  public void write(String s) { OutputStream o = out; if (o != null && !closed) try { o.write(s.getBytes(StandardCharsets.UTF_8)); o.flush(); } catch (IOException e) { close(); } }
  public void resize(int cols, int rows) { ChannelShell s = shell; if (s != null && cols > 1 && rows > 0) s.setPtySize(cols, rows, 0, 0); }
  public void close() { closed = true; List<Session> l; synchronized (this) { l = new ArrayList<>(sessions); } Collections.reverse(l); ChannelShell sh = shell; if (sh != null) sh.disconnect(); for (Session s : l) s.disconnect(); way.close(); }

  private String explain(Exception e, List<Hop> hops) {
    StringBuilder all = new StringBuilder(); for (Throwable t = e; t != null; t = t.getCause()) { if (t instanceof Way.Trouble) return t.getMessage(); all.append(t.getClass().getSimpleName()).append(' ').append(t.getMessage()).append('\n'); }
    String m = all.toString(), where = hops.get(Math.max(0, Math.min(sessions.size(), hops.size()) - 1)).host;
    if (cancelled || m.contains("Annullato") || m.contains("Auth cancel")) return T.r("Annullato");
    if (m.contains("reject HostKey") || m.contains("UnknownHostKey")) return T.r("Identità di {0} non accettata", where);
    if (m.contains("Algorithm negotiation fail")) return T.r("{0} usa solo cifrature superate. Se è un apparato vecchio, attiva \"Permetti cifrature vecchie\" nella sessione", where);
    if (m.contains("Auth fail") || m.contains("Too many authentication")) return T.r("Accesso rifiutato da {0}: controlla utente, password o chiave", where);
    if (m.contains("Timeout") || m.contains("ETIMEDOUT") || m.contains("EHOSTUNREACH") || m.contains("ENETUNREACH") || m.contains("timed out") || m.contains("unreachable") || m.contains("timeout")) return T.r("{0} non risponde: controlla rete o VPN", where);
    if (m.contains("ConnectException") || m.contains("refused")) return T.r("{0} rifiuta la connessione: servizio spento o porta sbagliata", where);
    return T.r("Connessione interrotta") + (e.getMessage() == null ? "" : ": " + e.getMessage());
  }
}
