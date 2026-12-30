package id.tinydroid.mate;

import android.content.*;
import android.util.Log;

/** Only for the app itself: nobody else gets here. */
public class Shut extends BroadcastReceiver { @Override public void onReceive(Context c, Intent i) { Log.e("Equalizer", "WRONG: not exported, and heard " + i.getAction()); } }
