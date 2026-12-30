package id.tinydroid.mate;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.util.Log;
import android.widget.TextView;

/** An equalizer as they are made: its page starts a service that its user sees, and that one waits for players. (tests/mate.py) */
public class Knobs extends Activity {
    /** How often this process has made the page */
    private static int made;
    private TextView t;
    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        Log.i("Equalizer", "page made " + ++made);
        t = new TextView(this); t.setTextSize(28); t.setPadding(40, 200, 40, 40);
        setContentView(t);
        startForegroundService(new Intent(this, Ear.class));
        if (made == 1) getContentResolver().registerContentObserver(android.provider.Settings.Global.getUriFor("mate"), false, new android.database.ContentObserver(new android.os.Handler()) { @Override public void onChange(boolean self) { Log.i("Equalizer", "setting " + android.provider.Settings.Global.getString(getApplicationContext().getContentResolver(), "mate")); } });
    }
    @Override protected void onNewIntent(Intent i) { Log.i("Equalizer", "new intent " + i.getStringExtra("from")); }
    @Override protected void onResume() { super.onResume(); t.setText("Equalizer\n" + Ear.said); Log.i("Equalizer", "in front, " + Ear.said); }
    @Override protected void onStop() { super.onStop(); Log.i("Equalizer", "stopped"); }
}
