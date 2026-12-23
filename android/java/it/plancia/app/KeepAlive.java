package it.plancia.app;

import android.app.*;
import android.content.*;
import android.content.pm.ServiceInfo;
import android.os.*;

/** Tiene vive le sessioni quando si passa a un'altra app. Esiste solo finché c'è una sessione aperta. */
public class KeepAlive extends Service {
  static void set(Context c, int n) {
    Intent i = new Intent(c, KeepAlive.class).putExtra("n", n);
    try { if (n > 0) c.startForegroundService(i); else c.stopService(i); } catch (RuntimeException e) { /* avvio negato in secondo piano: la sessione resta comunque aperta */ }
  }
  @Override public int onStartCommand(Intent in, int f, int id) {
    int n = in == null ? 0 : in.getIntExtra("n", 0);
    getSystemService(NotificationManager.class).createNotificationChannel(new NotificationChannel("ssh", T.r("Sessioni aperte"), NotificationManager.IMPORTANCE_LOW));
    Notification x = new Notification.Builder(this, "ssh").setSmallIcon(R.drawable.segno).setContentTitle(n == 1 ? T.r("1 sessione aperta") : T.r("{0} sessioni aperte", n)).setOngoing(true)
      .setContentIntent(PendingIntent.getActivity(this, 0, new Intent(this, MainActivity.class), PendingIntent.FLAG_IMMUTABLE)).build();
    if (Build.VERSION.SDK_INT >= 34) startForeground(1, x, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE); else startForeground(1, x);
    if (n == 0) stopSelf();
    return START_NOT_STICKY;
  }
  @Override public IBinder onBind(Intent i) { return null; }
}
