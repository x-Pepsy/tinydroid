package tinydroid;

import android.app.Notification;
import android.content.*;
import android.content.pm.ApplicationInfo;
import android.graphics.*;
import android.graphics.drawable.*;
import android.os.*;
import android.service.notification.StatusBarNotification;
import android.util.Log;
import java.io.File;
import java.util.ArrayList;
import java.util.List;
import java.util.TreeMap;

import static tinydroid.Sys.tr;

/**
 * The other apps that are open. Each has a window and a process of its own (host/src/apps.rs), and the home screen has one, too. They know of each other what apps on a phone do: broadcasts
 * arrive, the notifications of all of them are in the bar and can be tapped, the volume and who has the word is one thing for all, and what somebody has chosen for the device counts everywhere at
 * once. An app does not see what another one shows, has or writes, and nothing here is for a program or a shell to use. Without windows of their own (another system, a script) an app takes the
 * place of the one before, and there is nobody else.
 */
final class Mate {
    /** Has this device a process for each app? */
    static native boolean on();
    /** Which one is this? 0: the home screen */
    static native int slot();
    /** `to`: which one, or -1 for all */
    private static native boolean tell(int to, byte[] b);
    /** Four bytes for whom it is from, and what he has said */
    private static native byte[] next();
    private static native boolean there(String pkg);
    /** Everybody else, a line with number and package for each */
    private static native String who();
    private static native boolean claim(boolean on);

    private static final class One { String pkg = "", file = ""; List<StatusBarNotification> notes = new ArrayList<>(); }
    private static final TreeMap<Integer, One> all = new TreeMap<>();
    private static boolean asked;
    /** (what an app says while it opens is for those, too, who have not been greeted yet) */
    private static TreeMap<Integer, One> all() {
        synchronized (all) {
            if (!asked && (asked = true)) for (String s : who().split("\n")) { int i = s.indexOf(' '); if (i > 0) { One o = new One(); o.pkg = s.substring(i + 1); all.put(Integer.parseInt(s.substring(0, i)), o); } }
            return all;
        }
    }
    private static String pkg(int slot) { synchronized (all) { One o = all().get(slot); return o == null ? "" : o.pkg; } }

    private static final int HELLO = 1, NEWS = 2, NOTES = 3, TAP = 4, SWEPT = 5, LOUD = 6, ASKS = 7, DONE = 8, WROTE = 9, APP = 10, ALL = -1;
    private interface Fill { void in(Parcel p); }
    private static boolean say(int to, int what, Fill f) {
        synchronized (all) { if (to == ALL ? all().isEmpty() : !all().containsKey(to)) return false; }
        Parcel p = Parcel.obtain();
        try { p.writeInt(what); f.in(p); return tell(to, p.marshall()); } catch (RuntimeException e) { Log.w("tinydroid", "to another app", e); return false; } finally { p.recycle(); }
    }
    /** From the host, on the main thread */
    static void host(String s) {
        String[] w = s.split(" ", 3);
        switch (w[0]) {
            case "there": {
                int n = Integer.parseInt(w[1]);
                One o = new One();
                o.pkg = w.length > 2 ? w[2] : "";
                synchronized (all) { all().put(n, o); }
                ApplicationInfo a = Pm.get().app.applicationInfo;
                say(n, HELLO, p -> { p.writeString(Pm.get().home() ? "" : Boot.file); p.writeString(a.sourceDir); });
                if (!Notes.shown().isEmpty()) notes();
                Loud.get().hello(n);
                return;
            }
            case "gone": {
                int n = Integer.parseInt(w[1]);
                One o;
                synchronized (all) { o = all().remove(n); }
                Loud.get().gone(n);
                if (o != null && !o.notes.isEmpty()) Notes.redraw();
                // the home screen says how much memory it took
                if (Pm.get().home()) Apps.turn++;
                return;
            }
            case "word": for (byte[] b; (b = next()) != null; ) { Parcel p = Parcel.obtain(); try { p.unmarshall(b, 0, b.length); p.setDataPosition(0); int from = p.readInt(); heard(from, p); } catch (RuntimeException e) { Log.w("tinydroid", "from another app", e); } finally { p.recycle(); } } return;
            // somebody has clicked it on the home screen, or another app wants something from it
            case "come": Atm.get().front(s.length() > 5 ? s.substring(5) : ""); return;
            // its window was small, and is there again
            case "back": Atm.get().front(""); return;
            case "bring": bring(s.substring(6)); return;
        }
    }
    /** A file that the program was started with, or that somebody has dropped: the home screen looks into it first, then it opens. */
    private static void bring(String file) {
        new Thread(() -> {
            File f = new File(file);
            boolean is = f.exists();
            Apps.App a = Apps.load(f);
            if (a == null) a = Apps.add(file);
            Apps.turn++;
            if (a != null) { Sys.host("open " + a.file); return; }
            Sys.host("front");
            if (!is) Sys.host("toast 9000 " + tr("{0} is no longer in the storage folder. Install the app again.", f.getName())); else if (f.exists()) Sys.host("toast 6000 " + tr("This APK can't be read"));
        }, "installer").start();
    }
    /** This app cannot open: the home screen says why, and there is no window for it. */
    static void no(String why) { Sys.host("why " + why); while (true) SystemClock.sleep(1000); }

    private static void heard(int from, Parcel p) {
        switch (p.readInt()) {
            case HELLO: {
                String file = p.readString(), dir = p.readString();
                // the names that it has for its own files, for the pictures in its notifications
                if (!file.isEmpty() && dir != null && !new File(dir).exists()) Sys.named(dir, file);
                return;
            }
            case NEWS: {
                String type = p.readString();
                String[] perms = p.createStringArray();
                Intent i = intent(p);
                if (i != null) Am.get().far(i, type, perms, pkg(from));
                return;
            }
            case NOTES: read(from, p); return;
            case TAP: { int n = p.readInt(), k = p.readInt(), code = p.readInt(); tapped(n, k, code, p.readInt() == 0 ? null : intent(p)); return; }
            case SWEPT: { String tag = p.readString(); Notes.remove(tag, p.readInt(), false); return; }
            case LOUD: Loud.get().heard(p.readInt(), p.readInt(), p.readInt()); return;
            case ASKS: Loud.get().asked(from, p.readString(), p.readInt(), p.readInt(), p.readLong()); return;
            case DONE: Loud.get().done(from, p.readString()); return;
            case WROTE: heardOf(p.readString()); return;
            case APP: { String act = p.readString(), pkg = p.readString(); boolean again = p.readInt() != 0; Apps.turn++; Pm.get().changed(pkg); Am.get().news(act, pkg, again); return; }
        }
    }

    // ---- files that all of them have in common ----
    /** To read one, change something and write it back is one thing, for all apps that are open: two who do so at the same time would each lose what the other one has said. */
    static void alone(Runnable r) {
        boolean y = false;
        if (on()) for (int i = 0; i < 2000 && !(y = claim(true)); i++) SystemClock.sleep(1);
        try { r.run(); } finally { if (y) claim(false); }
    }
    /** This one was written (its name in /data/system): whoever keeps in mind what is in it reads it again. */
    static void wrote(String name) { say(ALL, WROTE, p -> p.writeString(name)); }
    private static void heardOf(String name) {
        String me = Pm.get().app.packageName;
        switch (name) {
            case "prefs": Prefs.anew(); return;
            case "settings": Settings.get().anew(); return;
            case "appops": Ops.get().anew(); return;
            case "clip": ((Misc.Clip) Services.get("clipboard")).anew(); return;
            case "accounts": Accounts.anew(); return;
        }
        if (name.equals("keys/" + me)) Sys.host("keys");
        if (name.equals("grants/" + me)) { java.util.Set<String> g = Pm.grants(me); synchronized (Pm.GRANTS) { Pm.granted.retainAll(g); Pm.granted.addAll(g); } }
    }
    /** An app has come or gone. */
    static void app(String act, String pkg, boolean again) { say(ALL, APP, p -> { p.writeString(act); p.writeString(pkg); p.writeInt(again ? 1 : 0); }); }

    // ---- broadcasts ----
    /** An intent for the other process. Nothing in it can be alive there: an object that one could call comes as one that does nothing. False: it cannot be written. */
    private static boolean put(Parcel p, Intent i) {
        Parcel q = Parcel.obtain();
        try {
            i.writeToParcel(q, 0);
            Object[] live = Sys.seal(q);
            if (live == null) return false;
            p.writeInt(live.length); p.writeByteArray(q.marshall());
            return true;
        } finally { q.recycle(); }
    }
    private static Intent intent(Parcel p) {
        Object[] live = new Object[p.readInt()];
        for (int k = 0; k < live.length; k++) live[k] = new Binder();
        byte[] b = p.createByteArray();
        if (b == null) return null;
        Parcel q = Parcel.obtain();
        q.unmarshall(b, 0, b.length); Sys.unseal(q, live); q.setDataPosition(0);
        Intent i = Intent.CREATOR.createFromParcel(q);
        q.recycle();
        return i;
    }
    /** The app has sent this: whom does it concern besides? */
    static void news(Intent i, String type, String[] perms) {
        String to = i.getComponent() != null ? i.getComponent().getPackageName() : i.getPackage();
        int n = ALL;
        if (to != null) synchronized (all) { n = -2; for (java.util.Map.Entry<Integer, One> e : all().entrySet()) if (e.getValue().pkg.equals(to)) n = e.getKey(); }
        if (n < ALL) return;
        say(n, NEWS, p -> {
            p.writeString(type); p.writeStringArray(perms);
            int at = p.dataPosition();
            if (put(p, i)) return;
            // (an open file is in it)
            p.setDataPosition(at);
            put(p, new Intent(i).replaceExtras((Bundle) null));
        });
    }

    // ---- notifications: those of all apps are in one list ----
    static List<StatusBarNotification> notes(List<StatusBarNotification> own) { synchronized (all) { if (all.isEmpty()) return own; ArrayList<StatusBarNotification> l = new ArrayList<>(); for (One o : all.values()) l.addAll(o.notes); l.addAll(own); return l; } }
    /** What can be touched in those that were told last, and which time that was */
    private static final ArrayList<Object> live = new ArrayList<>();
    private static int time;
    /** Tell the others what this one shows. */
    static void notes() {
        List<StatusBarNotification> l = Notes.shown();
        say(ALL, NOTES, p -> {
            synchronized (live) {
                live.clear();
                p.writeInt(++time); p.writeInt(l.size());
                for (StatusBarNotification s : l) {
                    Notification n = s.getNotification().clone();
                    n.setSmallIcon(drawn(n.getSmallIcon()));
                    Parcel q = Parcel.obtain();
                    try {
                        as(s, n).writeToParcel(q, 0);
                        Object[] o = Sys.seal(q);
                        if (o == null) {
                            // a picture in it is an open file: what it says comes without that
                            q.setDataSize(0); q.setDataPosition(0);
                            Notification m = new Notification();
                            m.flags = n.flags; m.when = n.when; m.contentIntent = n.contentIntent; m.deleteIntent = n.deleteIntent; m.actions = n.actions; m.color = n.color;
                            m.setSmallIcon(n.getSmallIcon());
                            for (String k : new String[] { Notification.EXTRA_TITLE, Notification.EXTRA_TEXT, Notification.EXTRA_SUB_TEXT, Notification.EXTRA_BIG_TEXT }) m.extras.putCharSequence(k, n.extras.getCharSequence(k));
                            as(s, m).writeToParcel(q, 0);
                            o = Sys.seal(q);
                        }
                        p.writeInt(o == null ? -1 : o.length);
                        if (o == null) continue;
                        // of the live ones: is it a pending intent, and what for?
                        for (Object x : o) { p.writeInt(x instanceof Am.Pending ? ((Am.Pending) x).type : 0); live.add(x); }
                        p.writeByteArray(q.marshall());
                    } finally { q.recycle(); }
                }
            }
        });
    }
    private static StatusBarNotification as(StatusBarNotification s, Notification n) { return new StatusBarNotification(s.getPackageName(), s.getOpPkg(), s.getId(), s.getTag(), s.getUid(), s.getInitialPid(), n, s.getUser(), null, s.getPostTime()); }
    /** An app does not see which others there are, so it cannot look into them for an icon either: it gets the picture. */
    private static Icon drawn(Icon i) {
        if (i == null || i.getType() != Icon.TYPE_RESOURCE) return i;
        try {
            Drawable d = i.loadDrawable(android.app.ActivityThread.currentApplication());
            if (d == null) return i;
            Bitmap b = Bitmap.createBitmap(48, 48, Bitmap.Config.ARGB_8888);
            d.setBounds(0, 0, 48, 48);
            d.draw(new Canvas(b));
            // (as a file: what a parcel says about a picture of its own does not leave the process)
            java.io.ByteArrayOutputStream o = new java.io.ByteArrayOutputStream();
            b.compress(Bitmap.CompressFormat.PNG, 100, o);
            return Icon.createWithData(o.toByteArray(), 0, o.size());
        } catch (RuntimeException e) { return i; }
    }
    private static void read(int from, Parcel p) {
        ArrayList<StatusBarNotification> l = new ArrayList<>();
        int at = 0, when = p.readInt();
        for (int n = p.readInt(); n > 0; n--) {
            int k = p.readInt();
            if (k < 0) continue;
            Object[] o = new Object[k];
            for (int i = 0; i < k; i++, at++) { int type = p.readInt(); o[i] = type == 0 ? new Binder() : new Far(from, when, at, type); }
            byte[] b = p.createByteArray();
            Parcel q = Parcel.obtain();
            try {
                q.unmarshall(b, 0, b.length); Sys.unseal(q, o); q.setDataPosition(0);
                StatusBarNotification s = new StatusBarNotification(q);
                l.add(s);
            } catch (RuntimeException e) { Log.w("tinydroid", "notification of another app: " + e); } finally { q.recycle(); }
        }
        synchronized (all) { One o = all.get(from); if (o == null) return; o.notes = l; }
        Notes.redraw();
    }
    /** One of another app is swept away. False: it is none of those. */
    static boolean swept(StatusBarNotification s) {
        int n = 0;
        boolean any = false;
        synchronized (all) { for (java.util.Map.Entry<Integer, One> e : all.entrySet()) if (e.getValue().notes.remove(s)) { n = e.getKey(); any = true; } }
        if (any) say(n, SWEPT, p -> { p.writeString(s.getTag()); p.writeInt(s.getId()); });
        return any;
    }
    /** A pending intent of another app: it is sent there. */
    static final class Far extends IIntentSender.Stub {
        final int slot, time, at, type;
        Far(int slot, int time, int at, int type) { this.slot = slot; this.time = time; this.at = at; this.type = type; }
        String pkg() { return Mate.pkg(slot); }
        public void send(int code, Intent fill, String t, IBinder wl, IIntentReceiver done, String perm, Bundle opts) { fire(code, fill); }
        int fire(int code, Intent fill) {
            // (Windows lets a window come to the front only if whoever is there says so)
            Sys.host("yield");
            return say(slot, TAP, p -> { p.writeInt(time); p.writeInt(at); p.writeInt(code); p.writeInt(fill == null ? 0 : 1); if (fill != null && !put(p, fill)) put(p, new Intent()); }) ? 0 : -96;
        }
    }
    private static void tapped(int when, int at, int code, Intent fill) {
        Object o;
        synchronized (live) { o = when == time && at >= 0 && at < live.size() ? live.get(at) : null; }
        if (!(o instanceof Am.Pending)) return;
        may = SystemClock.uptimeMillis() + SOON;
        ((Am.Pending) o).fire(code, fill, null, 0, null, 0, 0, null);
    }
    /** Until when a page that this app opens brings its window to the front: for a moment after its user has touched its notification in another one, as on a phone */
    private static volatile long may;
    private static final int SOON = 10_000;
    /** Has somebody just done that? Then the window comes, once. */
    static boolean rise() { if (SystemClock.uptimeMillis() >= may) return false; may = 0; Sys.host("rise"); return true; }

    /** The files of an app are about to change, or it is to stop: if it is open, it ends first. */
    static void end(String p) {
        if (!on() || !there(p)) return;
        Sys.host("mate end " + p);
        for (int i = 0; i < 500 && there(p); i++) SystemClock.sleep(10);
    }

    // ---- sound ----
    /** This app has set the volume. */
    static void loud(int kind, int step, int old) { say(ALL, LOUD, p -> { p.writeInt(kind); p.writeInt(step); p.writeInt(old); }); }
    /** Somebody in this app has the word now, since `at`; the others: `loss` is what they hear about it */
    static void asks(int to, String id, int gain, int loss, long at) { say(to, ASKS, p -> { p.writeString(id); p.writeInt(gain); p.writeInt(loss); p.writeLong(at); }); }
    static void done(String id) { say(ALL, DONE, p -> p.writeString(id)); }
}
