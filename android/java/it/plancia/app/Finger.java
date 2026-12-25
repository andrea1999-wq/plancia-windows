package it.plancia.app;

import android.annotation.TargetApi;
import android.app.Activity;
import android.content.*;
import android.hardware.biometrics.*;
import android.os.*;
import android.provider.Settings;
import android.security.keystore.*;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.security.KeyStore;
import java.util.*;
import javax.crypto.*;
import javax.crypto.spec.GCMParameterSpec;
import org.json.*;

/**
 * Sblocco con l'impronta, da Android 11. Sul telefono resta la chiave dell'archivio (mai la password), cifrata con una chiave che sta nel chip di sicurezza
 * e che Android usa solo dopo un'impronta valida. Se si aggiunge un'impronta al telefono quella chiave non vale più. Ogni 30 giorni serve comunque la password.
 */
@TargetApi(30)
final class Finger {
  interface Done { /** Tutti e due null = l'utente ha annullato. */ void go(String value, String error); }
  private static final String ALIAS = "impronta"; private static final long MONTH = 30L * 86_400_000; private final Activity app; private final File file;
  Finger(Activity a) { app = a; file = new File(a.getFilesDir(), "impronta.json"); }
  static boolean here() { return Build.VERSION.SDK_INT >= 30; }

  private JSONObject saved() { try (InputStream i = new FileInputStream(file)) { ByteArrayOutputStream o = new ByteArrayOutputStream(); byte[] b = new byte[4096]; for (int n; (n = i.read(b)) > 0; ) o.write(b, 0, n); return new JSONObject(new String(o.toByteArray(), StandardCharsets.UTF_8)); } catch (IOException | JSONException e) { return null; } }
  private void save(JSONObject o) throws IOException { File t = new File(file.getPath() + ".tmp"); try (FileOutputStream x = new FileOutputStream(t)) { x.write(o.toString().getBytes(StandardCharsets.UTF_8)); x.getFD().sync(); } if (!t.renameTo(file)) throw new IOException(T.r("Salvataggio non riuscito")); }
  /** Perché l'impronta non si può usare. Vuoto = si può. */
  String missing() {
    switch (app.getSystemService(BiometricManager.class).canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG)) { case BiometricManager.BIOMETRIC_SUCCESS: return ""; case BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED: return "nessuna"; case BiometricManager.BIOMETRIC_ERROR_NO_HARDWARE: return "manca"; default: return "riprova"; }
  }
  /** Apre la pagina di Android dove si registra un'impronta. */
  void add() {
    try { app.startActivity(new Intent(Settings.ACTION_BIOMETRIC_ENROLL).putExtra(Settings.EXTRA_BIOMETRIC_AUTHENTICATORS_ALLOWED, BiometricManager.Authenticators.BIOMETRIC_STRONG)); } catch (ActivityNotFoundException e) { app.startActivity(new Intent(Settings.ACTION_SECURITY_SETTINGS)); }
  }
  /** "no" = questo telefono non può; "spento"; "acceso"; "vecchio" = la password principale è cambiata; "scaduto" = serve di nuovo la password. */
  String state(String kdf) {
    if (!missing().isEmpty()) return "no";
    JSONObject o = saved(); if (o == null) return "spento"; if (!kdf.equals(o.optString("kdf"))) return "vecchio"; long age = System.currentTimeMillis() - o.optLong("at"); return age < 0 || age > MONTH ? "scaduto" : "acceso";
  }
  void off() { file.delete(); try { KeyStore k = KeyStore.getInstance("AndroidKeyStore"); k.load(null); k.deleteEntry(ALIAS); } catch (Exception e) { /* senza il file quella chiave non apre niente */ } }
  /** La password principale è stata appena scritta: i 30 giorni ripartono. */
  void typed(String kdf) throws IOException, JSONException { JSONObject o = saved(); if (o != null && kdf.equals(o.optString("kdf"))) save(o.put("at", System.currentTimeMillis())); }

  void on(String key, String kdf, Done d) {
    try {
      off(); KeyGenerator g = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
      g.init(new KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT).setKeySize(256).setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).setUserAuthenticationRequired(true).setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG).setInvalidatedByBiometricEnrollment(true).build());
      Cipher c = Cipher.getInstance("AES/GCM/NoPadding"); c.init(Cipher.ENCRYPT_MODE, g.generateKey());
      ask(c, T.r("Conferma con l'impronta"), T.r("Da adesso Plancia si sblocca così."), T.r("Annulla"), d, () -> { c.updateAAD(kdf.getBytes(StandardCharsets.UTF_8)); byte[] raw = Base64.getDecoder().decode(key), x = c.doFinal(raw); Arrays.fill(raw, (byte) 0); save(new JSONObject().put("kdf", kdf).put("iv", Base64.getEncoder().encodeToString(c.getIV())).put("data", Base64.getEncoder().encodeToString(x)).put("at", System.currentTimeMillis())); return "ok"; });
    } catch (Exception e) { off(); d.go(null, T.r("Il telefono non riesce a usare l'impronta: {0}", why(e))); }
  }
  void open(String kdf, Done d) {
    try {
      JSONObject o = saved(); if (o == null || !state(kdf).equals("acceso")) { d.go(null, null); return; } KeyStore k = KeyStore.getInstance("AndroidKeyStore"); k.load(null); SecretKey key = (SecretKey) k.getKey(ALIAS, null); if (key == null) throw new KeyPermanentlyInvalidatedException();
      Cipher c = Cipher.getInstance("AES/GCM/NoPadding"); c.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(128, Base64.getDecoder().decode(o.getString("iv")))); byte[] data = Base64.getDecoder().decode(o.getString("data"));
      ask(c, T.r("Sblocca Plancia"), null, T.r("Usa la password"), d, () -> { c.updateAAD(kdf.getBytes(StandardCharsets.UTF_8)); byte[] raw = c.doFinal(data); String s = Base64.getEncoder().encodeToString(raw); Arrays.fill(raw, (byte) 0); return s; });
    } catch (KeyPermanentlyInvalidatedException | java.security.UnrecoverableKeyException e) { off(); d.go(null, T.r("Le impronte del telefono sono cambiate: scrivi la password, poi riaccendi lo sblocco con l'impronta")); }
    catch (Exception e) { d.go(null, T.r("Il telefono non riesce a usare l'impronta: {0}", why(e))); }
  }
  private static String why(Exception e) { return e.getMessage() == null ? e.getClass().getSimpleName() : e.getMessage(); }
  private void ask(Cipher c, String title, String text, String no, Done d, Callable then) {
    app.runOnUiThread(() -> {
      try {
        BiometricPrompt.Builder b = new BiometricPrompt.Builder(app).setTitle(title).setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG).setConfirmationRequired(false).setNegativeButton(no, app.getMainExecutor(), (x, w) -> d.go(null, null)); if (text != null) b.setSubtitle(text);
        b.build().authenticate(new BiometricPrompt.CryptoObject(c), new CancellationSignal(), app.getMainExecutor(), new BiometricPrompt.AuthenticationCallback() {
          @Override public void onAuthenticationSucceeded(BiometricPrompt.AuthenticationResult r) { try { d.go(then.go(), null); } catch (Exception e) { d.go(null, T.r("Il telefono non riesce a usare l'impronta: {0}", why(e))); } }
          @Override public void onAuthenticationError(int code, CharSequence m) { d.go(null, code == BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED || code == BiometricPrompt.BIOMETRIC_ERROR_CANCELED ? null : m.toString()); }
        });
      } catch (RuntimeException e) { d.go(null, T.r("Il telefono non riesce a usare l'impronta: {0}", why(e))); }
    });
  }
  private interface Callable { String go() throws Exception; }
}
