package it.plancia.app;

import java.io.*;
import java.net.*;
import java.util.*;

/** Strada verso un server: diretta, dentro una VPN o attraverso server ponte. Vale per più collegamenti (FTP ne apre uno per file). */
public final class Way {
  /** Errore già spiegato per l'utente. */
  public static final class Trouble extends IOException { public Trouble(String m) { super(m); } }
  /** Un collegamento aperto. `sock` manca quando si passa da un server ponte. */
  public static final class Duct {
    final InputStream in; final OutputStream out; final Socket sock; private final Runnable end;
    Duct(InputStream in, OutputStream out, Socket sock, Runnable end) { this.in = in; this.out = out; this.sock = sock; this.end = end; }
    void patience(int ms) { if (sock != null) try { sock.setSoTimeout(ms); } catch (SocketException e) { /* già chiuso */ } }
    void close() { if (sock != null) try { sock.close(); } catch (IOException e) { /* già chiuso */ } if (end != null) end.run(); }
  }
  /** Dice se il server si raggiunge già senza VPN ed è davvero lui. */
  interface Near { boolean sure() throws Exception; }

  final Ssh.Ui ui; private final List<Ssh.Hop> hops; private final Vpn.Profile vpn;
  private Vpn on; private boolean chosen; private volatile boolean closed; private volatile Ssh ssh; private final Set<Duct> open = Collections.synchronizedSet(new HashSet<>());
  public Way(Ssh.Ui ui, List<Ssh.Hop> hops, Vpn.Profile vpn) { this.ui = ui; this.hops = hops; this.vpn = vpn; }

  static Duct tcp(String host, int port, int ms) throws IOException {
    String h = host.replaceAll("^\\[|\\]$", ""); InetAddress[] all; IOException last = null;
    try { all = InetAddress.getAllByName(h); } catch (UnknownHostException e) { throw new Trouble(T.r("Nome non trovato: {0}", host)); }
    for (InetAddress a : all) { Socket s = new Socket(); try { s.setTcpNoDelay(true); s.connect(new InetSocketAddress(a, port), ms); return new Duct(s.getInputStream(), s.getOutputStream(), s, null); } catch (IOException e) { last = e; try { s.close(); } catch (IOException x) { /* mai aperto */ } } }
    if (last instanceof ConnectException && String.valueOf(last.getMessage()).contains("refused")) throw new Trouble(T.r("{0} rifiuta la connessione: servizio spento o porta sbagliata", host + ":" + port));
    throw new Trouble(T.r("{0} non risponde: controlla rete o VPN", host + ":" + port));
  }

  /**
   * Prima si prova senza VPN. Non basta che qualcuno risponda: in un'altra rete lo stesso indirizzo può essere di un estraneo,
   * quindi conta solo un server con l'identità già salvata. Chi non ha un'identità (Telnet, FTP, VNC…) passa dalla VPN.
   */
  private synchronized void choose(Near near) throws IOException {
    if (chosen || vpn == null) return; boolean up = Vpn.up(vpn);
    if (!up && !vpn.always && near != null) { boolean sure = false; try { sure = near.sure(); } catch (Exception e) { /* non raggiungibile: serve la VPN */ } if (sure) { chosen = true; return; } }
    if (closed) throw new Trouble(T.r("Annullato"));
    on = Vpn.acquire(vpn, ui); if (closed) { on.release(); on = null; throw new Trouble(T.r("Annullato")); }
    chosen = true; ui.via(vpn.name);
  }
  Duct dial(String host, int port, Near near) throws IOException {
    Duct d;
    if (!hops.isEmpty()) { synchronized (this) { if (ssh == null) { Ssh s = new Ssh(ui, vpn); ssh = s; s.join(hops); } } d = ssh.channel(host, port); }
    else { choose(near); Vpn v = on; d = v == null ? tcp(host, port, 15000) : v.dial(host, port); }
    open.add(d); if (closed) { close(); throw new Trouble(T.r("Annullato")); } return d;
  }
  void close() {
    closed = true; List<Duct> l; synchronized (open) { l = new ArrayList<>(open); open.clear(); } for (Duct d : l) d.close();
    Ssh s = ssh; if (s != null) s.close(); Vpn v; synchronized (this) { v = on; on = null; } if (v != null) v.release();
  }
  void done(Duct d) { open.remove(d); d.close(); }
}
