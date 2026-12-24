package it.plancia.app;

import java.io.*;
import java.net.*;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.util.*;
import java.util.concurrent.*;

/** VPN dentro l'app, WireGuard e OpenVPN: si accende quando serve e si spegne quando nessuno la usa più. Il resto del telefono non passa di qui. */
public final class Vpn {
  /** Una VPN accesa vale solo per lo stesso profilo con lo stesso utente: due clienti possono avere la stessa configurazione e accessi diversi. */
  public static final class Profile { public String id = "", name = "", conf = "", user = "", password = ""; public boolean wireguard, always, dns; String key() { return wireguard ? conf : String.join("\0", id, conf, user == null ? "" : user, password == null ? "" : password); } }
  /** Il motore (android/vpn/main.go), messo dal sistema tra le librerie dell'app: solo da lì Android permette di avviarlo. */
  public static volatile String program = "";
  /** Il programma ufficiale di OpenVPN, avviato dal motore, e la cartella privata per parlarsi. */
  public static volatile String openvpn = "", dir = "";
  /** Quanto resta accesa dopo l'ultimo uso. */
  public static volatile int linger = 30;
  private static final Map<String, Vpn> LIVE = new HashMap<>();
  /** Una accensione alla volta per profilo; le altre VPN non aspettano chi sta scrivendo una password. */
  private static final Map<String, Turn> TURN = new HashMap<>(); private static final class Turn { int waiting; } private static final Set<Process> ALL = Collections.synchronizedSet(new HashSet<>());
  private static final ScheduledExecutorService LATER = Executors.newSingleThreadScheduledExecutor(r -> { Thread t = new Thread(r, "vpn"); t.setDaemon(true); return t; });

  private final Profile p; private final Process engine; private final OutputStream life; private final String token; private final int port; private final boolean dns; private final String key; private int uses, turn;

  static boolean up(Profile p) { synchronized (LIVE) { Vpn v = LIVE.get(p.key()); return v != null && v.engine.isAlive(); } }
  private static Vpn use(Profile p) { synchronized (LIVE) { Vpn v = LIVE.get(p.key()); if (v == null || !v.engine.isAlive()) return null; v.uses++; v.turn++; return v; } }
  static Vpn acquire(Profile p, Ssh.Ui ui) throws IOException {
    String k = p.key(); Turn t; synchronized (TURN) { t = TURN.computeIfAbsent(k, x -> new Turn()); t.waiting++; }
    try { synchronized (t) { Vpn v = use(p); if (v != null) return v; v = new Vpn(p, ui); synchronized (LIVE) { v.uses = 1; LIVE.put(k, v); } return v; } } finally { synchronized (TURN) { if (--t.waiting == 0) TURN.remove(k); } }
  }
  void release() {
    int now; synchronized (LIVE) { if (--uses > 0) return; now = turn; } LATER.schedule(() -> { synchronized (LIVE) { if (uses > 0 || turn != now) return; LIVE.remove(key, this); } engine.destroy(); }, linger, TimeUnit.SECONDS);
  }
  static void stopAll() { synchronized (LIVE) { LIVE.clear(); } synchronized (ALL) { for (Process x : ALL) x.destroy(); ALL.clear(); } }

  private static Way.Trouble bad(Profile p, String why) { return new Way.Trouble(T.r("VPN {0}: {1}", p.name, why)); }
  private static String b64(String s) { return Base64.getEncoder().encodeToString(s.getBytes(StandardCharsets.UTF_8)); }
  private static String text(String s) { return new String(Base64.getDecoder().decode(s), StandardCharsets.UTF_8); }
  /** Cartelle vuote rimaste se il sistema ha ucciso l'app a VPN accesa. */
  public static void clean() { java.io.File[] l = new java.io.File(dir).listFiles((d, n) -> n.startsWith("ovpn-")); if (l != null) for (java.io.File f : l) f.delete(); }
  /** Indirizzo di un nome, IPv4 se c'è; null se non si trova. */
  private static String address(String name) {
    InetAddress a = null; try { for (InetAddress x : InetAddress.getAllByName(name.replaceAll("^\\[|\\]$", ""))) if (a == null || a instanceof Inet6Address && x instanceof Inet4Address) a = x; } catch (UnknownHostException e) { return null; }
    String n = a.getHostAddress(); int z = n.indexOf('%'); return z > 0 ? n.substring(0, z) : n;
  }
  private static final java.util.regex.Pattern FAR = java.util.regex.Pattern.compile("^\\s*(remote|http-proxy|socks-proxy)\\s+\"?([^\\s\"]+)\"?(.*)$");
  /** Profilo OpenVPN con gli indirizzi al posto dei nomi. Un server introvabile si salta, se ce ne sono altri. */
  private static String resolved(Profile p) throws IOException {
    StringBuilder o = new StringBuilder(); String in = null; int found = 0, lost = 0;
    for (String l : p.conf.split("\n", -1)) {
      String t = l.trim(); if (in != null) { if (t.equals("</" + in + ">")) in = null; } else if (t.startsWith("<") && t.endsWith(">") && !t.contains("connection>")) in = t.substring(1, t.length() - 1);
      java.util.regex.Matcher m = in == null ? FAR.matcher(l) : null;
      if (m != null && m.matches()) { boolean r = m.group(1).equals("remote"); String a = address(m.group(2)); if (a == null && !r) throw bad(p, T.r("nome del server non trovato")); if (r) { if (a == null) { lost++; a = "0.0.0.0"; } else found++; } l = m.group(1) + " " + a + m.group(3); if (r && a.equals("0.0.0.0") && !p.conf.contains("<connection>")) continue; }
      o.append(l).append('\n');
    }
    if (found == 0 && lost > 0) throw bad(p, T.r("nome del server non trovato")); return o.toString();
  }
  /** Risponde alle domande di OpenVPN finché è collegata. Restituisce la riga "porta …". */
  private String login(Ssh.Ui ui, BufferedReader in) throws IOException {
    for (String l; (l = in.readLine()) != null; ) {
      String[] w = l.split(" "); if (w[0].equals("porta")) return l;
      if (w[0].equals("chiedi")) {
        String title = T.r("Accesso alla VPN {0}", p.name), text = null; List<String> f = new ArrayList<>(); List<Boolean> hide = new ArrayList<>();
        if (w[1].equals("chiave")) { title = T.r("VPN {0}: password della chiave", p.name); f.add(T.r("Password")); hide.add(true); }
        else if (w[1].equals("codice")) { text = w.length > 3 ? text(w[3]) : null; f.add(T.r("Risposta")); hide.add(false); }
        else for (char c : w[2].toCharArray()) { f.add(c == 'u' ? T.r("Utente") : c == 'p' ? T.r("Password") : w.length > 3 ? text(w[3]) : T.r("Risposta")); hide.add(c == 'p'); }
        boolean[] h = new boolean[f.size()]; for (int i = 0; i < h.length; i++) h[i] = hide.get(i); String[] a = ui.ask(title, text, f.toArray(new String[0]), h);
        StringBuilder r = new StringBuilder(a == null ? "annulla" : "ecco"); if (a != null) for (String x : a) r.append(" =").append(b64(x == null ? "" : x)); life.write(r.append('\n').toString().getBytes(StandardCharsets.UTF_8)); life.flush(); continue;
      }
      if (!w[0].equals("errore") || w.length < 2) continue; String more = w.length > 2 ? text(w[2]) : "";
      switch (w[1]) {
        case "annullato": throw new Way.Trouble(T.r("Annullato"));
        case "accesso": throw bad(p, T.r("utente o password errati"));
        case "chiave": throw bad(p, T.r("password della chiave errata"));
        case "tempo": throw bad(p, T.r("il server OpenVPN non risponde"));
        case "tap": throw bad(p, T.r("il profilo usa TAP, che sul telefono non funziona"));
        case "profilo": throw bad(p, T.r("OpenVPN rifiuta il profilo") + (more.isEmpty() ? "" : ": " + more));
        case "configurazione": throw bad(p, T.r("configurazione rifiutata"));
        default: throw bad(p, T.r("si è chiusa da sola"));
      }
    }
    throw bad(p, T.r("si è chiusa da sola"));
  }
  private Vpn(Profile p, Ssh.Ui ui) throws IOException {
    this.p = p; key = p.key(); byte[] k = new byte[24]; new SecureRandom().nextBytes(k); StringBuilder t = new StringBuilder(); for (byte b : k) t.append(String.format("%02x", b)); token = t.toString();
    // Il motore non sa risolvere i nomi su Android: gli si dà già l'indirizzo.
    StringBuilder c = new StringBuilder("token=").append(token).append('\n');
    if (!p.wireguard) c.append("kind=openvpn\nprogram=").append(openvpn).append("\ndir=").append(dir).append("\nconfig=").append(b64(resolved(p))).append("\nuser=").append(b64(p.user)).append("\npassword=").append(b64(p.password)).append("\n\n");
    else for (String l : p.conf.split("\n", -1)) {
      if (l.startsWith("endpoint=")) { int i = l.lastIndexOf(':'); String a = address(l.substring(9, i)); if (a == null) throw bad(p, T.r("nome del server non trovato")); l = "endpoint=" + (a.contains(":") ? "[" + a + "]" : a) + l.substring(i); }
      c.append(l).append('\n');
    }
    try { engine = new ProcessBuilder(program).redirectError(new File("/dev/null")).start(); } catch (IOException e) { throw bad(p, T.r("non parte")); } ALL.removeIf(x -> !x.isAlive()); ALL.add(engine);
    // OpenVPN conta il tempo da sé e si ferma mentre l'utente scrive.
    ScheduledFuture<?> guard = p.wireguard ? LATER.schedule(engine::destroy, 10, TimeUnit.SECONDS) : null; String l = null; boolean ok = false; life = engine.getOutputStream();
    try {
      BufferedReader in = new BufferedReader(new InputStreamReader(engine.getInputStream(), StandardCharsets.UTF_8)); life.write(c.append('\n').toString().getBytes(StandardCharsets.UTF_8)); life.flush(); l = p.wireguard ? in.readLine() : login(ui, in);
      if (l == null || !l.startsWith("porta ")) throw bad(p, "errore configurazione".equals(l) ? T.r("configurazione rifiutata") : T.r("non parte")); ok = true;
    } catch (Way.Trouble e) { throw e; } catch (IOException e) { throw bad(p, T.r("non parte")); } finally { if (guard != null) guard.cancel(false); if (!ok) engine.destroy(); }
    String[] w = l.split(" "); port = Integer.parseInt(w[1]); dns = p.wireguard ? p.dns : w.length > 2;
  }

  Way.Duct dial(String host, int to) throws IOException {
    String h = host.replaceAll("^\\[|\\]$", ""); if (!h.matches("[\\w.:%-]+")) throw new Way.Trouble(T.r("Nome non trovato: {0}", host));
    // Senza DNS nel profilo i nomi si risolvono dal telefono.
    if (!dns && !h.contains(":") && !h.matches("[0-9.]+")) try { h = InetAddress.getByName(h).getHostAddress(); } catch (UnknownHostException e) { throw new Way.Trouble(T.r("Nome non trovato: {0}", host)); }
    Socket s = new Socket(); String r = "";
    try {
      s.connect(new InetSocketAddress(InetAddress.getByAddress(new byte[] { 127, 0, 0, 1 }), port), 5000); s.setTcpNoDelay(true); s.setSoTimeout(25000); s.getOutputStream().write((token + " " + h + " " + to + "\n").getBytes(StandardCharsets.UTF_8));
      StringBuilder b = new StringBuilder(); InputStream in = s.getInputStream(); for (int c; (c = in.read()) >= 0 && c != '\n' && b.length() < 20; ) b.append((char) c); r = b.toString(); if (r.equals("ok")) { s.setSoTimeout(0); return new Way.Duct(in, s.getOutputStream(), s, null); }
    } catch (IOException e) { /* spiegato qui sotto */ }
    s.close(); throw r.equals("no rete") ? new Way.Trouble(T.r("{0}:{1} non risponde attraverso la VPN", host, to)) : p.wireguard ? new Way.Trouble(T.r("La VPN non si collega: controlla che il server WireGuard sia raggiungibile e che il profilo sia ancora valido")) : bad(p, T.r("il server OpenVPN non risponde"));
  }
}
