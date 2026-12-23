package it.plancia.app;

import com.jcraft.jsch.*;
import java.io.*;
import java.util.*;

/** Archivio remoto: SFTP, FTP o S3. Una operazione alla volta. Non sovrascrive mai un file che c'è già. */
public abstract class Files {
  public static final class Entry { public String name = ""; public boolean dir, link; public long size, mtime; }
  /** Avanzamento di un trasferimento; false = l'utente ha annullato. */
  public interface Progress { boolean at(long done); }
  public abstract String home() throws IOException;
  public abstract List<Entry> list(String dir) throws IOException;
  /** Il file o la cartella, oppure null se non c'è. */
  public abstract Entry stat(String f) throws IOException;
  public abstract void get(String f, OutputStream to, Progress p) throws IOException;
  abstract void send(String f, InputStream from, long size, Progress p) throws IOException;
  public abstract void mkdir(String d) throws IOException;
  abstract void move(String a, String b) throws IOException;
  public abstract void remove(String f, boolean dir) throws IOException;
  public abstract void close();

  static Way.Trouble missing() { return new Way.Trouble(T.r("File o cartella non trovati")); }
  static Way.Trouble lost() { return new Way.Trouble(T.r("Connessione interrotta")); }
  static Way.Trouble notEmpty() { return new Way.Trouble(T.r("La cartella non è vuota")); }
  static Way.Trouble cancelled() { return new Way.Trouble(T.r("Annullato")); }
  static String base(String f) { String t = f.replaceAll("/+$", ""); return t.substring(t.lastIndexOf('/') + 1); }
  static String up(String f) { String t = f.replaceAll("/+$", ""); int i = t.lastIndexOf('/'); return i <= 0 ? "/" : t.substring(0, i); }
  private void free(String f) throws IOException { if (stat(f) != null) throw new Way.Trouble(T.r("Esiste già un elemento con questo nome")); }
  public final void put(String f, InputStream from, long size, Progress p) throws IOException {
    free(f); try { send(f, from, size, p); } catch (IOException e) { try { remove(f, false); } catch (IOException x) { /* non era ancora nato, o non c'è più rete */ } throw e; }
  }
  public final void rename(String a, String b) throws IOException { free(b); move(a, b); }
  static long copy(InputStream in, OutputStream out, Progress p) throws IOException {
    byte[] b = new byte[65536]; long all = 0; for (int n; (n = in.read(b)) >= 0; ) { out.write(b, 0, n); all += n; if (!p.at(all)) throw cancelled(); } out.flush(); return all;
  }

  /** File via SSH. I nomi si proteggono sempre: per questa libreria "*" e "?" indicherebbero più file insieme. */
  public static final class Sftp extends Files {
    private final Ssh ssh; private ChannelSftp c;
    public Sftp(Ssh.Ui ui, List<Ssh.Hop> hops, Vpn.Profile vpn) throws IOException { ssh = new Ssh(ui, vpn); ssh.join(hops); try { c = ssh.sftp(); } catch (IOException e) { ssh.close(); throw e; } }
    private static String q(String p) { return p.replaceAll("([\\\\*?])", "\\\\$1"); }
    private ChannelSftp c() throws IOException { if (c.isClosed() || !c.isConnected()) { if (!ssh.alive()) throw lost(); c = ssh.sftp(); } return c; }
    private IOException why(Exception e) {
      if (e instanceof Way.Trouble) return (IOException) e; if (!ssh.alive()) return lost(); int id = e instanceof SftpException ? ((SftpException) e).id : -1; String m = String.valueOf(e.getMessage());
      return id == ChannelSftp.SSH_FX_NO_SUCH_FILE ? missing() : id == ChannelSftp.SSH_FX_PERMISSION_DENIED ? new Way.Trouble(T.r("Permesso negato")) : new Way.Trouble(T.r("Il server risponde: {0}", m));
    }
    private static Entry entry(String name, SftpATTRS a) { Entry e = new Entry(); e.name = name; e.dir = a.isDir(); e.link = a.isLink(); e.size = a.getSize(); e.mtime = a.getMTime() & 0xffffffffL; return e; }
    public String home() throws IOException { try { return c().getHome(); } catch (SftpException e) { throw why(e); } }
    public List<Entry> list(String dir) throws IOException {
      try {
        List<Entry> l = new ArrayList<>(); for (Object o : c().ls(q(dir))) { ChannelSftp.LsEntry x = (ChannelSftp.LsEntry) o; l.add(entry(x.getFilename(), x.getAttrs())); }
        // Un collegamento a una cartella si apre come una cartella.
        for (Entry e : l) if (e.link) try { SftpATTRS a = c().stat(q((dir.endsWith("/") ? dir : dir + "/") + e.name)); e.dir = a.isDir(); e.size = a.getSize(); } catch (SftpException x) { /* punta a qualcosa che non c'è */ } return l;
      } catch (SftpException e) { throw why(e); }
    }
    public Entry stat(String f) throws IOException { try { return entry(base(f), c().lstat(q(f))); } catch (SftpException e) { if (e.id == ChannelSftp.SSH_FX_NO_SUCH_FILE) return null; throw why(e); } }
    public void get(String f, OutputStream to, Progress p) throws IOException { try (InputStream i = c().get(q(f))) { copy(i, to, p); } catch (SftpException | IOException e) { c.disconnect(); throw why(e); } }
    void send(String f, InputStream from, long size, Progress p) throws IOException { try (OutputStream o = c().put(q(f), ChannelSftp.OVERWRITE)) { copy(from, o, p); } catch (SftpException | IOException e) { c.disconnect(); throw why(e); } }
    // Qui la libreria non interpreta il nome, quindi va dato com'è.
    public void mkdir(String d) throws IOException { try { c().mkdir(d); } catch (SftpException e) { throw why(e); } }
    void move(String a, String b) throws IOException { try { c().rename(q(a), q(b)); } catch (SftpException e) { throw why(e); } }
    public void remove(String f, boolean dir) throws IOException { try { if (dir) c().rmdir(q(f)); else c().rm(q(f)); } catch (SftpException e) { if (dir && e.id == ChannelSftp.SSH_FX_FAILURE) throw notEmpty(); throw why(e); } }
    public void close() { ssh.close(); }
  }
}
