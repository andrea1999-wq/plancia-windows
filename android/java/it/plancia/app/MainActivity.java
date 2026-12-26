package it.plancia.app;

import android.Manifest;
import android.app.Activity;
import android.content.*;
import android.database.Cursor;
import android.graphics.Insets;
import android.net.*;
import android.os.*;
import android.provider.OpenableColumns;
import android.view.*;
import android.view.inputmethod.*;
import android.webkit.*;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.*;
import java.util.concurrent.*;
import org.json.*;

public class MainActivity extends Activity {
  private Web web; private SharedPreferences prefs; private final Handler main = new Handler(Looper.getMainLooper());
  private final ExecutorService files = Executors.newSingleThreadExecutor();
  private final Map<String, Shell> shells = new ConcurrentHashMap<>(); private final Map<String, Feed> feeds = new ConcurrentHashMap<>(); private final Map<String, Store> stores = new ConcurrentHashMap<>(); private final Map<String, SynchronousQueue<String>> waits = new ConcurrentHashMap<>(); private final Map<String, Watch> watches = new ConcurrentHashMap<>();
  /** Versione nuova trovata, da installare se la persona dice di sì. */ private volatile Update fresh;
  private volatile boolean typing; private interface Picked { void go(Intent d) throws Exception; } private Picked picked;

  /** Il blocco automatico vale anche se l'app resta in secondo piano senza essere riaperta. */
  /** Minuti fuori dall'app prima del blocco. */ private int lockAfter() { return prefs.getInt("blocco", 5); } private final Runnable expire = () -> emit("expire", null);

  /** Dati in arrivo da un desktop remoto: la pagina li chiede e la lettura aspetta che ce ne siano. */
  private static final class Pull extends InputStream {
    private final Feed r; private byte[] b; private int at; Pull(Feed r) { this.r = r; }
    private boolean end() throws IOException { if (b == null) try { b = r.next(); } catch (InterruptedException e) { throw new InterruptedIOException(); } return at >= b.length; }
    @Override public int available() { return b == null ? 0 : b.length - at; }
    @Override public int read() throws IOException { return end() ? -1 : b[at++] & 255; }
    @Override public int read(byte[] d, int off, int len) throws IOException { if (len == 0) return 0; if (end()) return -1; int n = Math.min(len, b.length - at); System.arraycopy(b, at, d, off, n); at += n; return n; }
  }

  /** In un terminale la tastiera non deve correggere né comporre: il testo va dritto alla sessione. */
  final class Web extends WebView {
    Web(Context c) { super(c); }
    @Override public InputConnection onCreateInputConnection(EditorInfo e) {
      InputConnection base = super.onCreateInputConnection(e); if (!typing || base == null) return base;
      e.inputType = android.text.InputType.TYPE_CLASS_TEXT | android.text.InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD | android.text.InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS;
      e.imeOptions = EditorInfo.IME_ACTION_NONE | EditorInfo.IME_FLAG_NO_FULLSCREEN | EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING;
      return new BaseInputConnection(this, false) {
        String composing = "";
        @Override public boolean commitText(CharSequence t, int p) { composing = ""; if (t.length() > 0) emit("type", t.toString().replace("\n", "\r")); return true; }
        @Override public boolean setComposingText(CharSequence t, int p) { composing = t.toString(); return true; }
        @Override public boolean finishComposingText() { if (!composing.isEmpty()) { String t = composing; composing = ""; emit("type", t); } return true; }
        // Invio, Canc e Tab per la stessa strada delle lettere: come eventi tasto potrebbero superare l'ultima lettera scritta.
        @Override public boolean sendKeyEvent(KeyEvent k) {
          int c = k.getKeyCode(), u = k.getUnicodeChar(); String t = c == KeyEvent.KEYCODE_ENTER || c == KeyEvent.KEYCODE_NUMPAD_ENTER ? "\r" : c == KeyEvent.KEYCODE_DEL ? "\u007f" : c == KeyEvent.KEYCODE_TAB ? "\t" : u >= 32 ? new String(Character.toChars(u)) : null;
          if (t == null) return super.sendKeyEvent(k); if (k.getAction() == KeyEvent.ACTION_DOWN) { finishComposingText(); emit("type", t); } return true;
        }
        @Override public boolean performEditorAction(int a) { finishComposingText(); emit("type", "\r"); return true; }
        @Override public boolean deleteSurroundingText(int b, int a) { if (!composing.isEmpty()) composing = ""; else for (int i = 0; i < Math.min(b, 64); i++) emit("type", "\u007f"); return true; }
      };
    }
  }

  @Override protected void onCreate(Bundle b) {
    super.onCreate(b); Vpn.program = getApplicationInfo().nativeLibraryDir + "/libvpn.so"; Vpn.openvpn = getApplicationInfo().nativeLibraryDir + "/libopenvpn.so"; Vpn.dir = getCacheDir().getPath(); Vpn.clean(); prefs = getSharedPreferences("plancia", MODE_PRIVATE); web = new Web(this); web.setBackgroundColor(0xFF0C0E14); shield();
    WebSettings s = web.getSettings(); s.setJavaScriptEnabled(true); s.setAllowFileAccess(false); s.setAllowContentAccess(false); s.setTextZoom(100); s.setDomStorageEnabled(true);
    web.setWebViewClient(new WebViewClient() {
      @Override public WebResourceResponse shouldInterceptRequest(WebView v, WebResourceRequest r) {
        Uri u = r.getUrl(); String p = u.getPath();
        if ("https".equals(u.getScheme()) && "plancia.local".equals(u.getHost()) && p != null && p.matches("/[a-z]+\\.(html|js|css|txt)")) try {
          return new WebResourceResponse(p.endsWith("html") ? "text/html" : p.endsWith("js") ? "text/javascript" : p.endsWith("txt") ? "text/plain" : "text/css", "utf-8", getAssets().open(p.substring(1)));
        } catch (IOException e) { /* risponde 404 qui sotto */ }
        Feed x = "https".equals(u.getScheme()) && "plancia.local".equals(u.getHost()) && p != null && p.startsWith("/rdp/") ? feeds.get(p.substring(5)) : null;
        if (x != null) return new WebResourceResponse("application/octet-stream", null, 200, "OK", Collections.singletonMap("Cache-Control", "no-store"), new Pull(x));
        return new WebResourceResponse("text/plain", "utf-8", 404, "Assente", Collections.<String, String>emptyMap(), new ByteArrayInputStream(new byte[0]));
      }
      @Override public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) { return true; }
      @Override public boolean onRenderProcessGone(WebView v, RenderProcessGoneDetail d) { recreate(); return true; }
    });
    Update.say = m -> emit("notice", m); web.addJavascriptInterface(new Bridge(), "Nativo"); setContentView(web);
    if (Build.VERSION.SDK_INT >= 30) web.setOnApplyWindowInsetsListener((v, i) -> { Insets x = i.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.ime() | WindowInsets.Type.displayCutout()); ((ViewGroup.MarginLayoutParams) v.getLayoutParams()).setMargins(x.left, x.top, x.right, x.bottom); v.requestLayout(); return WindowInsets.CONSUMED; });
    getWindow().getDecorView().setBackgroundColor(0xFF0C0E14); web.loadUrl("https://plancia.local/index.html");
  }
  /** Password e server non devono finire in schermate, registrazioni, anteprime delle app recenti o sotto finestre di altre app. */
  private void shield() {
    if (!prefs.getBoolean("schermate", false)) getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE); else getWindow().clearFlags(WindowManager.LayoutParams.FLAG_SECURE);
    web.setFilterTouchesWhenObscured(true); if (Build.VERSION.SDK_INT >= 31) getWindow().setHideOverlayWindows(true);
  }
  @Override protected void onResume() { super.onResume(); main.removeCallbacks(expire); emit("resume", null); }
  @Override protected void onPause() { super.onPause(); emit("pause", null); main.postDelayed(expire, lockAfter() * 60_000L); }
  @Override public void onBackPressed() { emit("back", null); }
  @Override protected void onDestroy() { main.removeCallbacks(expire); for (Shell x : shells.values()) new Thread(x::close).start(); for (Feed x : feeds.values()) new Thread(x::close).start(); for (Store x : stores.values()) x.close(); Vpn.stopAll(); KeepAlive.set(getApplicationContext(), 0); files.shutdown(); web.destroy(); super.onDestroy(); }

  private void emit(String event, Object data) { emit(event, data, null); }
  private void emit(String event, Object data, Semaphore done) {
    final String js = "window.__native&&window.__native(" + JSONObject.quote(event) + "," + (data == null ? "null" : data instanceof String ? JSONObject.quote((String) data) : data.toString()) + ")";
    main.post(() -> { if (isDestroyed()) { if (done != null) done.release(); return; } web.evaluateJavascript(js, done == null ? null : v -> done.release()); });
  }
  private static JSONObject obj(Object... kv) { try { JSONObject o = new JSONObject(); for (int i = 0; i < kv.length; i += 2) o.put((String) kv[i], kv[i + 1]); return o; } catch (JSONException e) { throw new IllegalStateException(e); } }
  private interface Job { Object run() throws Exception; }
  private void answer(String req, Job j) { try { Object v = j.run(); emit("reply", obj("id", req, "value", v == null ? JSONObject.NULL : v)); } catch (Throwable e) { emit("reply", obj("id", req, "error", e.getMessage() == null ? e.getClass().getSimpleName() : e.getMessage())); } }
  private void reply(String req, Job j) { files.execute(() -> answer(req, j)); }
  /** Per quello che può durare: non deve fermare i salvataggi. */
  private void aside(String req, Job j) { new Thread(() -> answer(req, j), "comando").start(); }
  private static String read(InputStream in) throws IOException {
    if (in == null) throw new IOException(T.r("File non leggibile"));
    try (InputStream i = in) { ByteArrayOutputStream o = new ByteArrayOutputStream(); byte[] b = new byte[16384]; for (int n; (n = i.read(b)) > 0; ) { o.write(b, 0, n); if (o.size() > 32 << 20) throw new IOException(T.r("File troppo grande")); } return new String(o.toByteArray(), StandardCharsets.UTF_8); }
  }

  /** Apre una finestra di sistema e dà la risposta a `p`; null = annullato. */
  private void ask(final Intent i, final Picked p) { main.post(() -> { picked = p; try { startActivityForResult(i, 1); } catch (ActivityNotFoundException e) { picked = null; emitFail(p, T.r("Selettore dei file non disponibile")); } }); }
  private void emitFail(Picked p, String m) { try { p.go(new Intent("errore").putExtra("m", m)); } catch (Exception e) { /* già riferito */ } }
  @Override protected void onActivityResult(int code, int result, Intent d) { Picked p = picked; if (code != 1 || p == null) return; picked = null; try { p.go(result == RESULT_OK ? d : null); } catch (Exception e) { /* già riferito */ } }
  private String column(Uri u, String c) { try (Cursor q = getContentResolver().query(u, new String[] { c }, null, null, null)) { return q != null && q.moveToFirst() && !q.isNull(0) ? q.getString(0) : null; } catch (RuntimeException e) { return null; } }

  /** Un archivio remoto aperto: un'operazione alla volta, in un filo suo. */
  private final class Store {
    final String id; Files f; volatile boolean stop, closed; private final ExecutorService line = Executors.newSingleThreadExecutor(); private long last; Store(String id) { this.id = id; }
    void run(String req, Job j) {
      try { line.execute(() -> { stop = false; try { Object v = j.run(); emit("reply", obj("id", req, "value", v == null ? JSONObject.NULL : v)); } catch (Throwable e) { emit("reply", obj("id", req, "error", closed ? T.r("Annullato") : e.getMessage() == null ? e.getClass().getSimpleName() : e.getMessage())); } }); }
      catch (RejectedExecutionException e) { emit("reply", obj("id", req, "error", T.r("Annullato"))); }
    }
    Files.Progress progress(final String name, final long total) { return n -> { long now = SystemClock.uptimeMillis(); if (now - last > 200 || n == total) { last = now; emit("progress", obj("id", id, "name", name, "done", n, "total", total)); } return !stop && !closed; }; }
    void close() { closed = true; line.shutdown(); final Files x = f; if (x != null) new Thread(x::close).start(); }
  }

  /** Una lettura continua. La pagina può chiuderla anche prima che sia partita. */
  private static final class Watch {
    private Closeable c; private boolean off;
    synchronized void set(Closeable x) throws IOException { c = x; if (off) x.close(); }
    synchronized void close() { off = true; if (c != null) try { c.close(); } catch (IOException e) { /* già chiusa */ } }
  }

  final class Bridge {
    @JavascriptInterface public void load(String req) { reply(req, () -> { File f = new File(getFilesDir(), "archivio.plancia"); return f.exists() ? read(new FileInputStream(f)) : null; }); }
    @JavascriptInterface public void save(String req, String text) { reply(req, () -> { File f = new File(getFilesDir(), "archivio.plancia"), t = new File(getFilesDir(), "archivio.tmp"); try (FileOutputStream o = new FileOutputStream(t)) { o.write(text.getBytes(StandardCharsets.UTF_8)); o.getFD().sync(); } if (!t.renameTo(f)) throw new IOException(T.r("Salvataggio non riuscito")); return true; }); }
    @JavascriptInterface public void kdf(String req, String pw, String salt, int n, int r, int p) { reply(req, () -> Base64.getEncoder().encodeToString(org.bouncycastle.crypto.generators.SCrypt.generate(pw.getBytes(StandardCharsets.UTF_8), Base64.getDecoder().decode(salt), n, r, p, 32))); }
    @JavascriptInterface public void pick(String req) {
      ask(new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*").addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION), d -> reply(req, () -> {
        if (d != null && d.hasExtra("m")) throw new IOException(d.getStringExtra("m")); if (d == null || d.getData() == null) return null; Uri u = d.getData();
        try { getContentResolver().takePersistableUriPermission(u, Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION); } catch (SecurityException e) { getContentResolver().takePersistableUriPermission(u, Intent.FLAG_GRANT_READ_URI_PERMISSION); }
        String name = column(u, OpenableColumns.DISPLAY_NAME); if (name == null) name = "archivio"; prefs.edit().putString("uri", u.toString()).putString("name", name).apply(); return name;
      }));
    }
    /** Dizionario della lingua scelta, anche per i messaggi scritti qui. */
    @JavascriptInterface public void words(String json) throws JSONException { JSONObject o = new JSONObject(json); Map<String, String> m = new HashMap<>(); for (Iterator<String> i = o.keys(); i.hasNext(); ) { String k = i.next(); m.put(k, o.getString(k)); } T.words = m; }
    @JavascriptInterface public String syncName() { return prefs.getString("name", ""); }
    @JavascriptInterface public void readSync(String req) { reply(req, () -> read(getContentResolver().openInputStream(Uri.parse(prefs.getString("uri", ""))))); }
    @JavascriptInterface public void writeSync(String req, String text) { reply(req, () -> {
      Uri u = Uri.parse(prefs.getString("uri", "")); OutputStream o;
      try { o = getContentResolver().openOutputStream(u, "wt"); } catch (FileNotFoundException | IllegalArgumentException | UnsupportedOperationException e) { o = getContentResolver().openOutputStream(u, "rwt"); }
      if (o == null) throw new IOException(T.r("kDrive non permette di scrivere questo file")); try (OutputStream x = o) { x.write(text.getBytes(StandardCharsets.UTF_8)); } return true;
    }); }

    @JavascriptInterface public void typing(boolean on) { if (typing == on) return; typing = on; main.post(() -> getSystemService(InputMethodManager.class).restartInput(web)); }
    @JavascriptInterface public void keyboard(boolean on) { main.post(() -> { InputMethodManager m = getSystemService(InputMethodManager.class); if (on) { web.requestFocus(); m.showSoftInput(web, 0); } else m.hideSoftInputFromWindow(web.getWindowToken(), 0); }); }
    @JavascriptInterface public String paste() { ClipData c = null; try { c = getSystemService(ClipboardManager.class).getPrimaryClip(); } catch (RuntimeException e) { /* negato dal sistema */ } return c == null || c.getItemCount() == 0 ? "" : String.valueOf(c.getItemAt(0).coerceToText(MainActivity.this)); }
    @JavascriptInterface public void copy(String t) { main.post(() -> {
      // Marcato come riservato: il sistema non ne mostra l'anteprima e le tastiere non lo conservano.
      ClipData c = ClipData.newPlainText("Plancia", t); PersistableBundle x = new PersistableBundle(); x.putBoolean("android.content.extra.IS_SENSITIVE", true); c.getDescription().setExtras(x); getSystemService(ClipboardManager.class).setPrimaryClip(c);
    }); }
    @JavascriptInterface public int lockMinutes() { return lockAfter(); }
    @JavascriptInterface public void lockMinutesSet(int n) { prefs.edit().putInt("blocco", Math.max(1, Math.min(60, n))).apply(); }
    @JavascriptInterface public String version() { try { return getPackageManager().getPackageInfo(getPackageName(), 0).versionName; } catch (android.content.pm.PackageManager.NameNotFoundException e) { return ""; } }
    /** Vuoto se chi ha compilato l'app non ha un posto da cui aggiornarla. */
    @JavascriptInterface public boolean updates() { return !Canale.BASE.isEmpty(); }
    @JavascriptInterface public void updateLook(String req) { new Thread(() -> MainActivity.this.answer(req, () -> { Update u = Update.look(version()); fresh = u; return u == null ? null : obj("version", u.version, "notes", u.notes); }), "aggiornamenti").start(); }
    @JavascriptInterface public void updateRun(String req) { new Thread(() -> MainActivity.this.answer(req, () -> { Update u = fresh; if (u != null) u.install(MainActivity.this); return u != null; }), "aggiornamenti").start(); }
    @JavascriptInterface public boolean screenshotsOn() { return prefs.getBoolean("schermate", false); }
    @JavascriptInterface public void screenshots(boolean on) { prefs.edit().putBoolean("schermate", on).apply(); main.post(MainActivity.this::shield); }
    @JavascriptInterface public void leave() { main.post(() -> moveTaskToBack(true)); }

    @JavascriptInterface public void connect(String id, String json, int cols, int rows) throws JSONException {
      final JSONObject o = new JSONObject(json); final List<Ssh.Hop> hops = hops(o.getJSONArray("hops")); final Semaphore flow = new Semaphore(8); final Vpn.Profile vpn = vpn(o);
      final Ssh.Ui ui = new Talk(id, o.getJSONObject("known")) {
        @Override public void data(String t) throws InterruptedException { flow.acquire(); emit("data", obj("id", id, "text", t), flow); }
        @Override public void closed(String why) { shells.remove(id); count(); emit("closed", obj("id", id, "why", why)); }
      };
      final Runnable ready = () -> { emit("open", id); askNotifications(); };
      if (o.optString("kind").equals("telnet")) { final Telnet t = new Telnet(new Way(ui, hops, vpn), o.optString("user", ""), o.has("password") ? o.getString("password") : null); final String host = o.getString("host"); final int port = o.getInt("port"); shells.put(id, t); new Thread(() -> t.run(host, port, cols, rows, ready), "telnet").start(); }
      else { final Ssh s = new Ssh(ui, vpn); final String start = o.has("run") ? o.getString("run") : null; shells.put(id, s); new Thread(() -> s.run(hops, start, cols, rows, ready), "ssh").start(); }
      count();
    }
    private Ssh ssh(String id) throws IOException { Shell s = shells.get(id); if (!(s instanceof Ssh)) throw new IOException(T.r("Connessione interrotta")); return (Ssh) s; }
    private JSONObject out(Ssh.Out o) { return obj("code", o.code == null ? JSONObject.NULL : o.code, "out", o.out, "err", o.err); }
    /** Comando di un colpo solo nella connessione di una scheda aperta, fuori dal terminale. */
    @JavascriptInterface public void exec(String req, String id, String script, int secs) { aside(req, () -> out(ssh(id).exec(script, secs))); }
    /** Come `exec`, ma su un server a cui ci si collega solo per questo. */
    @JavascriptInterface public void far(String req, String id, String json, String script, int secs) throws JSONException { final JSONObject o = new JSONObject(json); final List<Ssh.Hop> hops = hops(o.getJSONArray("hops")); final Ssh s = new Ssh(new Talk(id, o.getJSONObject("known")), vpn(o)); aside(req, () -> { try { s.join(hops); return out(s.exec(script, secs)); } finally { s.close(); } }); }
    @JavascriptInterface public void wake(String req, String mac, String host) { aside(req, () -> { Wake.send(mac, host, 9); return true; }); }
    /** Lettura continua: le righe arrivano come "watch", la fine come "watched". Dopo `unwatch` non arriva più niente. */
    @JavascriptInterface public void watch(String key, String id, String cmd, String stdin) {
      final Watch w = new Watch(); watches.put(key, w); final Runnable end = () -> { if (watches.remove(key, w)) emit("watched", key); };
      new Thread(() -> { try { w.set(ssh(id).follow(cmd, stdin.isEmpty() ? null : stdin, new Ssh.Lines() { public void text(String t) { if (watches.get(key) == w) emit("watch", obj("key", key, "text", t)); } public void end() { end.run(); } })); } catch (IOException e) { end.run(); } }, "lettura").start();
    }
    @JavascriptInterface public void unwatch(String key) { Watch w = watches.remove(key); if (w != null) new Thread(w::close).start(); }

    private Finger finger; private Finger finger() { if (finger == null) finger = new Finger(MainActivity.this); return finger; }
    private Finger.Done done(String req) { return (v, e) -> emit("reply", e != null ? obj("id", req, "error", e) : obj("id", req, "value", v == null ? JSONObject.NULL : v)); }
    @JavascriptInterface public String fingerWhy() { return Finger.here() ? finger().missing() : "vecchio"; }
    @JavascriptInterface public void fingerAdd() { if (Finger.here()) main.post(() -> finger().add()); }
    @JavascriptInterface public String fingerState(String kdf) { return Finger.here() ? finger().state(kdf) : "no"; }
    @JavascriptInterface public void fingerOn(String req, String key, String kdf) { new Thread(() -> finger().on(key, kdf, done(req)), "impronta").start(); }
    @JavascriptInterface public void fingerOpen(String req, String kdf) { new Thread(() -> finger().open(kdf, done(req)), "impronta").start(); }
    @JavascriptInterface public void fingerTyped(String kdf) { if (Finger.here()) try { finger().typed(kdf); } catch (IOException | JSONException e) { /* al massimo richiede la password prima */ } }
    @JavascriptInterface public void fingerOff() { if (Finger.here()) finger().off(); }
    private Vpn.Profile vpn(JSONObject o) throws JSONException { JSONObject v = o.optJSONObject("vpn"); if (v == null) return null; Vpn.Profile p = new Vpn.Profile(); p.id = v.optString("id", ""); p.name = v.getString("name"); p.wireguard = v.getBoolean("wireguard"); p.always = v.optBoolean("always"); p.dns = v.optBoolean("dns"); p.conf = v.optString("conf", ""); p.user = v.optString("user", ""); p.password = v.optString("password", ""); return p; }
    private List<Ssh.Hop> hops(JSONArray a) throws JSONException {
      List<Ssh.Hop> l = new ArrayList<>();
      for (int i = 0; i < a.length(); i++) { JSONObject x = a.getJSONObject(i); Ssh.Hop h = new Ssh.Hop(); h.host = x.getString("host"); h.port = x.getInt("port"); h.name = x.getString("name"); h.user = x.optString("user", ""); h.password = x.has("password") ? x.getString("password") : null; h.key = x.has("key") ? x.getString("key") : null; h.passphrase = x.has("passphrase") ? x.getString("passphrase") : null; h.legacy = x.optBoolean("legacy"); l.add(h); }
      return l;
    }
    /** Domande all'utente durante un collegamento: identità del server, password, codici. */
    private class Talk implements Ssh.Ui {
      final String tab; final JSONObject known; Talk(String tab, JSONObject known) { this.tab = tab; this.known = known; }
      public String known(String l) { return known.has(l) ? known.optString(l) : null; }
      public boolean trust(String l, String k, String now) { return question("trust", obj("tab", tab, "label", l, "known", k == null ? JSONObject.NULL : k, "now", now)) != null; }
      public String[] ask(String title, String text, String[] labels, boolean[] secret) {
        try {
          JSONArray f = new JSONArray(); for (int i = 0; i < labels.length; i++) f.put(obj("label", labels[i], "secret", secret[i]));
          String r = question("ask", obj("tab", tab, "title", title, "text", text == null ? "" : text, "fields", f)); if (r == null) return null;
          JSONArray v = new JSONArray(r); String[] out = new String[labels.length]; for (int i = 0; i < out.length; i++) out[i] = v.getString(i); return out;
        } catch (JSONException e) { return null; }
      }
      public void data(String t) throws InterruptedException { }
      public void closed(String why) { }
      @Override public void via(String vpn) { emit("via", obj("id", tab, "vpn", vpn)); }
    }

    /** Desktop remoto: qui si apre solo il canale verso il server, il resto lo fa la pagina. */
    @JavascriptInterface public void rdpOpen(String req, String id, String json) throws JSONException {
      final JSONObject o = new JSONObject(json); final Rdp r = new Rdp(new Talk(id, o.getJSONObject("known")), hops(o.getJSONArray("hops")), vpn(o)); feeds.put(id, r); count();
      new Thread(() -> {
        try {
          r.open(o.getString("host"), o.getInt("port"), Base64.getDecoder().decode(o.getString("hello")), o.optBoolean("legacy"));
          JSONArray c = new JSONArray(); for (byte[] x : r.chain) c.put(Base64.getEncoder().encodeToString(x));
          emit("reply", obj("id", req, "value", obj("answer", Base64.getEncoder().encodeToString(r.answer), "chain", c))); if (!r.chain.isEmpty()) askNotifications();
        } catch (Exception e) { r.close(); if (feeds.remove(id, r)) count(); emit("reply", obj("id", req, "error", e.getMessage() == null ? T.r("Connessione interrotta") : e.getMessage())); }
      }, "rdp-apre").start();
    }
    @JavascriptInterface public void vncOpen(String req, String id, String json) throws JSONException {
      final JSONObject o = new JSONObject(json); final Feed.Raw r = new Feed.Raw(new Way(new Talk(id, o.getJSONObject("known")), hops(o.getJSONArray("hops")), vpn(o))); feeds.put(id, r); count();
      new Thread(() -> { try { r.open(o.getString("host"), o.getInt("port")); emit("reply", obj("id", req, "value", true)); askNotifications(); } catch (Exception e) { r.close(); if (feeds.remove(id, r)) count(); emit("reply", obj("id", req, "error", e.getMessage() == null ? T.r("Connessione interrotta") : e.getMessage())); } }, "vnc-apre").start();
    }
    @JavascriptInterface public void rdpWrite(String id, String d) { Feed r = feeds.get(id); if (r != null) r.write(Base64.getDecoder().decode(d)); }
    @JavascriptInterface public void rdpClose(String id) { Feed r = feeds.remove(id); if (r != null) { new Thread(r::close).start(); count(); } }

    /** Solo indirizzi web: niente altri tipi di collegamento, che potrebbero aprire app qualunque. */
    @JavascriptInterface public boolean openUrl(String u) { if (!u.matches("(?i)https?://.+")) return false; main.post(() -> { try { startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(u)).addCategory(Intent.CATEGORY_BROWSABLE)); } catch (ActivityNotFoundException e) { emit("notice", T.r("Nessun browser trovato")); } }); return true; }

    @JavascriptInterface public void filesOpen(String req, String id, String json) throws JSONException {
      final JSONObject o = new JSONObject(json); final List<Ssh.Hop> via = hops(o.getJSONArray("hops")); final Vpn.Profile vpn = vpn(o); final Ssh.Ui ui = new Talk(id, o.getJSONObject("known")); final Store s = new Store(id); stores.put(id, s); count();
      s.run(req, () -> {
        try {
          String kind = o.getString("kind"), host = o.optString("host"), user = o.optString("user", ""), pw = o.optString("password", ""); int port = o.optInt("port");
          Files f = kind.equals("ftp") ? new Ftp(new Way(ui, via, vpn), o.getString("name"), host, port, user, pw, o.optString("tls", "")) : kind.equals("s3") ? new S3(new Way(ui, via, vpn), host, port, o.optString("tls").equals("none"), o.optString("region", ""), o.optString("bucket", ""), user, pw) : new Files.Sftp(ui, via, vpn);
          s.f = f; if (s.closed) { f.close(); throw new IOException(T.r("Annullato")); } askNotifications(); return f.home();
        } catch (Exception e) { stores.remove(id, s); count(); throw e; }
      });
    }
    @JavascriptInterface public void filesDo(String req, String id, String op, String a, String b) {
      final Store s = stores.get(id); if (s == null) { emit("reply", obj("id", req, "error", T.r("Connessione interrotta"))); return; }
      s.run(req, () -> {
        if (op.equals("mkdir")) s.f.mkdir(a); else if (op.equals("rename")) s.f.rename(a, b); else if (op.equals("remove")) s.f.remove(a, b.equals("dir"));
        else { JSONArray l = new JSONArray(); for (Files.Entry e : s.f.list(a)) if (!e.name.equals(".") && !e.name.equals("..")) l.put(obj("name", e.name, "dir", e.dir, "link", e.link, "size", e.size, "mtime", e.mtime)); return l; } return true;
      });
    }
    /** Scarica un file dove sceglie l'utente. Se qualcosa va storto non resta un file a metà. */
    @JavascriptInterface public void filesGet(String req, String id, String path, String name, String size) {
      final Store s = stores.get(id); if (s == null) { emit("reply", obj("id", req, "error", T.r("Connessione interrotta"))); return; }
      ask(new Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("application/octet-stream").putExtra(Intent.EXTRA_TITLE, name), d -> s.run(req, () -> {
        if (d != null && d.hasExtra("m")) throw new IOException(d.getStringExtra("m")); if (d == null || d.getData() == null) return null; Uri u = d.getData();
        try (OutputStream o = getContentResolver().openOutputStream(u, "w")) { if (o == null) throw new IOException(T.r("Salvataggio non riuscito")); s.f.get(path, o, s.progress(name, Long.parseLong(size))); } catch (Exception e) { try { android.provider.DocumentsContract.deleteDocument(getContentResolver(), u); } catch (Exception x) { /* non cancellabile */ } throw e; } return name;
      }));
    }
    @JavascriptInterface public void filesPut(String req, String id, String dir) {
      final Store s = stores.get(id); if (s == null) { emit("reply", obj("id", req, "error", T.r("Connessione interrotta"))); return; }
      ask(new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*").putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true), d -> s.run(req, () -> {
        if (d != null && d.hasExtra("m")) throw new IOException(d.getStringExtra("m")); if (d == null) return 0; List<Uri> l = new ArrayList<>(); if (d.getClipData() != null) for (int i = 0; i < d.getClipData().getItemCount(); i++) l.add(d.getClipData().getItemAt(i).getUri()); else if (d.getData() != null) l.add(d.getData());
        for (Uri u : l) {
          String n = column(u, OpenableColumns.DISPLAY_NAME); n = (n == null ? "file" : n).replaceAll("[/\\x00-\\x1f]", "_"); String z = column(u, OpenableColumns.SIZE); File tmp = null; long size = z == null ? -1 : Long.parseLong(z);
          try {
            // Alcune app non dicono quanto è grande il file: lo si copia prima qui.
            if (size < 0) { tmp = File.createTempFile("carica", null, getCacheDir()); try (InputStream i = getContentResolver().openInputStream(u); OutputStream o = new FileOutputStream(tmp)) { size = Files.copy(i, o, x -> !s.stop && !s.closed); } }
            try (InputStream i = tmp != null ? new FileInputStream(tmp) : getContentResolver().openInputStream(u)) { if (i == null) throw new IOException(T.r("File non leggibile")); s.f.put(dir + n, i, size, s.progress(n, size)); }
          } finally { if (tmp != null) tmp.delete(); }
        } return l.size();
      }));
    }
    @JavascriptInterface public void filesStop(String id) { Store s = stores.get(id); if (s != null) s.stop = true; }
    @JavascriptInterface public void filesClose(String id) { Store s = stores.remove(id); if (s != null) { s.close(); count(); } }

    /** Solo a collegamento riuscito, così non copre la conferma dell'identità del server. */
    private void askNotifications() {
      if (Build.VERSION.SDK_INT < 33 || checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == 0 || prefs.getBoolean("notif", false)) return;
      prefs.edit().putBoolean("notif", true).apply(); main.post(() -> requestPermissions(new String[] { Manifest.permission.POST_NOTIFICATIONS }, 2));
    }
    private void count() { final int n = shells.size() + feeds.size() + stores.size(); main.post(() -> KeepAlive.set(getApplicationContext(), n)); }
    private String question(String event, JSONObject q) {
      String k = UUID.randomUUID().toString(); SynchronousQueue<String> w = new SynchronousQueue<>(); waits.put(k, w);
      try { q.put("ask", k); emit(event, q); String r = w.poll(3, TimeUnit.MINUTES); return r == null || r.isEmpty() ? null : r; } catch (JSONException | InterruptedException e) { return null; } finally { waits.remove(k); }
    }
    @JavascriptInterface public void answer(String k, String v) { final SynchronousQueue<String> w = waits.get(k); if (w != null) new Thread(() -> { try { w.offer(v == null ? "" : v, 5, TimeUnit.SECONDS); } catch (InterruptedException e) { /* domanda scaduta */ } }).start(); }
    @JavascriptInterface public void write(String id, String d) { Shell s = shells.get(id); if (s != null) s.write(d); }
    @JavascriptInterface public void resize(String id, int c, int r) { Shell s = shells.get(id); if (s != null) s.resize(c, r); }
    @JavascriptInterface public void close(String id) { Shell s = shells.get(id); if (s != null) new Thread(s::close).start(); }
  }
}
