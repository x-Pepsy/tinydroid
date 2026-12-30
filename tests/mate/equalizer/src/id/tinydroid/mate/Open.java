package id.tinydroid.mate;

import android.content.*;
import android.util.Log;

/** For everybody: the player may send to it. It also takes what the test wants the service to do. */
public class Open extends BroadcastReceiver {
    @Override public void onReceive(Context c, Intent i) {
        Log.i("Equalizer", "manifest heard " + i.getAction() + " " + i.getStringExtra("do"));
        if (i.hasExtra("do")) c.startService(new Intent(c, Ear.class).setAction(i.getStringExtra("do")));
    }
}
