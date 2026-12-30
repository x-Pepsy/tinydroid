package id.tinydroid.mate;

import android.app.Activity;
import android.content.*;
import android.media.*;
import android.media.audiofx.AudioEffect;
import android.os.Bundle;
import android.util.Log;
import android.widget.TextView;

/** Plays a tone of 910 Hz and says in which session, as players do. `--ez stay true`: with a service that goes on when this page is gone; `--es send <what>`: something for the equalizer. */
public class Player extends Activity {
    private static Thread plays;
    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        TextView t = new TextView(this); t.setTextSize(28); t.setPadding(40, 200, 40, 40); t.setText("Player");
        setContentView(t);
        Log.i("Player", "page made");
        if (plays == null) {
            AudioTrack a = new AudioTrack.Builder().setAudioFormat(new AudioFormat.Builder().setSampleRate(48000).setEncoding(AudioFormat.ENCODING_PCM_16BIT).setChannelMask(AudioFormat.CHANNEL_OUT_STEREO).build()).setBufferSizeInBytes(48000).build();
            a.play();
            plays = new Thread(() -> { short[] s = new short[4096]; for (long n = 0; ; ) { for (int i = 0; i < s.length; i += 2, n++) s[i] = s[i + 1] = (short) (2000 * Math.sin(n * 2 * Math.PI * 910 / 48000)); a.write(s, 0, s.length); } });
            plays.start();
            session = a.getAudioSessionId();
        }
        getSystemService(AudioManager.class).requestAudioFocus(new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN).setOnAudioFocusChangeListener(x -> Log.i("Player", "focus " + x)).build());
        Log.i("Player", "plays in session " + session);
        sendBroadcast(new Intent(AudioEffect.ACTION_OPEN_AUDIO_EFFECT_CONTROL_SESSION).putExtra(AudioEffect.EXTRA_AUDIO_SESSION, session).putExtra(AudioEffect.EXTRA_PACKAGE_NAME, getPackageName()).putExtra(AudioEffect.EXTRA_CONTENT_TYPE, AudioEffect.CONTENT_TYPE_MUSIC));
        wants(getIntent());
    }
    private static int session;
    @Override protected void onNewIntent(Intent i) { wants(i); }
    private void wants(Intent i) {
        if (i.getBooleanExtra("stay", false)) startForegroundService(new Intent(this, Song.class));
        if (i.hasExtra("send")) sendBroadcast(new Intent("test").setClassName("id.tinydroid.mate.equalizer", "id.tinydroid.mate.Open").putExtra("do", i.getStringExtra("send")));
        if (i.hasExtra("loud")) getSystemService(AudioManager.class).setStreamVolume(AudioManager.STREAM_MUSIC, i.getIntExtra("loud", 0), 0);
        // the files of the other app are none of its business
        java.io.File f = new java.io.File("/data/user/0/id.tinydroid.mate.equalizer/files/beats");
        Log.i("Player", "asked for " + i.getExtras() + ", the other one's file: " + (f.canRead() ? "readable" : "not readable"));
    }
    @Override protected void onResume() { super.onResume(); Log.i("Player", "in front, volume " + getSystemService(AudioManager.class).getStreamVolume(AudioManager.STREAM_MUSIC)); }
}
