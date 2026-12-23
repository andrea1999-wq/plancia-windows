package it.plancia.app;

import java.io.*;
import java.nio.ByteBuffer;
import java.nio.charset.*;
import java.util.*;
import javax.net.ssl.SSLContext;

/** FTP e FTPS, con le stesse regole della versione per PC. */
public final class Ftp extends Files {
  private final Way way; private final String host, user, password; private final int port; private final boolean implicit; private SSLContext tls; private String print = ""; private boolean latin, mlst, unix = true;
  private Way.Duct ctl; private InputStream in; private boolean busy; private long used;
  private static final class Reply { int code; String text; }

  /** `mode`: "implicit", "none" o vuoto (TLS se il server lo sa fare, altrimenti si chiede). */
  public Ftp(Way way, String name, String host, int port, String user, String password, String mode) throws IOException {
    this.way = way; this.host = host; this.port = port; this.user = user; this.password = password; implicit = mode.equals("implicit"); tls = mode.equals("none") ? null : Tls.any();
    try {
      // Prima si guarda se il server sa cifrare e chi è, solo dopo gli si manda la password.
      if (tls != null) {
        hello(); String label = host + ":" + port, now = secure();
        // Se l'altra volta cifrava, qualcuno in mezzo potrebbe aver tolto la cifratura per leggere la password.
        if (now == null && way.ui.known("ftp:" + label) != null) throw new Way.Trouble(T.r("{0} prima cifrava la connessione e adesso dice di non saperlo fare: qualcuno potrebbe essersi messo in mezzo. La password non è stata inviata. Se il cambio è voluto, scegli \"Cifratura: Nessuna\" nella sessione.", label));
        if (now == null) { if (way.ui.ask(T.r("Collegarsi a {0} senza cifratura?", name), T.r("Questo server FTP non sa cifrare: password e file viaggiano in chiaro e chi sta sulla stessa rete può leggerli. Se puoi, usa SFTP."), new String[0], new boolean[0]) == null) throw cancelled(); tls = null; }
        else { String k = way.ui.known("ftp:" + label); if (!now.equals(k) && !way.ui.trust("ftp:" + label, k, now)) throw new Way.Trouble(T.r("Certificato di {0} non accettato", label)); print = now; }
        hang();
      }
      dial();
    } catch (IOException e) { way.close(); throw e; }
  }
  private static Way.Trouble odd() { return new Way.Trouble(T.r("Risposta del server FTP non valida")); }
  private static Way.Trouble noFtp() { return new Way.Trouble(T.r("Su questa porta non risponde un server FTP")); }
  private void hang() { Way.Duct c = ctl; ctl = null; if (c != null) way.done(c); }

  /** I server vecchi scrivono i nomi in Latin-1: ci si accorge dal primo nome non UTF-8 e si risponde allo stesso modo. */
  private String decode(byte[] b) { try { return StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(b)).toString(); } catch (CharacterCodingException e) { latin = true; return new String(b, StandardCharsets.ISO_8859_1); } }
  private byte[] line() throws IOException {
    ByteArrayOutputStream o = new ByteArrayOutputStream(); try { for (int c; (c = in.read()) != '\n'; ) { if (c < 0) throw lost(); if (o.size() > 65536) throw noFtp(); o.write(c); } } catch (java.net.SocketTimeoutException e) { throw new Way.Trouble(T.r("Il server FTP non risponde")); }
    byte[] b = o.toByteArray(); int n = b.length; while (n > 0 && b[n - 1] == '\r') n--; return Arrays.copyOf(b, n);
  }
  private static int code(byte[] l) { if (l.length < 3) return -1; int n = 0; for (int i = 0; i < 3; i++) { if (l[i] < '0' || l[i] > '9') return -1; n = n * 10 + l[i] - '0'; } return n >= 100 && n < 600 ? n : -1; }
  private Reply reply() throws IOException {
    byte[] f = line(); Reply r = new Reply(); r.code = code(f); if (r.code < 0) throw noFtp(); StringBuilder t = new StringBuilder(decode(f.length > 4 ? Arrays.copyOfRange(f, 4, f.length) : new byte[0]));
    if (f.length > 3 && f[3] == '-') for (int i = 0; ; i++) { if (i > 100000 || t.length() > 8 << 20) throw noFtp(); byte[] l = line(); boolean end = code(l) == r.code && l.length > 3 && l[3] == ' '; t.append('\n').append(decode(end ? Arrays.copyOfRange(l, 4, l.length) : l)); if (end) break; }
    if (r.code >= 200) busy = false; r.text = t.toString(); return r;
  }
  private static Way.Trouble why(Reply r) { String l = r.text.split("\n")[0]; return r.code == 530 ? new Way.Trouble(T.r("Accesso rifiutato: controlla utente e password")) : new Way.Trouble(T.r("Il server FTP risponde: {0}", l.substring(0, Math.min(300, l.length())))); }
  private static Reply ok(Reply r) throws IOException { if (r.code >= 400) throw why(r); return r; }
  private Reply cmd(String c) throws IOException {
    // Un a capo nel nome di un file diventerebbe un secondo comando.
    if (c.indexOf('\r') >= 0 || c.indexOf('\n') >= 0 || c.indexOf(0) >= 0) throw new Way.Trouble(T.r("Nome non valido")); boolean l = latin; for (int i = 0; i < c.length(); i++) if (c.charAt(i) > 255) l = false;
    busy = true; ctl.out.write((c + "\r\n").getBytes(l ? StandardCharsets.ISO_8859_1 : StandardCharsets.UTF_8)); ctl.out.flush(); return reply();
  }
  private Way.Trouble noTls(IOException e) { return new Way.Trouble(T.r("TLS con il server FTP non riuscito: {0}", String.valueOf(e.getMessage()))); }
  // Per i dati si riusa la sessione TLS dei comandi (stesso nome e porta): molti server lo pretendono.
  private Tls wrap(Way.Duct d) throws IOException { try { return new Tls(d, tls, host, port, "TLSv1.2"); } catch (Way.Trouble e) { throw e; } catch (IOException e) { throw noTls(e); } }
  private void hello() throws IOException {
    // Memoria delle sessioni nuova a ogni collegamento: Android riproporrebbe quella più vecchia, che qui non vale più.
    if (tls != null) tls = Tls.any();
    Way.Duct d = way.dial(host, port, null); d.patience(90000); if (implicit) { Tls t = wrap(d); if (!print.isEmpty() && !print.equals(t.print())) throw changed(); print = t.print(); d = t.duct(); }
    ctl = d; in = new BufferedInputStream(d.in); busy = true; Reply r; do r = reply(); while (r.code == 120); ok(r);
  }
  private static Way.Trouble changed() { return new Way.Trouble(T.r("L'identità del server è cambiata durante la sessione: ricollegati")); }
  /** Accende TLS e restituisce l'impronta del server; null = il server non lo sa fare. */
  private String secure() throws IOException {
    if (implicit) return print; if (cmd("AUTH TLS").code != 234) return null; if (in.available() > 0 && ctl.sock != null && ctl.in.available() < in.available()) throw odd();
    Tls t = wrap(ctl); ctl = t.duct(); in = new BufferedInputStream(ctl.in); return t.print();
  }
  private void dial() throws IOException {
    hello(); if (tls != null && !implicit && !print.equals(secure())) throw changed();
    Reply r = cmd("USER " + user); if (r.code == 331 || r.code == 332) r = cmd("PASS " + password); ok(r); if (tls != null) { cmd("PBSZ 0"); ok(cmd("PROT P")); }
    String f = cmd("FEAT").text.toUpperCase(Locale.ROOT); mlst = f.contains("MLST"); if (f.contains("UTF8")) cmd("OPTS UTF8 ON"); if (!mlst) unix = !cmd("SYST").text.toUpperCase(Locale.ROOT).contains("WINDOWS"); ok(cmd("TYPE I")); used = System.currentTimeMillis();
  }
  private interface Act<R> { R go() throws IOException; }
  /** Riapre il collegamento se il server nel frattempo l'ha chiuso, o se un trasferimento è rimasto a metà. */
  private <R> R with(Act<R> a) throws IOException {
    if (ctl != null && !busy && System.currentTimeMillis() - used > 15000) try { cmd("NOOP"); } catch (IOException e) { hang(); } if (ctl == null || busy) { hang(); dial(); }
    try { return a.go(); } catch (Way.Trouble e) { throw e; } catch (IOException e) { hang(); throw lost(); } finally { used = System.currentTimeMillis(); if (busy) hang(); }
  }
  /** Canale dei dati, sempre verso lo stesso server: l'indirizzo che dichiara non conta (dietro un NAT è sbagliato). */
  private Way.Duct data(String c) throws IOException {
    Reply r = cmd("EPSV"); int p = 0; try { if (r.code == 229) { String[] w = r.text.split("\\|"); p = Integer.parseInt(w[w.length - 2]); } else { String t = ok(cmd("PASV")).text; int i = t.lastIndexOf('('); String[] n = t.substring(i + 1).replaceAll("^\\D+", "").split("\\D+"); p = Integer.parseInt(n[4]) * 256 + Integer.parseInt(n[5]); } } catch (RuntimeException e) { throw odd(); } if (p < 1 || p > 65535) throw odd();
    Way.Duct d = way.dial(host, p, null); d.patience(90000); boolean fine = false;
    try { r = cmd(c); if (r.code == 550 && c.startsWith("RETR") && r.text.toLowerCase(Locale.ROOT).contains("no such")) throw missing(); ok(r); if (tls != null) { Tls t = wrap(d); if (!print.equals(t.print())) throw changed(); d = t.duct(); } fine = true; return d; } finally { if (!fine) way.done(d); }
  }
  private void read(String c, OutputStream to, Progress p) throws IOException { Way.Duct d = data(c); try { copy(d.in, to, p); } finally { way.done(d); } if (busy) ok(reply()); }
  private List<Entry> rows(String dir) throws IOException {
    ByteArrayOutputStream b = new ByteArrayOutputStream(); Progress all = n -> n < 64 << 20; List<Entry> l = new ArrayList<>();
    if (mlst) { read("MLSD " + dir, b, all); for (String x : decode(b.toByteArray()).split("\r?\n")) { Entry e = mlsx(x); if (e != null) l.add(e); } return l; }
    ok(cmd("CWD " + dir)); Way.Trouble no = null; try { read(unix ? "LIST -a" : "LIST", b, all); } catch (Way.Trouble e) { if (busy || !unix) throw e; no = e; } if (unix && (no != null || b.size() == 0)) { b.reset(); read("LIST", b, all); }
    long now = System.currentTimeMillis() / 1000; for (String x : decode(b.toByteArray()).split("\r?\n")) { Entry e = listing(x, now); if (e != null) l.add(e); } return l;
  }
  private Entry look(String f) throws IOException {
    if (f.replace("/", "").isEmpty()) { Entry e = new Entry(); e.name = "/"; e.dir = true; return e; }
    if (mlst) { Reply r = cmd("MLST " + f); if (r.code == 550) return null; for (String x : ok(r).text.split("\n")) { Entry e = mlsx(x.replaceAll("^\\s+", "")); if (e != null) { e.name = base(f); return e; } } return null; }
    try { for (Entry e : rows(up(f))) if (e.name.equals(base(f))) return e; } catch (Way.Trouble e) { if (busy) throw e; } return null;
  }
  public String home() throws IOException { return with(() -> { String t = ok(cmd("PWD")).text; int a = t.indexOf('"'), b = t.lastIndexOf('"'); String p = a >= 0 && b > a ? t.substring(a + 1, b).replace("\"\"", "\"") : "/"; return p.startsWith("/") ? p : "/"; }); }
  public List<Entry> list(String dir) throws IOException { return with(() -> rows(dir)); }
  public Entry stat(String f) throws IOException { return with(() -> look(f)); }
  public void get(String f, OutputStream to, Progress p) throws IOException { with(() -> { read("RETR " + f, to, p); return null; }); }
  void send(String f, InputStream from, long size, Progress p) throws IOException { with(() -> { Way.Duct d = data("STOR " + f); try { copy(from, d.out, p); d.out.close(); } finally { way.done(d); } ok(reply()); return null; }); }
  public void mkdir(String d) throws IOException { with(() -> ok(cmd("MKD " + d))); }
  void move(String a, String b) throws IOException { with(() -> { ok(cmd("RNFR " + a)); return ok(cmd("RNTO " + b)); }); }
  public void remove(String f, boolean dir) throws IOException { with(() -> { if (!dir) return ok(cmd("DELE " + f)); Reply r = cmd("RMD " + f); if (r.code == 550) { List<Entry> l = Collections.emptyList(); try { l = rows(f); } catch (Way.Trouble e) { /* vale la prima risposta */ } for (Entry e : l) if (!e.name.equals(".") && !e.name.equals("..")) throw notEmpty(); } return ok(r); }); }
  public void close() { way.close(); }

  static long epoch(int y, int mo, int d, int h, int mi, int s) { Calendar c = new GregorianCalendar(TimeZone.getTimeZone("UTC")); c.clear(); c.set(y, mo - 1, d, h, mi, s); return c.getTimeInMillis() / 1000; }
  /** "20260131235959.123" → secondi. */
  private static long stamp(String t) { if (!t.matches("\\d{14}.*")) return 0; int[] n = new int[6]; int at = 0; for (int i = 0; i < 6; i++) { int w = i == 0 ? 4 : 2; n[i] = Integer.parseInt(t.substring(at, at + w)); at += w; } return epoch(n[0], n[1], n[2], n[3], n[4], n[5]); }
  private static long num(String t) { try { return Long.parseLong(t); } catch (NumberFormatException e) { return 0; } }
  /** Riga di MLSD/MLST: "type=file;size=5;modify=...; nome". */
  static Entry mlsx(String l) {
    int i = l.indexOf(' '); if (i < 0 || l.lastIndexOf('=', i) < 0) return null; Entry e = new Entry(); e.name = l.substring(i + 1);
    for (String f : l.substring(0, i).split(";")) { int k = f.indexOf('='); if (k < 0) continue; String v = f.substring(k + 1); switch (f.substring(0, k).toLowerCase(Locale.ROOT)) {
      case "type": v = v.toLowerCase(Locale.ROOT); if (v.equals("cdir") || v.equals("pdir")) { e.name = "."; e.dir = true; return e; } e.dir = v.equals("dir"); e.link = v.contains("link"); break;
      case "size": e.size = num(v); break; case "modify": e.mtime = stamp(v); break; default: } }
    return e;
  }
  private static final List<String> MONTHS = Arrays.asList("jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec");
  static int month(String m) { return MONTHS.indexOf(m.toLowerCase(Locale.ROOT)) + 1; }
  private static final java.util.regex.Pattern DOS = java.util.regex.Pattern.compile("(\\d+)-(\\d+)-(\\d+)\\s+(\\d+):(\\d+)\\s*([AaPp][Mm])?\\s+(<DIR>|\\d+)\\s+(.+)"), NIX = java.util.regex.Pattern.compile("([dlbcps-])[-a-zA-Z]{9}\\S*\\s+\\S+\\s+\\S+\\s+\\S+\\s+(?:\\d+,\\s*)?(\\d+)\\s+([A-Za-z]{3})\\s+(\\d{1,2})\\s+(?:(\\d{1,2}):(\\d{2})|(\\d{4})) (.+)");
  /** Riga di LIST, come "ls -l" oppure come "dir" di Windows. */
  static Entry listing(String l, long now) {
    Entry e = new Entry(); java.util.regex.Matcher m = DOS.matcher(l);
    if (m.matches()) { int y = Integer.parseInt(m.group(3)), h = Integer.parseInt(m.group(4)); if (y < 70) y += 2000; else if (y < 100) y += 1900; String z = String.valueOf(m.group(6)).toUpperCase(Locale.ROOT); if (z.equals("PM") && h < 12) h += 12; if (z.equals("AM") && h == 12) h = 0; e.dir = m.group(7).equals("<DIR>"); e.size = num(m.group(7)); e.name = m.group(8); e.mtime = epoch(y, Integer.parseInt(m.group(1)), Integer.parseInt(m.group(2)), h, Integer.parseInt(m.group(5)), 0); return e; }
    m = NIX.matcher(l); if (!m.matches() || month(m.group(3)) == 0) return null; e.dir = m.group(1).equals("d"); e.link = m.group(1).equals("l"); e.size = num(m.group(2)); e.name = m.group(8); if (e.link) e.name = e.name.split(" -> ")[0]; int mo = month(m.group(3)), d = Integer.parseInt(m.group(4));
    if (m.group(7) != null) e.mtime = epoch(Integer.parseInt(m.group(7)), mo, d, 0, 0, 0); else { int y = 1970 + (int) (now / 31556952), h = Integer.parseInt(m.group(5)), mi = Integer.parseInt(m.group(6)); if (epoch(y, mo, d, h, mi, 0) > now + 86400) y--; e.mtime = epoch(y, mo, d, h, mi, 0); } return e;
  }
}
