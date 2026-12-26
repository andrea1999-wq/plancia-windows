package it.plancia.app;

import android.app.PendingIntent;
import android.content.*;
import android.content.pm.PackageInstaller;
import android.os.Build;
import java.io.*;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.security.*;
import java.util.*;
import java.util.function.Consumer;
import javax.net.ssl.HttpsURLConnection;
import org.bouncycastle.crypto.params.Ed25519PublicKeyParameters;
import org.bouncycastle.crypto.signers.Ed25519Signer;
import org.json.*;

/** Versioni nuove dalle release di GitHub. Vale solo ciò che è firmato con la chiave di Plancia; poi Android controlla anche la firma dell'app e chiede conferma. */
public final class Update extends BroadcastReceiver {
  static final String CARD = "aggiornamento-android.json", CONTEXT = "plancia-aggiornamento-1\n";
  private static final String DONE = "it.plancia.app.INSTALLATO";
  /** Chi mostra gli errori dell'installazione, se l'app è aperta. */ static volatile Consumer<String> say;
  final String version, file, sha, notes; final long size;
  private Update(JSONObject o) throws JSONException { version = o.getString("versione"); file = o.getString("file"); sha = o.getString("sha256"); size = o.getLong("byte"); notes = o.optString("note"); }

  /** Il testo firmato si controlla prima di interpretarlo. */
  static Update read(String raw, String key) throws IOException {
    try {
      JSONObject o = new JSONObject(raw); String d = o.getString("dati"); byte[] m = (CONTEXT + d).getBytes(StandardCharsets.UTF_8), k = Base64.getDecoder().decode(key);
      // Chiave in formato SPKI: i 32 byte in fondo sono quella Ed25519.
      Ed25519Signer s = new Ed25519Signer(); s.init(false, new Ed25519PublicKeyParameters(k, k.length - 32)); s.update(m, 0, m.length);
      if (s.verifySignature(Base64.getDecoder().decode(o.getString("firma")))) { Update u = new Update(new JSONObject(d)); if (number(u.version) >= 0 && u.file.equals("Plancia-" + u.version + ".apk") && u.sha.matches("[0-9a-f]{64}") && u.size > 0 && u.size < 200L << 20) return u; }
    } catch (JSONException | RuntimeException e) { /* stesso rifiuto qui sotto */ }
    throw new IOException(T.r("Aggiornamento rifiutato: la firma non è valida"));
  }
  /** "1.2.3" -> numero confrontabile, -1 se non è una versione. */
  static long number(String v) { if (v == null || !v.matches("\\d{1,4}\\.\\d{1,4}\\.\\d{1,4}")) return -1; long n = 0; for (String x : v.split("\\.")) n = n * 10000 + Integer.parseInt(x); return n; }

  /** GitHub manda i file su altri indirizzi: Java segue i rinvii solo se restano cifrati. */
  private static void get(String path, OutputStream o, long max) throws IOException {
    HttpsURLConnection h = (HttpsURLConnection) new URL(Canale.BASE + path).openConnection(); h.setConnectTimeout(10_000); h.setReadTimeout(60_000); h.setRequestProperty("User-Agent", "Plancia"); h.setRequestProperty("Accept-Encoding", "identity");
    try {
      int c; try { c = h.getResponseCode(); } catch (IOException e) { throw new IOException(T.r("GitHub non risponde: controlla la rete")); }
      if (c == 429) throw new IOException(T.r("GitHub ha ricevuto troppe richieste da questa rete: riprova tra un'ora")); if (c != 200) throw new IOException(T.r("GitHub ha risposto con errore {0}", c));
      try (InputStream i = h.getInputStream()) { byte[] b = new byte[65536]; long t = 0; for (int n; (n = i.read(b)) > 0; ) { if ((t += n) > max) throw new IOException(T.r("Aggiornamento rifiutato: il file scaricato non è quello firmato")); o.write(b, 0, n); } }
    } finally { h.disconnect(); }
  }
  /** La versione nuova, o null se questa è già l'ultima. */
  static Update look(String mine) throws IOException {
    ByteArrayOutputStream o = new ByteArrayOutputStream(); get("/latest/download/" + CARD, o, 65536); Update u = read(new String(o.toByteArray(), StandardCharsets.UTF_8), Canale.KEY); return number(u.version) > number(mine) ? u : null;
  }
  void install(Context c) throws IOException, GeneralSecurityException {
    File d = new File(c.getCacheDir(), "aggiornamento"), f = new File(d, file); File[] old = d.listFiles(); if (old != null) for (File x : old) x.delete(); d.mkdirs();
    MessageDigest m = MessageDigest.getInstance("SHA-256"); try (OutputStream o = new DigestOutputStream(new FileOutputStream(f), m)) { get("/download/v" + version + "/" + file, o, size); }
    StringBuilder h = new StringBuilder(); for (byte b : m.digest()) h.append(String.format("%02x", b)); if (!sha.contentEquals(h) || f.length() != size) { f.delete(); throw new IOException(T.r("Aggiornamento rifiutato: il file scaricato non è quello firmato")); }
    PackageInstaller q = c.getPackageManager().getPackageInstaller(); for (PackageInstaller.SessionInfo s : q.getMySessions()) try { q.abandonSession(s.getSessionId()); } catch (RuntimeException e) { /* già chiusa */ }
    PackageInstaller.SessionParams p = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL); p.setAppPackageName(c.getPackageName()); p.setSize(size); int id = q.createSession(p);
    try (PackageInstaller.Session s = q.openSession(id)) {
      try (InputStream i = new FileInputStream(f); OutputStream o = s.openWrite("plancia.apk", 0, size)) { byte[] b = new byte[65536]; for (int n; (n = i.read(b)) > 0; ) o.write(b, 0, n); s.fsync(o); }
      // Android ci scrive dentro l'esito, quindi dev'essere modificabile; è diretto solo a questa classe.
      s.commit(PendingIntent.getBroadcast(c, id, new Intent(c, Update.class).setAction(DONE), PendingIntent.FLAG_UPDATE_CURRENT | (Build.VERSION.SDK_INT >= 31 ? PendingIntent.FLAG_MUTABLE : 0)).getIntentSender());
    } finally { f.delete(); }
  }
  @Override public void onReceive(Context c, Intent i) {
    if (!DONE.equals(i.getAction())) return; int s = i.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE); if (s == PackageInstaller.STATUS_SUCCESS || s == PackageInstaller.STATUS_FAILURE_ABORTED) return;
    Consumer<String> w = say;
    if (s == PackageInstaller.STATUS_PENDING_USER_ACTION) { Intent ok = i.getParcelableExtra(Intent.EXTRA_INTENT); if (ok != null) try { c.startActivity(ok.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)); } catch (RuntimeException e) { if (w != null) w.accept(String.valueOf(e.getMessage())); } return; }
    if (w != null) w.accept(T.r("Installazione non riuscita (codice {0})", s));
  }
}
