package it.plancia.app;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.security.*;
import java.text.SimpleDateFormat;
import java.util.*;
import java.util.regex.*;
import javax.crypto.Mac;
import javax.crypto.spec.SecretKeySpec;

/** Archivi S3 (AWS, MinIO, Wasabi, R2…). La radice elenca i bucket; firma AWS versione 4 fatta qui. */
public final class S3 extends Files {
  private static final String OPEN = "UNSIGNED-PAYLOAD"; private static final long BIG = 5L << 30;
  private final Way way; private final String name, host, region, key, secret, bucket; private final int port; private final boolean plain;
  public S3(Way way, String host, int port, boolean plain, String region, String bucket, String key, String secret) throws IOException {
    this.way = way; name = host; this.port = port; this.plain = plain; this.host = port == (plain ? 80 : 443) ? host : host + ":" + port; this.bucket = bucket.replaceAll("^/+|/+$", ""); this.key = key; this.secret = secret;
    Matcher m = Pattern.compile("s3\\.(.+)\\.amazonaws\\.com").matcher(host); this.region = !region.isEmpty() ? region : m.matches() ? m.group(1) : "us-east-1"; try { list(home()); } catch (IOException e) { way.close(); throw e; }
  }
  private static String hex(byte[] b) { StringBuilder o = new StringBuilder(); for (byte x : b) o.append(String.format("%02x", x)); return o.toString(); }
  private static String sha(byte[] b) { try { return hex(MessageDigest.getInstance("SHA-256").digest(b)); } catch (GeneralSecurityException e) { throw new IllegalStateException(e); } }
  private static byte[] mac(byte[] k, String t) { try { Mac m = Mac.getInstance("HmacSHA256"); m.init(new SecretKeySpec(k, "HmacSHA256")); return m.doFinal(t.getBytes(StandardCharsets.UTF_8)); } catch (GeneralSecurityException e) { throw new IllegalStateException(e); } }
  static String enc(String t, boolean slash) { StringBuilder o = new StringBuilder(); for (byte x : t.getBytes(StandardCharsets.UTF_8)) { char c = (char) (x & 255); if (c < 128 && (Character.isLetterOrDigit(c) || "-_.~".indexOf(c) >= 0 || slash && c == '/')) o.append(c); else o.append(String.format("%%%02X", (int) c)); } return o.toString(); }

  private final class Answer implements Closeable {
    int code; final Map<String, String> head = new HashMap<>(); InputStream body; Way.Duct d;
    String text() throws IOException { ByteArrayOutputStream o = new ByteArrayOutputStream(); copy(body, o, n -> n < 64 << 20); return new String(o.toByteArray(), StandardCharsets.UTF_8); }
    public void close() { way.done(d); }
  }
  private static String line(InputStream in) throws IOException { StringBuilder o = new StringBuilder(); for (int c; (c = in.read()) != '\n'; ) { if (c < 0) throw lost(); if (o.length() > 65536) throw lost(); if (c != '\r') o.append((char) c); } return o.toString(); }
  /** Corpo della risposta: lunghezza dichiarata, a pezzi, o fino alla chiusura. Se finisce prima è un errore, non un file corto. */
  private static InputStream body(final InputStream in, final long size, final boolean parts) {
    return new InputStream() {
      long left = parts ? 0 : size; boolean first = true, end = !parts && size == 0;
      @Override public int read() throws IOException { byte[] b = new byte[1]; return read(b, 0, 1) < 0 ? -1 : b[0] & 255; }
      @Override public int read(byte[] b, int off, int len) throws IOException {
        if (end) return -1; if (parts && left == 0) { if (!first) line(in); first = false; try { left = Long.parseLong(line(in).split(";")[0].trim(), 16); } catch (NumberFormatException e) { throw lost(); } if (left == 0) { end = true; return -1; } }
        int n = in.read(b, off, left < 0 ? len : (int) Math.min(len, left)); if (n < 0) { if (left > 0) throw lost(); end = true; return -1; } if (left > 0) { left -= n; if (left == 0 && !parts) end = true; } return n;
      }
    };
  }
  private Answer ask(String method, String path, String[][] query, String[][] more, InputStream from, long size, String hash, Progress p) throws IOException {
    TreeMap<String, String> q = new TreeMap<>(), h = new TreeMap<>(); for (String[] x : query) q.put(enc(x[0], false), enc(x[1], false)); StringBuilder qs = new StringBuilder(); for (Map.Entry<String, String> x : q.entrySet()) qs.append(qs.length() > 0 ? "&" : "").append(x.getKey()).append('=').append(x.getValue());
    SimpleDateFormat f = new SimpleDateFormat("yyyyMMdd'T'HHmmss'Z'", Locale.ROOT); f.setTimeZone(TimeZone.getTimeZone("UTC")); String when = f.format(new Date()), day = when.substring(0, 8), url = enc(path, true);
    for (String[] x : more) h.put(x[0], x[1]); h.put("host", host); h.put("x-amz-content-sha256", hash); h.put("x-amz-date", when); StringBuilder lines = new StringBuilder(), names = new StringBuilder(), req = new StringBuilder(method + " " + url + (qs.length() > 0 ? "?" + qs : "") + " HTTP/1.1\r\n");
    for (Map.Entry<String, String> x : h.entrySet()) { if (x.getValue().indexOf('\n') >= 0 || x.getValue().indexOf('\r') >= 0) throw new Way.Trouble(T.r("Nome non valido")); lines.append(x.getKey()).append(':').append(x.getValue().trim()).append('\n'); names.append(names.length() > 0 ? ";" : "").append(x.getKey()); req.append(x.getKey()).append(": ").append(x.getValue()).append("\r\n"); }
    String scope = day + "/" + region + "/s3/aws4_request", text = "AWS4-HMAC-SHA256\n" + when + "\n" + scope + "\n" + sha((method + "\n" + url + "\n" + qs + "\n" + lines + "\n" + names + "\n" + hash).getBytes(StandardCharsets.UTF_8));
    byte[] k = mac(mac(mac(mac(("AWS4" + secret).getBytes(StandardCharsets.UTF_8), day), region), "s3"), "aws4_request");
    req.append("authorization: AWS4-HMAC-SHA256 Credential=").append(key).append('/').append(scope).append(",SignedHeaders=").append(names).append(",Signature=").append(hex(mac(k, text))).append("\r\nconnection: close\r\n"); if (from != null) req.append("content-length: ").append(size).append("\r\n"); req.append("\r\n");
    Answer a = new Answer(); a.d = way.dial(name, port, null); a.d.patience(90000); boolean fine = false;
    try {
      InputStream in = a.d.in; OutputStream out = a.d.out; if (!plain) try { Tls t = new Tls(a.d, null, name, port); in = t.in; out = t.out; } catch (IOException e) { throw new Way.Trouble(T.r("{0} non risponde: {1}", host, String.valueOf(e.getMessage()))); }
      in = new BufferedInputStream(in); out.write(req.toString().getBytes(StandardCharsets.UTF_8)); out.flush();
      // Se il server rifiuta mentre si carica chiude subito: conta la sua risposta, non l'errore di scrittura.
      if (from != null) try { long n = copy(from, out, p); if (n != size) throw new Way.Trouble(T.r("Il file è più corto del previsto: caricamento annullato")); } catch (Way.Trouble e) { throw e; } catch (IOException e) { /* vedi la risposta */ }
      String l; try { do { l = line(in); a.code = Integer.parseInt(l.split(" ")[1]); a.head.clear(); while (!(l = line(in)).isEmpty()) { int i = l.indexOf(':'); if (i > 0) a.head.put(l.substring(0, i).toLowerCase(Locale.ROOT), l.substring(i + 1).trim()); } } while (a.code == 100); } catch (RuntimeException e) { throw new Way.Trouble(T.r("Su questa porta non risponde un server S3")); }
      String z = a.head.get("content-length"); a.body = body(in, method.equals("HEAD") || a.code == 204 ? 0 : z == null ? -1 : Long.parseLong(z), String.valueOf(a.head.get("transfer-encoding")).toLowerCase(Locale.ROOT).contains("chunked")); if (a.code < 300) { fine = true; return a; }
      String g = a.head.get("x-amz-bucket-region"); if (g != null && !g.equals(region)) throw new Way.Trouble(T.r("Il bucket sta nella regione {0}: scrivila nella sessione", g)); String t = a.text(), what = tag(t, "Code"), m = tag(t, "Message");
      throw a.code == 404 ? missing() : what.equals("InvalidAccessKeyId") || what.equals("SignatureDoesNotMatch") ? new Way.Trouble(T.r("Accesso rifiutato: controlla chiave e segreto")) : a.code == 403 ? new Way.Trouble(T.r("Permesso negato")) : new Way.Trouble(T.r("Il server S3 risponde: {0}", m.isEmpty() ? a.code + " " + what : m.substring(0, Math.min(300, m.length()))));
    } catch (Way.Trouble e) { throw e; } catch (IOException e) { throw lost(); } finally { if (!fine) a.close(); }
  }
  private String text(String method, String path, String[][] q, String[][] more, String body) throws IOException { byte[] b = body == null ? new byte[0] : body.getBytes(StandardCharsets.UTF_8); try (Answer a = ask(method, path, q, more, body == null ? null : new ByteArrayInputStream(b), b.length, sha(b), n -> true)) { return a.text(); } }
  // Le risposte sono XML semplice, senza attributi che servano.
  private static List<String> tags(String x, String t) { List<String> o = new ArrayList<>(); String a = "<" + t + ">", b = "</" + t + ">"; for (int i = 0; (i = x.indexOf(a, i)) >= 0; ) { i += a.length(); int j = x.indexOf(b, i); if (j < 0) break; o.add(x.substring(i, j)); i = j; } return o; }
  private static final Pattern ENT = Pattern.compile("&(amp|lt|gt|quot|apos|#x[0-9a-fA-F]{1,6}|#\\d{1,7});");
  private static String tag(String x, String t) {
    List<String> l = tags(x, t); if (l.isEmpty()) return ""; Matcher m = ENT.matcher(l.get(0)); StringBuffer o = new StringBuffer();
    while (m.find()) { String e = m.group(1), c = e.equals("amp") ? "&" : e.equals("lt") ? "<" : e.equals("gt") ? ">" : e.equals("quot") ? "\"" : e.equals("apos") ? "'" : null; if (c == null) { int n = e.startsWith("#x") ? Integer.parseInt(e.substring(2), 16) : Integer.parseInt(e.substring(1)); c = Character.isValidCodePoint(n) ? new String(Character.toChars(n)) : ""; } m.appendReplacement(o, Matcher.quoteReplacement(c)); } m.appendTail(o); return o.toString();
  }
  private static long iso(String t) { String[] n = t.split("\\D+"); try { return n.length < 6 ? 0 : Ftp.epoch(Integer.parseInt(n[0]), Integer.parseInt(n[1]), Integer.parseInt(n[2]), Integer.parseInt(n[3]), Integer.parseInt(n[4]), Integer.parseInt(n[5])); } catch (NumberFormatException e) { return 0; } }
  private static Entry entry(String name, boolean dir, String size, long mtime) { Entry e = new Entry(); e.name = name; e.dir = dir; e.mtime = mtime; try { e.size = Long.parseLong(size); } catch (NumberFormatException x) { /* cartella */ } return e; }
  private static String[] split(String p) throws IOException { p = p.replaceAll("^/+", ""); for (String x : p.split("/")) if (x.equals(".") || x.equals("..")) throw new Way.Trouble(T.r("Nome non valido")); int i = p.indexOf('/'); return i < 0 ? new String[] { p, "" } : new String[] { p.substring(0, i), p.substring(i + 1).replaceAll("/+$", "") }; }
  private static final String[][] NO = {};

  private List<Entry> page(String b, String prefix, int max) throws IOException {
    List<Entry> out = new ArrayList<>(); String next = "";
    while (true) {
      List<String[]> q = new ArrayList<>(Arrays.asList(new String[] { "list-type", "2" }, new String[] { "delimiter", "/" }, new String[] { "prefix", prefix }, new String[] { "max-keys", String.valueOf(Math.min(max, 1000)) })); if (!next.isEmpty()) q.add(new String[] { "continuation-token", next }); String x = text("GET", "/" + b, q.toArray(NO), NO, null);
      for (String c : tags(x, "Contents")) { String k = tag(c, "Key"); if (k.startsWith(prefix) && k.length() > prefix.length()) out.add(entry(k.substring(prefix.length()), false, tag(c, "Size"), iso(tag(c, "LastModified")))); }
      for (String c : tags(x, "CommonPrefixes")) { String k = tag(c, "Prefix"); if (k.startsWith(prefix)) { k = k.substring(prefix.length()).replaceAll("/+$", ""); if (!k.isEmpty()) out.add(entry(k, true, "", 0)); } }
      next = tag(x, "NextContinuationToken"); if (!tag(x, "IsTruncated").equals("true") || next.isEmpty() || out.size() >= max) return out;
    }
  }
  public String home() { return "/" + bucket; }
  public List<Entry> list(String dir) throws IOException {
    String[] p = split(dir); if (!p[0].isEmpty()) return page(p[0], p[1].isEmpty() ? "" : p[1] + "/", Integer.MAX_VALUE);
    List<Entry> l = new ArrayList<>(); for (String b : tags(text("GET", "/", NO, NO, null), "Bucket")) l.add(entry(tag(b, "Name"), true, "", iso(tag(b, "CreationDate")))); return l;
  }
  public Entry stat(String f) throws IOException {
    String[] p = split(f); if (p[1].isEmpty()) { if (p[0].isEmpty()) return entry("/", true, "", 0); try { page(p[0], "", 1); return entry(p[0], true, "", 0); } catch (Way.Trouble e) { if (e.getMessage().equals(missing().getMessage())) return null; throw e; } }
    try (Answer a = ask("HEAD", "/" + p[0] + "/" + p[1], NO, NO, null, 0, sha(new byte[0]), n -> true)) { return entry(base(f), false, String.valueOf(a.head.get("content-length")), 0); }
    catch (Way.Trouble e) { if (!e.getMessage().equals(missing().getMessage())) throw e; return page(p[0], p[1] + "/", 1).isEmpty() && !hollow(p) ? null : entry(base(f), true, "", 0); }
  }
  /** Una cartella vuota è solo un segnaposto che finisce con "/". */
  private boolean hollow(String[] p) throws IOException { try (Answer a = ask("HEAD", "/" + p[0] + "/" + p[1] + "/", NO, NO, null, 0, sha(new byte[0]), n -> true)) { return true; } catch (Way.Trouble e) { return false; } }
  public void get(String f, OutputStream to, Progress p) throws IOException { String[] k = split(f); try (Answer a = ask("GET", "/" + k[0] + "/" + k[1], NO, NO, null, 0, sha(new byte[0]), n -> true)) { copy(a.body, to, p); } }
  void send(String f, InputStream from, long size, Progress p) throws IOException { String[] k = split(f); if (k[1].isEmpty()) throw new Way.Trouble(T.r("Scegli prima un bucket")); if (size > BIG) throw new Way.Trouble(T.r("Dal telefono si caricano file fino a 5 GB")); ask("PUT", "/" + k[0] + "/" + k[1], NO, NO, from, size, OPEN, p).close(); }
  public void mkdir(String d) throws IOException { String[] k = split(d); if (k[1].isEmpty()) text("PUT", "/" + k[0], NO, NO, region.equals("us-east-1") ? "" : "<CreateBucketConfiguration><LocationConstraint>" + region + "</LocationConstraint></CreateBucketConfiguration>"); else text("PUT", "/" + k[0] + "/" + k[1] + "/", NO, NO, ""); }
  void move(String a, String b) throws IOException {
    Entry e = stat(a); if (e == null) throw missing(); if (e.dir) throw new Way.Trouble(T.r("S3 non sa rinominare le cartelle: creane una nuova e sposta i file")); if (e.size > BIG) throw new Way.Trouble(T.r("S3 non rinomina file sopra i 5 GB")); String[] x = split(a), y = split(b); if (y[1].isEmpty()) throw new Way.Trouble(T.r("Scegli prima un bucket"));
    // S3 può rispondere 200 e mettere l'errore nel testo: l'originale si toglie solo a copia confermata.
    String r = text("PUT", "/" + y[0] + "/" + y[1], NO, new String[][] { { "x-amz-copy-source", enc("/" + x[0] + "/" + x[1], true) } }, ""); Entry n = r.contains("<Error>") ? null : stat(b); if (n == null || n.size != e.size) throw new Way.Trouble(T.r("Copia non riuscita: il file originale è rimasto al suo posto")); text("DELETE", "/" + x[0] + "/" + x[1], NO, NO, null);
  }
  public void remove(String f, boolean dir) throws IOException { String[] k = split(f); if (!dir) { text("DELETE", "/" + k[0] + "/" + k[1], NO, NO, null); return; } if (!page(k[0], k[1].isEmpty() ? "" : k[1] + "/", 2).isEmpty()) throw notEmpty(); text("DELETE", "/" + k[0] + (k[1].isEmpty() ? "" : "/" + k[1] + "/"), NO, NO, null); }
  public void close() { way.close(); }
}
