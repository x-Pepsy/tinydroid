// Some texts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.content.Intent;
import android.media.*;
import android.media.audiopolicy.IAudioPolicyCallback;
import android.os.*;
import java.io.File;
import java.util.ArrayList;

import static tinydroid.Sys.tr;

/** How loud each kind of sound is, and who in the app has the word. The numbers lie in a file that the mixer reads as well (core/src/fw/audio.rs): they stay when another app comes. */
public abstract class Loud extends IAudioService.Stub {
    private static final File FILE = new File("/data/system/volume");
    /** Steps of each kind: calls, system, bell, music, alarm, notifications, Bluetooth calls, enforced, tones, speech, accessibility, assistant */
    private static final int[] MOST = { 5, 7, 7, 15, 7, 7, 15, 7, 15, 15, 15, 15 };
    /** Which of them go together on a phone */
    private static final int[] WITH = { 0, 2, 2, 3, 4, 2, 6, 2, 2, 3, 10, 3 };
    /** Steps, below 0 for one that is mute and was this loud before */
    private int[] now;

    static Loud get() { return (Loud) Services.get("audio"); }
    private synchronized int[] now() {
        if (now != null) return now;
        int[] n = MOST.clone();
        if (FILE.exists()) try { String[] w = Apps.read(FILE).trim().split(" "); for (int i = 0; i < n.length; i++) n[i] = Math.max(-MOST[i], Math.min(MOST[i], Integer.parseInt(w[i]))); } catch (java.io.IOException | RuntimeException e) { n = MOST.clone(); }
        return now = n;
    }
    private static int kind(int stream) {
        if (stream == AudioManager.USE_DEFAULT_STREAM_TYPE) return AudioManager.STREAM_MUSIC;
        if (stream < 0 || stream >= MOST.length) throw new IllegalArgumentException("Bad stream type " + stream);
        return WITH[stream];
    }
    private synchronized void put(int stream, int step, int flags) {
        int k = kind(stream), to = Math.max(-MOST[k], Math.min(MOST[k], step));
        Mate.alone(() -> set(k, to));
        if ((flags & AudioManager.FLAG_SHOW_UI) != 0) Sys.host("toast 1200 " + tr("Volume {0}%", Math.max(0, to) * 100 / MOST[k]));
    }
    private void set(int k, int step) {
        // (another app may have set another kind)
        if (Mate.on()) now = null;
        int old = Math.max(0, now()[k]);
        if (now[k] != step) {
            now[k] = step;
            StringBuilder s = new StringBuilder();
            // the mixer finds every kind of sound under its own number
            for (int i = 0; i < now.length; i++) { int n = now[WITH[i]], m = MOST[WITH[i]]; s.append(i == 0 ? "" : " ").append(WITH[i] == i ? n : n * MOST[i] / m); }
            Apps.write(FILE, s.toString().getBytes());
            Mate.loud(k, step, old);
            told(k, step, old);
        }
    }
    private void told(int k, int step, int old) {
        Sys.loud();
        Am am = Am.get();
        if (am.app != null) am.tell(new Intent("android.media.VOLUME_CHANGED_ACTION").putExtra("android.media.EXTRA_VOLUME_STREAM_TYPE", k).putExtra("android.media.EXTRA_VOLUME_STREAM_TYPE_ALIAS", k).putExtra("android.media.EXTRA_VOLUME_STREAM_VALUE", Math.max(0, step)).putExtra("android.media.EXTRA_PREV_VOLUME_STREAM_VALUE", old));
    }
    /** Another app has set it, and written it down. */
    synchronized void heard(int k, int step, int old) { now = null; told(k, step, old); }
    private int least(int k) { return k == AudioManager.STREAM_VOICE_CALL || k == AudioManager.STREAM_ALARM || k == AudioManager.STREAM_ACCESSIBILITY ? 1 : 0; }

    public int getStreamMaxVolume(int s) { return MOST[kind(s)]; }
    public int getStreamMinVolume(int s) { return least(kind(s)); }
    public synchronized int getStreamVolume(int s) { return Math.max(0, now()[kind(s)]); }
    public synchronized int getLastAudibleStreamVolume(int s) { return Math.abs(now()[kind(s)]); }
    public synchronized boolean isStreamMute(int s) { return now()[kind(s)] < 0; }
    public void setStreamVolume(int s, int step, int flags, String pkg) { put(s, Math.max(least(kind(s)), step), flags); }
    public synchronized void adjustStreamVolume(int s, int way, int flags, String pkg) {
        int n = now()[kind(s)];
        switch (way) {
            case AudioManager.ADJUST_MUTE: n = -Math.abs(n); break;
            case AudioManager.ADJUST_UNMUTE: n = Math.abs(n); break;
            case AudioManager.ADJUST_TOGGLE_MUTE: n = -n; break;
            // louder than nothing is a little
            default: n = Math.max(least(kind(s)), way > 0 ? Math.abs(n) + 1 : way < 0 ? Math.max(0, n) - 1 : n);
        }
        put(s, n, flags);
    }
    public void adjustSuggestedStreamVolume(int way, int s, int flags, String pkg, String who) { adjustStreamVolume(s, way, flags, pkg); }
    /** The keys at the side of a phone */
    boolean key(android.view.KeyEvent e, int stream) {
        int way = e.getKeyCode() == android.view.KeyEvent.KEYCODE_VOLUME_UP ? 1 : e.getKeyCode() == android.view.KeyEvent.KEYCODE_VOLUME_DOWN ? -1 : e.getKeyCode() == android.view.KeyEvent.KEYCODE_VOLUME_MUTE ? AudioManager.ADJUST_TOGGLE_MUTE : 0;
        if (way == 0) return false;
        if (e.getAction() == android.view.KeyEvent.ACTION_DOWN && (way != AudioManager.ADJUST_TOGGLE_MUTE || e.getRepeatCount() == 0)) adjustStreamVolume(stream, way, AudioManager.FLAG_SHOW_UI, null);
        return true;
    }

    private int ringer = AudioManager.RINGER_MODE_NORMAL, mode = AudioManager.MODE_NORMAL, player = 1;
    private boolean speaker, deaf;
    public int getRingerModeExternal() { return ringer; }
    public int getRingerModeInternal() { return ringer; }
    public void setRingerModeExternal(int m, String who) { ringer = m; }
    public void setRingerModeInternal(int m, String who) { ringer = m; }
    public boolean isValidRingerMode(int m) { return m >= 0 && m <= AudioManager.RINGER_MODE_NORMAL; }
    public int getMode() { return mode; }
    public void setMode(int m, IBinder b, String pkg) { mode = m; }
    public boolean isSpeakerphoneOn() { return speaker; }
    public void setSpeakerphoneOn(IBinder b, boolean on) { speaker = on; }
    public boolean isMicrophoneMuted() { return deaf; }
    public void setMicrophoneMute(boolean on, String pkg, int user) { deaf = on; }
    public int trackPlayer(PlayerBase.PlayerIdCard c) { return player++; }

    // ---- who has the word: the last one who has asked, and the one before when it is done. All apps that are open are in one list, which each of them has ----
    private static class Word { String id; IAudioFocusDispatcher d; int gain, lost, slot; long at; }
    private final ArrayList<Word> words = new ArrayList<>();
    private static void say(Word w, int what) { w.lost = what; if (w.d != null) try { w.d.dispatchAudioFocusChange(what, w.id); } catch (RemoteException e) { } }
    private Word drop(int slot, String id) { for (int i = 0; i < words.size(); i++) if (words.get(i).slot == slot && words.get(i).id.equals(id)) return words.remove(i); return null; }
    private Word top() { return words.isEmpty() ? null : words.get(words.size() - 1); }
    private void take(Word n, int loss) {
        drop(n.slot, n.id);
        for (Word w : new ArrayList<>(words)) {
            // -1 is worse than -2, and -2 than -3
            if (w.lost == 0 || loss > w.lost) say(w, loss);
            if (loss == AudioManager.AUDIOFOCUS_LOSS) words.remove(w);
        }
        words.add(n);
    }
    /** The one who had it before `was` was done has it again. */
    private void back(Word was) { Word t = top(); if (t != null && t != was && t.lost != 0) say(t, 0, t.gain); }
    private static void say(Word w, int lost, int what) { w.lost = lost; if (w.d != null) try { w.d.dispatchAudioFocusChange(what, w.id); } catch (RemoteException e) { } }
    private static Word word(int slot, String id, int gain, long at) { Word n = new Word(); n.slot = slot; n.id = id; n.gain = gain; n.at = at; return n; }
    public synchronized int requestAudioFocus(AudioAttributes a, int gain, IBinder b, IAudioFocusDispatcher d, String id, String pkg, int f, IAudioPolicyCallback cb, int sdk) {
        if (id == null) return AudioManager.AUDIOFOCUS_REQUEST_FAILED;
        Word n = word(Mate.slot(), id, gain, System.currentTimeMillis());
        n.d = d;
        int loss = gain == AudioManager.AUDIOFOCUS_GAIN ? AudioManager.AUDIOFOCUS_LOSS : gain == AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK ? AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK : AudioManager.AUDIOFOCUS_LOSS_TRANSIENT;
        take(n, loss);
        Mate.asks(-1, id, gain, loss, n.at);
        return AudioManager.AUDIOFOCUS_REQUEST_GRANTED;
    }
    public synchronized int abandonAudioFocus(IAudioFocusDispatcher d, String id, AudioAttributes a, String pkg) {
        if (id == null) return AudioManager.AUDIOFOCUS_REQUEST_FAILED;
        done(Mate.slot(), id);
        Mate.done(id);
        return AudioManager.AUDIOFOCUS_REQUEST_GRANTED;
    }
    public synchronized void unregisterAudioFocusClient(String id) { if (drop(Mate.slot(), id) != null) Mate.done(id); }
    /** Another app: somebody there has it now. `loss` 0: he has had it since `at`, and this app hears it only now */
    synchronized void asked(int slot, String id, int gain, int loss, long at) {
        Word n = word(slot, id, gain, at);
        if (loss != 0) { take(n, loss); return; }
        drop(slot, id);
        int i = words.size();
        while (i > 0 && words.get(i - 1).at > at) i--;
        n.lost = i < words.size() ? AudioManager.AUDIOFOCUS_LOSS_TRANSIENT : 0;
        words.add(i, n);
    }
    synchronized void done(int slot, String id) { Word top = top(), w = drop(slot, id); if (w != null && w == top) back(w); }
    /** One that has just opened hears who of this one has asked. */
    synchronized void hello(int slot) { for (Word w : words) if (w.slot == Mate.slot()) Mate.asks(slot, w.id, w.gain, 0, w.at); }
    synchronized void gone(int slot) { Word top = top(); words.removeIf(w -> w.slot == slot); if (top != null && top.slot == slot) back(top); }
    public synchronized int getCurrentAudioFocus() { return words.isEmpty() ? AudioManager.AUDIOFOCUS_NONE : words.get(words.size() - 1).gain; }
}
