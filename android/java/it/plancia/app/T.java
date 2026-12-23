package it.plancia.app;

import java.util.*;

/** Testi nella lingua scelta. Nel codice restano in italiano; le traduzioni arrivano dalla pagina, dallo stesso dizionario del PC. */
public final class T {
  static volatile Map<String, String> words = Collections.emptyMap();
  public static String r(String it, Object... v) {
    String t = words.get(it); if (t == null) t = it; if (v.length == 0) return t; StringBuilder o = new StringBuilder();
    for (int i = 0; i < t.length(); i++) { int n = i + 2 < t.length() && t.charAt(i) == '{' && t.charAt(i + 2) == '}' ? t.charAt(i + 1) - '0' : -1; if (n >= 0 && n < v.length) { o.append(v[n]); i += 2; } else o.append(t.charAt(i)); }
    return o.toString();
  }
}
