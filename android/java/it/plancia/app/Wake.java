package it.plancia.app;

import java.io.IOException;
import java.net.*;
import java.util.*;

/** Accende una macchina spenta (Wake-on-LAN). Il segnale non esce dalla sua rete: qui parte dal telefono, che deve stare nella stessa. */
final class Wake {
  /** `mac` è già nella forma aa:bb:cc:dd:ee:ff. `host` serve solo a trovare la sua rete, quindi può anche non rispondere. */
  static void send(String mac, String host, int port) throws IOException {
    byte[] p = new byte[102]; String[] h = mac.split(":"); if (h.length != 6) throw new Way.Trouble(T.r("Valore non valido")); Arrays.fill(p, 0, 6, (byte) 255); for (int i = 6; i < p.length; i++) p[i] = (byte) Integer.parseInt(h[i % 6], 16);
    List<InetAddress> to = new ArrayList<>(); to.add(InetAddress.getByAddress(new byte[] { -1, -1, -1, -1 }));
    try { for (InetAddress a : InetAddress.getAllByName(host)) if (a instanceof Inet4Address) { byte[] b = a.getAddress(); b[3] = -1; to.add(InetAddress.getByAddress(b)); break; } } catch (IOException e) { /* il nome si può non trovare a macchina spenta */ }
    IOException bad = null; boolean sent = false;
    // Un pacchetto UDP si può perdere: se ne mandano tre.
    try (DatagramSocket s = new DatagramSocket()) { s.setBroadcast(true); for (int i = 0; i < 3; i++) { if (i > 0) Thread.sleep(120); for (InetAddress a : to) try { s.send(new DatagramPacket(p, p.length, a, port)); sent = true; } catch (IOException e) { bad = e; } } } catch (InterruptedException e) { /* basta quello già partito */ }
    if (!sent) throw new Way.Trouble(T.r("Il segnale non è partito: {0}", bad == null ? "?" : bad.getMessage()));
  }
}
