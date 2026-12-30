package id.tinydroid.mate;

import android.app.*;
import android.content.Intent;
import android.os.IBinder;

public class Song extends Service {
    @Override public int onStartCommand(Intent i, int f, int id) {
        getSystemService(NotificationManager.class).createNotificationChannel(new NotificationChannel("song", "Song", NotificationManager.IMPORTANCE_LOW));
        startForeground(1, new Notification.Builder(this, "song").setSmallIcon(android.R.drawable.ic_media_play).setContentTitle("A tone of 910 Hz").setContentText("Player").build());
        return START_NOT_STICKY;
    }
    @Override public IBinder onBind(Intent i) { return null; }
}
