import it.plancia.app.*;
import java.nio.charset.StandardCharsets;
import java.util.*;

/** Motore RDP del telefono contro un Windows vero: TLS di Windows, poi primo scambio NLA. Uso: java RdpProva host porta */
public class RdpProva {
  public static void main(String[] a) throws Exception {
    Rdp r = new Rdp(new Ssh.Ui() {
      public String known(String l) { return null; }
      public boolean trust(String l, String k, String now) { System.out.println("  certificato " + l + " " + now); return true; }
      public String[] ask(String t, String x, String[] l, boolean[] s) { return null; }
      public void data(String t) { }
      public void closed(String w) { }
    }, new ArrayList<Ssh.Hop>(), null);
    // Primo messaggio NLA identico a quello di IronRDP.
    HexFormat h = HexFormat.of(); r.open(a[0], Integer.parseInt(a[1]), h.parseHex("030000130ee000000000000100080003000000"), false);
    r.write(h.parseHex("3037a003020106a130302e302ca02a0428" + "4e544c4d5353500001000000b78208e2000000002800000000000000280000000a0063450000000f")); byte[] n = r.next(); r.close();
    if (!new String(n, StandardCharsets.ISO_8859_1).contains("NTLMSSP\0\2")) { System.out.println("FALLITO: risposta NLA non riconosciuta, " + n.length + " byte, " + r.version + ", risposta X.224 " + h.formatHex(r.answer) + "," + r.why); System.exit(1); }
    System.out.println("  ok  motore RDP del telefono: TLS e primo scambio NLA con Windows vero (" + n.length + " byte, " + r.version + ")"); System.exit(0);
  }
}
