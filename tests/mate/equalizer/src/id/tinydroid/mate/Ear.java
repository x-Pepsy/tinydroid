package id.tinydroid.mate;

import android.app.*;
import android.content.*;
import android.media.*;
import android.media.audiofx.*;
import android.os.*;
import android.util.Log;
import java.io.File;
import java.io.FileOutputStream;

/** Waits for a player that says which session it has, and puts an equalizer on that. */
public class Ear extends Service {
    static String said = "no player yet";
    private Equalizer e;
    private int beats;
    private final AudioFocusRequest word = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT).setOnAudioFocusChangeListener(x -> Log.i("Equalizer", "focus " + x)).build();
    private final BroadcastReceiver hears = new BroadcastReceiver() {
        @Override public void onReceive(Context c, Intent i) {
            int s = i.getIntExtra(AudioEffect.EXTRA_AUDIO_SESSION, -1);
            Log.i("Equalizer", "session " + s + " of " + i.getStringExtra(AudioEffect.EXTRA_PACKAGE_NAME));
            on(s);
        }
    };
    private void on(int s) {
        if (e != null) e.release();
        e = new Equalizer(0, s);
        // 910 Hz
        e.setBandLevel((short) 2, (short) 1200);
        e.setEnabled(true);
        say("on for session " + s);
    }
    @Override public void onCreate() {
        getSystemService(NotificationManager.class).createNotificationChannel(new NotificationChannel("ear", "Equalizer", NotificationManager.IMPORTANCE_LOW));
        registerReceiver(hears, new IntentFilter(AudioEffect.ACTION_OPEN_AUDIO_EFFECT_CONTROL_SESSION));
        say(said);
        Handler h = new Handler();
        h.postDelayed(new Runnable() { @Override public void run() {
            // an app writes while it is not to be seen, too: into its own files, and not into those of the device
            try (FileOutputStream o = new FileOutputStream(new File(getFilesDir(), "beats"))) { o.write(("" + ++beats).getBytes()); } catch (java.io.IOException x) { Log.e("Equalizer", "beats", x); }
            h.postDelayed(this, 500);
        } }, 500);
    }
    @Override public int onStartCommand(Intent i, int f, int id) {
        String a = i == null || i.getAction() == null ? "" : i.getAction();
        Log.i("Equalizer", "command " + a);
        if (a.equals("switch") && e != null) { e.setEnabled(!e.getEnabled()); say((e.getEnabled() ? "on" : "off") + ", switched"); }
        // for everything that one hears
        if (a.equals("all")) on(0);
        // what an app must not do from where it is: nobody has touched it
        if (a.equals("push")) startActivity(new Intent(this, Knobs.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
        if (a.equals("fall")) throw new IllegalStateException("as the test wants it");
        AudioManager m = getSystemService(AudioManager.class);
        if (a.equals("loud")) { m.setStreamVolume(AudioManager.STREAM_MUSIC, 6, 0); Log.i("Equalizer", "volume " + m.getStreamVolume(AudioManager.STREAM_MUSIC)); }
        if (a.equals("word")) m.requestAudioFocus(word);
        if (a.equals("done")) m.abandonAudioFocusRequest(word);
        if (a.equals("end")) { stopForeground(true); stopSelf(); }
        return START_NOT_STICKY;
    }
    private void say(String s) {
        said = s;
        PendingIntent page = PendingIntent.getActivity(this, 1, new Intent(this, Knobs.class).putExtra("from", "the notification"), PendingIntent.FLAG_UPDATE_CURRENT), sw = PendingIntent.getService(this, 2, new Intent(this, Ear.class).setAction("switch"), 0);
        startForeground(7, new Notification.Builder(this, "ear").setSmallIcon(android.R.drawable.ic_lock_silent_mode_off).setContentTitle("Equalizer").setContentText(s).setContentIntent(page).addAction(new Notification.Action.Builder(null, "Switch", sw).build()).build());
    }
    @Override public void onDestroy() { unregisterReceiver(hears); if (e != null) e.release(); Log.i("Equalizer", "service ends"); }
    @Override public IBinder onBind(Intent i) { return null; }
}
