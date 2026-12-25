package it.plancia.app;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.Paths;
import java.util.*;
import java.util.concurrent.*;

/** Parte Java del telefono contro server veri, avviati da test/telefono.cjs. */
public class Telefono {
  static int trusted, asked; static final Map<String, String> known = new ConcurrentHashMap<>(); static volatile String via; static boolean yes = true; static final Deque<String[]> answers = new ConcurrentLinkedDeque<>(); static volatile String title = "";
  static class U implements Ssh.Ui {
    final StringBuffer text = new StringBuffer(); final CompletableFuture<String> end = new CompletableFuture<>();
    public String known(String l) { return known.get(l); }
    public boolean trust(String l, String k, String now) { trusted++; if (yes) known.put(l, now); return yes; }
    public String[] ask(String t, String x, String[] l, boolean[] s) { asked++; title = t + "|" + x + "|" + String.join(",", l); String[] a = answers.poll(); if (a != null) { check(a.length == l.length, title); return a; } return yes ? new String[l.length] : null; }
    public void data(String t) { text.append(t); }
    public void closed(String w) { end.complete(w); }
    public void via(String v) { via = v; }
  }
  static void ok(String m) { System.out.println("  ok  " + m); }
  static void check(boolean b, String m) { if (!b) throw new AssertionError(m); }
  static void until(Callable<Boolean> c, String m) throws Exception { for (int i = 0; i < 700; i++) { if (c.call()) return; Thread.sleep(50); } throw new AssertionError("mai: " + m); }
  interface Try { void go() throws Exception; }
  static String fails(Try t) { try { t.go(); } catch (Exception e) { return String.valueOf(e.getMessage()); } throw new AssertionError("doveva fallire"); }
  static Ssh.Hop hop(String host, int port, String key) { Ssh.Hop h = new Ssh.Hop(); h.host = host; h.port = port; h.name = host; h.user = System.getProperty("user.name"); h.key = key; return h; }
  static final List<Ssh.Hop> NO = Collections.emptyList();
  static String shell(Vpn.Profile v, Ssh.Hop... l) throws Exception {
    U u = new U(); via = null; Ssh s = new Ssh(u, v); new Thread(() -> s.run(Arrays.asList(l), null, 80, 24, () -> { })).start();
    until(() -> u.end.isDone() || u.text.toString().matches("(?s).*[$#>] ?(\\x1b\\[[^m]*[a-zA-Z])*$"), "prompt " + u.text); if (u.end.isDone()) return u.end.get(); s.write("echo x$((6*7))però\r"); until(() -> u.text.toString().contains("x42però"), "eco"); s.close(); return "aperta";
  }
  static byte[] big(int n) { byte[] b = new byte[n]; for (int i = 0; i < n; i++) b[i] = (byte) (i * 7 + (i >> 9)); return b; }
  static String names(List<Files.Entry> l) { List<String> n = new ArrayList<>(); for (Files.Entry e : l) if (!e.name.equals(".") && !e.name.equals("..")) n.add(e.name + (e.dir ? "/" : "")); Collections.sort(n); return n.toString(); }
  /** Le stesse prove per ogni archivio. */
  static void files(Files f, String dir, int size) throws Exception {
    String d = dir.endsWith("/") ? dir : dir + "/", odd = "più & [a] *?.txt", txt = "dal telefono €"; byte[] t = txt.getBytes(StandardCharsets.UTF_8); check(f.home().startsWith("/"), "home"); f.mkdir(d + "nuova cartella"); f.put(d + odd, new ByteArrayInputStream(t), t.length, n -> true); f.put(d + "più altro.txt", new ByteArrayInputStream(t), t.length, n -> true);
    List<Files.Entry> l = f.list(dir); check(names(l).equals("[nuova cartella/, più & [a] *?.txt, più altro.txt]"), names(l)); for (Files.Entry e : l) if (e.name.equals(odd)) { check(e.size == t.length, "misura " + e.size); check(Math.abs(e.mtime - System.currentTimeMillis() / 1000) < 90, "ora " + e.mtime); }
    check(fails(() -> f.put(d + odd, new ByteArrayInputStream(t), t.length, n -> true)).startsWith("Esiste già"), "niente sovrascrittura"); check(fails(() -> f.rename(d + "più altro.txt", d + odd)).startsWith("Esiste già"), "rinomina sopra un altro");
    ByteArrayOutputStream o = new ByteArrayOutputStream(); f.get(d + odd, o, n -> true); check(o.toString("UTF-8").equals(txt), "contenuto"); f.rename(d + odd, d + "nuova cartella/b?.txt"); check(f.stat(d + odd) == null && f.stat(d + "nuova cartella/b?.txt") != null, "spostato");
    byte[] b = big(size); f.put(d + "nuova cartella/grande", new ByteArrayInputStream(b), b.length, n -> true); o.reset(); f.get(d + "nuova cartella/grande", o, n -> true); check(Arrays.equals(o.toByteArray(), b), "file grande " + o.size());
    check(fails(() -> f.get(d + "nuova cartella/grande", new ByteArrayOutputStream(), n -> n < 200000)).equals("Annullato"), "annulla"); check(names(f.list(d + "nuova cartella")).equals("[b?.txt, grande]"), "dopo l'annullamento"); check(fails(() -> f.remove(d + "nuova cartella", true)).equals("La cartella non è vuota"), "cartella piena"); check(fails(() -> f.get(d + "manca", o, n -> true)).length() > 0, "manca");
    f.remove(d + "nuova cartella/b?.txt", false); f.remove(d + "nuova cartella/grande", false); f.remove(d + "nuova cartella", true); check(names(f.list(dir)).equals("[più altro.txt]"), "resta solo l'altro"); f.remove(d + "più altro.txt", false); f.close();
  }
  /** Pannelli e stato del server: comandi fuori dal terminale, nella stessa connessione. */
  static void aside(String key, String T) throws Exception {
    U u = new U(); Ssh s = new Ssh(u, null); check(fails(() -> s.exec("true", 5)).equals("Connessione interrotta"), "prima di collegarsi"); new Thread(() -> s.run(Arrays.asList(hop("127.0.0.1", 22942, key)), null, 80, 24, () -> { })).start(); until(() -> u.text.toString().matches("(?s).*[$#>] ?(\\x1b\\[[^m]*[a-zA-Z])*$"), "prompt");
    Ssh.Out o = s.exec("fai() { cat; echo \"però '$1'\"; echo male >&2; return 3; }\nfai x < /dev/null\n", 20); check(o.code == 3 && o.out.equals("però 'x'\n") && o.err.equals("male\n"), "risposta " + o.code + o.out + o.err);
    o = s.exec("head -c 6000000 /dev/zero | tr '\\0' a\n", 30); check(o.code == 0 && o.out.length() == 4 << 20, "uscita tagliata " + o.out.length()); check(fails(() -> s.exec("sleep 30\n", 5)).startsWith("Il server non ha ancora risposto"), "attesa");
    List<Future<Ssh.Out>> many = new ArrayList<>(); ExecutorService x = Executors.newCachedThreadPool(); for (int i = 0; i < 5; i++) { final int n = i; many.add(x.submit(() -> s.exec("sleep 1; echo n" + n + "\n", 20))); } for (int i = 0; i < 5; i++) check(many.get(i).get().out.equals("n" + i + "\n"), "insieme " + i); x.shutdown();
    StringBuffer t = new StringBuffer(); CompletableFuture<Boolean> end = new CompletableFuture<>(); Ssh.Lines l = new Ssh.Lines() { public void text(String v) { check(v.endsWith("\n"), "riga a metà"); t.append(v); } public void end() { end.complete(true); } };
    Closeable c = s.follow("sh", new String(java.nio.file.Files.readAllBytes(Paths.get("src-tauri/src/mon/linux.sh")), StandardCharsets.UTF_8) + "\nbase < /dev/null\n", l); until(() -> t.toString().split("@@end\n", -1).length > 2, "due letture"); check(t.toString().startsWith("@@info\nhost="), t.toString()); c.close(); check(end.get(5, TimeUnit.SECONDS), "chiusa");
    CompletableFuture<Boolean> done = new CompletableFuture<>(); StringBuffer z = new StringBuffer(); s.follow("printf 'à\\nb\\nresto'", null, new Ssh.Lines() { public void text(String v) { z.append(v); } public void end() { done.complete(true); } }); check(done.get(5, TimeUnit.SECONDS) && z.toString().equals("à\nb\n"), "finita da sola " + z);
    s.write("echo z$((6*7))\r"); until(() -> u.text.toString().contains("z42"), "il terminale va ancora"); CompletableFuture<Boolean> cut = new CompletableFuture<>(); s.follow("sleep 60", null, new Ssh.Lines() { public void text(String v) { } public void end() { cut.complete(true); } }); s.close(); check(cut.get(5, TimeUnit.SECONDS), "chiusa con la scheda"); check(u.end.get(5, TimeUnit.SECONDS) != null, "fine"); ok("comandi fuori dal terminale: esito, errori, attesa massima, letture continue");
    U k = new U(); Ssh in = new Ssh(k, null); new Thread(() -> in.run(Arrays.asList(hop("127.0.0.1", 22942, key)), "sh -c 'echo \"dentro però\"; tty; stty size; read -r a; stty size; echo \"[$a]\"'", 91, 33, () -> { })).start(); until(() -> k.text.toString().contains("33 91"), "misura " + k.text); check(k.text.toString().contains("dentro però") && k.text.toString().contains("/dev/pts/"), "terminale vero " + k.text); in.resize(100, 40); Thread.sleep(200); in.write("ciao\r"); until(() -> k.text.toString().contains("[ciao]"), "risposta " + k.text); check(k.text.toString().contains("40 100"), "misura nuova " + k.text); check(k.end.get(5, TimeUnit.SECONDS).equals("Sessione terminata"), "fine"); ok("terminale che parte da un comando");
    try (java.net.DatagramSocket r = new java.net.DatagramSocket(0)) { r.setSoTimeout(3000); Wake.send("01:02:03:aa:bb:ff", "127.0.0.1", r.getLocalPort()); java.net.DatagramPacket p = new java.net.DatagramPacket(new byte[200], 200); r.receive(p); byte[] b = p.getData(); check(p.getLength() == 102 && b[0] == -1 && b[5] == -1 && b[6] == 1 && b[11] == -1 && b[12] == 1 && b[99] == (byte) 0xaa, "segnale"); ok("accensione dalla rete: pacchetto giusto"); }
  }
  public static void main(String[] a) throws Exception {
    String T = a[0]; Set<String> only = a.length > 1 ? new HashSet<>(Arrays.asList(a[1].split(","))) : null; String key = new String(java.nio.file.Files.readAllBytes(Paths.get(T, "id")), StandardCharsets.UTF_8); Vpn.program = a[2]; Vpn.linger = 1; int code = 0;
    // Android usa Conscrypt per TLS: con CONSCRYPT=jar si prova lo stesso motore.
    try { java.security.Security.insertProviderAt((java.security.Provider) Class.forName("org.conscrypt.OpenSSLProvider").getDeclaredConstructor().newInstance(), 1); System.out.println("  motore TLS: Conscrypt, come su Android"); } catch (ClassNotFoundException e) { System.out.println("  motore TLS: quello di Java"); }
    try {
      if (only == null || only.contains("ssh")) {
        check(shell(null, hop("127.0.0.1", 22942, key)).equals("aperta") && trusted == 1, "ssh"); check(shell(null, hop("127.0.0.1", 22942, key), hop("127.0.0.1", 22944, key)).equals("aperta") && trusted == 2, "ponte"); ok("SSH diretto e attraverso un ponte");
        check(shell(null, hop("127.0.0.1", 1, key)).equals("127.0.0.1:1 rifiuta la connessione: servizio spento o porta sbagliata"), "porta chiusa"); ok("errori spiegati");
        aside(key, T); Files f = new Files.Sftp(new U(), Arrays.asList(hop("127.0.0.1", 22942, key)), null); new File(T, "r-sftp").mkdir(); files(f, T + "/r-sftp", 30 << 20); ok("SFTP: tutte le operazioni, nomi con * e ?");
      }
      if (only == null || only.contains("ovpn")) {
        Vpn.openvpn = System.getenv("OPENVPN"); Vpn.dir = T; known.clear(); String base = new String(java.nio.file.Files.readAllBytes(Paths.get(T, "ov", "tel.ovpn")), StandardCharsets.UTF_8); Callable<Vpn.Profile> make = () -> { Vpn.Profile o = new Vpn.Profile(); o.name = "Cliente"; o.conf = base; return o; };
        Vpn.Profile o = make.call(); answers.add(new String[] { "giu sta\"1" }); String r = shell(o, hop("srv", 2222, key)); check(r.equals("aperta") && "Cliente".equals(via) && title.startsWith("VPN Cliente: password della chiave"), r + title); ok("OpenVPN: password della chiave, SSH dentro la VPN, nome corto risolto dal DNS della VPN");
        int n = asked; r = shell(o, hop("10.9.0.1", 2222, key)); check(r.equals("aperta") && asked == n, "già accesa " + r); until(() -> !Vpn.up(o), "spegnimento"); until(() -> new File(T).list((d, x) -> x.startsWith("ovpn-")).length == 0, "file tolti"); ok("OpenVPN: usata da più collegamenti, poi si spegne e non lascia file");
        answers.add(new String[] { "sbagliata" }); r = shell(o, hop("srv", 2222, key)); check(r.equals("VPN Cliente: password della chiave errata"), r); yes = false; r = shell(o, hop("srv", 2222, key)); yes = true; check(r.equals("Annullato") || r.isEmpty(), "annullo: " + r);
        String open = new String(java.nio.file.Files.readAllBytes(Paths.get(T, "ov", "login.ovpn")), StandardCharsets.UTF_8); Vpn.Profile u = make.call(); u.conf = open; u.user = "bob"; u.password = "se \"gre\\ta"; r = shell(u, hop("10.9.0.1", 2222, key)); check(r.equals("aperta"), r); Vpn.Profile twin = make.call(); twin.id = "altro"; twin.conf = open; twin.user = "bob"; twin.password = "di un altro"; check(Vpn.up(u) && !Vpn.up(twin), "stesso profilo, altro accesso: non è la stessa VPN"); until(() -> !Vpn.up(u), "spegnimento"); u.password = "no"; r = shell(u, hop("10.9.0.1", 2222, key)); check(r.equals("VPN Cliente: utente o password errati"), r); ok("OpenVPN: utente e password salvati, errori chiari");
        Vpn.Profile w = make.call(); w.conf = open + "static-challenge \"Codice dell'app\" 1\n"; answers.add(new String[] { "otp", "x", "123456" }); r = shell(w, hop("10.9.0.1", 2222, key)); check(r.equals("aperta") && title.endsWith("Utente,Password,Codice dell'app"), r + title); Vpn.Profile z = make.call(); z.conf = open + "# due\n"; answers.add(new String[] { "due", "primo" }); answers.add(new String[] { "777" }); r = shell(z, hop("10.9.0.1", 2222, key)); check(r.equals("aperta") && title.contains("Codice arrivato via SMS"), r + title); ok("OpenVPN: codice insieme alla password e codice chiesto dopo");
        Vpn.Profile x = make.call(); x.conf = "client\ndev tun\nremote nome.che.non.esiste.invalid 1194\n"; r = shell(x, hop("10.9.0.1", 2222, key)); check(r.equals("VPN Cliente: nome del server non trovato"), r); x.conf = "client\nboh 3\nremote 127.0.0.1 1\n"; r = shell(x, hop("10.9.0.1", 2222, key)); check(r.startsWith("VPN Cliente: OpenVPN rifiuta il profilo: Unrecognized option"), r); x.conf = "client\ndev tap0\nremote 127.0.0.1 1\n"; r = shell(x, hop("10.9.0.1", 2222, key)); check(r.contains("TAP"), r);
        String evil = "\"/usr/bin/touch " + T + "/bucato\""; x.conf = "up " + evil + "\ntls-verify " + evil + "\n--route-up " + evil + "\n\"ipchange\" " + evil + "\nsetenv PLANCIA_TUN /tmp/x\nplugin /tmp/x.so\nscript-security 3\nmanagement 127.0.0.1 7505\n" + base; answers.add(new String[] { "giu sta\"1" }); r = shell(x, hop("srv", 2222, key)); check(r.equals("aperta") && !new File(T, "bucato").exists(), "programma avviato dal profilo " + r); ok("OpenVPN: profili sbagliati spiegati, nessun programma avviato da un profilo cattivo");
        shell(null, hop("127.0.0.1", 22942, key)); n = asked; r = shell(o, hop("127.0.0.1", 22942, key)); check(r.equals("aperta") && via == null && asked == n, "a casa " + r); ok("OpenVPN: server già raggiungibile, VPN non accesa"); known.clear(); until(() -> !Vpn.up(o), "spegnimento");
        // Il server cade e torna: chi è collegato resta collegato.
        answers.add(new String[] { "giu sta\"1" }); U live = new U(); Ssh s = new Ssh(live, o); new Thread(() -> s.run(Arrays.asList(hop("10.9.0.1", 2222, key)), null, 80, 24, () -> { })).start(); until(() -> live.text.toString().contains("$") || live.end.isDone(), "prompt"); check(!live.end.isDone(), "caduta"); new File(T, "cadi").createNewFile(); until(() -> !new File(T, "cadi").exists(), "server riavviato"); s.write("echo y$((6*7))\r"); until(() -> live.text.toString().contains("y42") || live.end.isDone(), "ripresa"); check(live.text.toString().contains("y42"), "sessione persa: " + (live.end.isDone() ? live.end.get() : "") + live.text); s.close(); ok("OpenVPN: la VPN cade e torna, il terminale resta aperto");
      }
      if (only == null || only.contains("vpn")) {
        Vpn.Profile v = new Vpn.Profile(); v.name = "Ufficio"; v.wireguard = true; v.conf = new String(java.nio.file.Files.readAllBytes(Paths.get(T, "tel.conf")), StandardCharsets.UTF_8);
        known.clear(); trusted = 0; String r = shell(v, hop("10.77.0.1", 2222, key)); check(r.equals("aperta") && "Ufficio".equals(via) && Vpn.up(v), "dentro la VPN: " + r); until(() -> !Vpn.up(v), "spegnimento"); ok("WireGuard: SSH dentro la VPN, poi si spegne da sola");
        shell(null, hop("127.0.0.1", 22942, key)); r = shell(v, hop("127.0.0.1", 22942, key)); check(r.equals("aperta") && via == null && !Vpn.up(v), "a casa " + r + via); ok("server già raggiungibile: VPN non accesa");
        v.always = true; r = shell(v, hop("127.0.0.1", 22942, key)); check(!r.equals("aperta") && "Ufficio".equals(via), "sempre: " + r); v.always = false; until(() -> !Vpn.up(v), "spegnimento"); ok("\"Usa sempre la VPN\" rispettato: " + r);
        known.put("127.0.0.1:22944", "SHA256:quello-di-casa"); trusted = 0; r = shell(v, hop("127.0.0.1", 22944, key)); check(!r.equals("aperta") && "Ufficio".equals(via) && trusted == 0, "estraneo: " + r); until(() -> !Vpn.up(v), "spegnimento"); ok("un altro computer allo stesso indirizzo: si usa la VPN");
        Vpn.Profile bad = new Vpn.Profile(); bad.name = "Rotta"; bad.wireguard = true; bad.conf = new String(java.nio.file.Files.readAllBytes(Paths.get(T, "rotta.conf")), StandardCharsets.UTF_8); r = shell(bad, hop("10.77.0.1", 2222, key)); check(r.startsWith("La VPN non si collega"), r); bad.conf = "address=x\n\nprivate_key=1\n"; r = shell(bad, hop("10.77.0.1", 2222, key)); check(r.equals("VPN Rotta: configurazione rifiutata"), r); ok("VPN sbagliata: messaggi chiari");
        if (a.length > 3) {
          byte[] hello = { 3, 0, 0, 19, 14, (byte) 0xe0, 0, 0, 0, 0, 0, 1, 0, 8, 0, 3, 0, 0, 0 }; Rdp x = new Rdp(new U(), NO, null); x.open("127.0.0.1", 3389, hello, false); x.close(); via = null; x = new Rdp(new U(), NO, v); x.open("127.0.0.1", 3389, hello, false); check(via == null && !Vpn.up(v), "RDP a casa"); x.close();
          known.put("rdp:127.0.0.1:3389", "SHA256:altro"); final Rdp y = new Rdp(new U(), NO, v); r = fails(() -> y.open("127.0.0.1", 3389, hello, false)); check("Ufficio".equals(via), "RDP estraneo " + r); ok("desktop remoto: stessa regola");
        }
        until(() -> !Vpn.up(v), "spegnimento"); U u = new U(); Feed.Raw w = new Feed.Raw(new Way(u, NO, v)); w.open("10.77.0.1", 2222); check(new String(w.next(), StandardCharsets.UTF_8).startsWith("SSH-2.0") && Vpn.up(v), "canale"); w.close(); ok("VNC e simili passano sempre dalla VPN scelta");
      }
      if (only == null || only.contains("telnet")) {
        U u = new U(); Telnet t = new Telnet(new Way(u, NO, null), "bob", "segreta"); new Thread(() -> t.run("127.0.0.1", 22924, 91, 33, () -> { })).start(); until(() -> u.text.toString().matches("(?s).*dentro\\$ ?$"), "accesso automatico " + u.text); t.write("stty size; echo però $TERM\r"); until(() -> u.text.toString().contains("33 91") && u.text.toString().contains("però xterm-256color"), "misura " + u.text);
        t.resize(100, 40); t.write("stty size\r"); until(() -> u.text.toString().contains("40 100"), "misura nuova"); t.write("exit\r"); check(u.end.get(5, TimeUnit.SECONDS).equals("Sessione terminata"), "fine"); ok("Telnet vero: accesso automatico, misura, accenti");
        U z = new U(); Telnet p = new Telnet(new Way(z, NO, null), "", null); new Thread(() -> p.run("127.0.0.1", 22951, 80, 24, () -> { })).start(); Thread.sleep(400); p.write("GET /xè\u007fz HTTP/1.0\r"); p.write("\r"); until(() -> z.text.toString().contains("ciao da /xz"), "porta qualunque " + z.text); ok("Telnet su una porta qualunque: eco e correzione in locale");
      }
      if (only == null || only.contains("ftp")) {
        U u = new U(); asked = 0; files(new Ftp(new Way(u, NO, null), "Ftp", "127.0.0.1", 22921, "bob", "se greta", ""), "/", 30 << 20); check(asked == 1, "avviso in chiaro"); check(fails(() -> new Ftp(new Way(u, NO, null), "Ftp", "127.0.0.1", 22921, "bob", "no", "none")).startsWith("Accesso rifiutato"), "password errata"); yes = false; check(fails(() -> new Ftp(new Way(u, NO, null), "Ftp", "127.0.0.1", 22921, "bob", "se greta", "")).equals("Annullato"), "avviso rifiutato"); yes = true; known.put("ftp:127.0.0.1:22921", "SHA256:prima"); check(fails(() -> new Ftp(new Way(u, NO, null), "Ftp", "127.0.0.1", 22921, "bob", "se greta", "")).contains("prima cifrava"), "cifratura tolta"); known.remove("ftp:127.0.0.1:22921"); ok("FTP: avviso in chiaro, tutte le operazioni");
        files(new Ftp(new Way(u, Arrays.asList(hop("127.0.0.1", 22942, key)), null), "Ftp", "127.0.0.1", 22921, "bob", "se greta", "none"), "/", 5 << 20); ok("FTP attraverso un ponte"); String dir = T + "/r-vs";
        files(new Ftp(new Way(u, NO, null), "Ftps", "127.0.0.1", 22922, "anonymous", "a@", ""), dir, 30 << 20); check(known.containsKey("ftp:127.0.0.1:22922"), "identità"); ok("FTPS con ripresa della sessione TLS"); files(new Ftp(new Way(u, NO, null), "Ftps", "127.0.0.1", 22923, "anonymous", "a@", "implicit"), dir, 5 << 20); ok("FTPS implicito");
        files(new Ftp(new Way(u, Arrays.asList(hop("127.0.0.1", 22942, key)), null), "Ftps", "127.0.0.1", 22922, "anonymous", "a@", ""), dir, 5 << 20); ok("FTPS attraverso un ponte");
      }
      if (only == null || only.contains("s3")) {
        U u = new U(); S3 s = new S3(new Way(u, NO, null), "127.0.0.1", 22930, true, "eu-central-1", "", "chiave", "segreto/+x"); check(names(s.list("/")).equals("[dati/]"), "bucket"); files(s, "/dati", 20 << 20); check(fails(() -> new S3(new Way(u, NO, null), "127.0.0.1", 22930, true, "eu-central-1", "", "chiave", "x")).contains("chiave e segreto"), "segreto errato"); files(new S3(new Way(u, Arrays.asList(hop("127.0.0.1", 22942, key)), null), "127.0.0.1", 22930, true, "eu-central-1", "dati", "chiave", "segreto/+x"), "/dati", 1 << 20); ok("S3: tutte le operazioni, anche attraverso un ponte");
        check(fails(() -> new S3(new Way(u, NO, null), "127.0.0.1", 22931, false, "eu-central-1", "", "chiave", "x")).startsWith("127.0.0.1:22931 non risponde"), "certificato non valido"); ok("S3: certificato non valido rifiutato");
      }
    } catch (Throwable e) { code = 1; System.out.println("FALLITO " + e); e.printStackTrace(System.out); }
    Vpn.stopAll(); System.exit(code);
  }
}
