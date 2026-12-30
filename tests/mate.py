"""mate.py <tinydroid.exe> <image> <equalizer.apk> <player.apk>: a window for each app, on Windows. An equalizer (tests/mate/equalizer) and a player (tests/mate/player) are open at the same time as
the home screen: each has its window and its process, what one does is heard in the other one, and each ends only when its user closes it. It is still one device: a second one does not start.
The program needs the feature `trace`: with TINYDROID_PCM it writes what one would hear into files, and this looks for the tone in them. KEEP=1: the folder stays. STOP=1: nothing more after the first mistake."""
import ctypes as C, ctypes.wintypes as W, array, glob, math, os, re, shutil, socket, struct, subprocess, sys, tempfile, time
EXE, SYS, EQ, PL = map(os.path.abspath, sys.argv[1:5])
# where the first row of the home screen is, as a part of its height
ICONS = .51
PORT, E, P = 5597, 'id.tinydroid.mate.equalizer', 'id.tinydroid.mate.player'
T = tempfile.mkdtemp(prefix='mate-'); DATA = T + '/d'; LOG = DATA + '/tinydroid.log'; bad = done = 0
u, k = C.windll.user32, C.windll.kernel32
os.makedirs(DATA + '/data/app'); shutil.copy(EQ, DATA + '/data/app/equalizer.apk'); shutil.copy(PL, DATA + '/data/app/player.apk')

def log():
    try: return open(LOG, encoding='utf8', errors='replace').read()
    except OSError: return ''
def ok(name, y, more='', must=False):
    global bad, done
    done += 1
    print(('ok      ' if y else 'FAILED  ') + name + (f'  ({more})' if more != '' else ''), flush=True)
    if not y and os.environ.get('STOP'): must = True
    if not y:
        bad += 1; print('    ' + '\n    '.join(log().splitlines()[-14:]), flush=True)
        if must: raise SystemExit(1)
def until(f, s=12):
    e = time.time() + s
    while time.time() < e:
        x = f()
        if x: return x
        time.sleep(.1)
    return f()
def handles(seen=True):
    """The windows of this device, as (process, window)"""
    l, a = [], all_()
    @C.WINFUNCTYPE(C.c_int, W.HWND, W.LPARAM)
    def f(w, _):
        p = W.DWORD(); u.GetWindowThreadProcessId(w, C.byref(p)); b = C.create_unicode_buffer(40); u.GetClassNameW(w, b, 40)
        if b.value in ('Tinydroid', 'TinydroidApp') and p.value in a and (not seen or u.IsWindowVisible(w)): l.append((p.value, w))
        return 1
    u.EnumWindows(f, 0); return l
def windows():
    """Which processes have a window that one sees, or that is small at the bottom of the monitor"""
    return sorted(p for p, _ in handles())
def upper():
    """Which one lies above the others"""
    l = [p for p, w in handles() if not u.IsIconic(w)]
    return l[0] if l else 0
def small(pid): return bool(u.IsIconic(window(pid)))
def close(pid): u.PostMessageW(window(pid), 0x112, 0xf060, 0)
def all_():
    """The processes of this device: each begins the log with its number"""
    return [p for p in dict.fromkeys(int(x) for x in re.findall(r', process (\d+): ', log())) if alive(p)]
def window(pid): return next((w for p, w in handles(False) if p == pid), 0)
# messages to that window alone: the mouse and the keyboard are somebody else's
def tap(w, x, y): u.PostMessageW(w, 0x201, 1, y << 16 | x); time.sleep(.06); u.PostMessageW(w, 0x202, 0, y << 16 | x)
def key(w, k): u.PostMessageW(w, 0x100, k, 1); time.sleep(.05); u.PostMessageW(w, 0x101, k, -0x3fffffff)
def home_button(pid): r = W.RECT(); w = window(pid); u.GetClientRect(w, C.byref(r)); tap(w, r.right * 92 // 480, r.bottom - r.right * 22 // 480)
def drag(w, a, b):
    at = lambda i: (a[1] + (b[1] - a[1]) * i // 10) << 16 | a[0] + (b[0] - a[0]) * i // 10
    u.PostMessageW(w, 0x201, 1, at(0))
    for i in range(1, 11): u.PostMessageW(w, 0x200, 1, at(i)); time.sleep(.02)
    u.PostMessageW(w, 0x202, 0, at(10))
def last(apk): l = re.findall(rf', process (\d+): /data/app/{apk}\.apk', log()); return int(l[-1]) if l else 0
def alive(pid):
    h = k.OpenProcess(0x101000, 0, pid)
    if not h: return False
    r = k.WaitForSingleObject(h, 0); k.CloseHandle(h); return r != 0
def adb(command, s=8):
    """A command in the shell of the app in front, over a connection of its own"""
    e = time.time() + s
    while True:
        try:
            c = socket.create_connection(('127.0.0.1', PORT), 1); c.settimeout(s)
            def message(m, a, b, d=b''): c.sendall(struct.pack('<4sIIIII', m, a, b, len(d), sum(d) & 0xffffffff, struct.unpack('<I', m)[0] ^ 0xffffffff) + d)
            def exactly(n):
                d = b''
                while len(d) < n:
                    x = c.recv(n - len(d))
                    if not x: raise EOFError
                    d += x
                return d
            message(b'CNXN', 0x01000001, 4096, b'host::\0'); out = b''; exactly(struct.unpack('<4sIIIII', exactly(24))[3])
            message(b'OPEN', 1, 0, b'shell:' + command.encode() + b'\0')
            while True:
                m, a, _, n, _, _ = struct.unpack('<4sIIIII', exactly(24)); d = exactly(n)
                if m == b'WRTE': out += d; message(b'OKAY', 1, a)
                if m == b'CLSE': c.close(); return out.decode(errors='replace').strip()
        except (OSError, EOFError):
            # (it goes with the app that is left)
            if time.time() > e or command.startswith('am start'): return ''
            time.sleep(.2)
def start(p, page, more=''): adb(f'am start -n {p}/id.tinydroid.mate.{page} {more}')
def level(pid):
    """How strong the tone is in the last 0.3 seconds, as its height in a sample"""
    try: b = open(f'{T}/pcm{pid}.pcm', 'rb').read()[-57600:]
    except OSError: return 0
    a = array.array('h', b[:len(b) // 4 * 4])[::2]
    n = len(a)
    if n < 4800: return 0
    w = 2 * math.pi * 910 / 48000
    return round(2 * math.hypot(sum(v * math.cos(w * i) for i, v in enumerate(a)), sum(v * math.sin(w * i) for i, v in enumerate(a))) / n)
def loud(pid, low, high): return until(lambda: low <= level(pid) <= high, 6)

env = dict(os.environ, TINYDROID_PCM=T + '/pcm')
opts = ['--sys', SYS, '--data', DATA, '--offline', '--no-stats', '--locale', 'en-US', '--log', '3', '--adb', str(PORT)]
first = subprocess.Popen([EXE, *opts], env=env)
def count(s): return len(re.findall(s, log(), re.M))
try:
    # the home screen gets to know both of them
    ok('the home screen', until(lambda: len(glob.glob(DATA + '/data/system/apps/*.txt')) >= 2), must=True)
    home = first.pid
    r = W.RECT(); w = window(home); u.GetClientRect(w, C.byref(r)); time.sleep(1.5)
    # Files, Settings, Test equalizer, Test player
    icon = lambda n: tap(window(home), r.right * (2 * n + 1) // 8, round(r.bottom * ICONS))
    icon(2)
    ok('a click on the equalizer opens it', until(lambda: count('Equalizer: in front') == 1), must=True)
    eq = last('equalizer')
    ok('in a window of its own, and the home screen stays', until(lambda: windows() == sorted([home, eq])) and upper() == eq, f'{home} {eq} {windows()}', True)
    icon(3)
    ok('a click on the player opens that, too', until(lambda: count('Player: in front') == 1), must=True)
    pl = last('player')
    ok('three windows, three processes, and nobody was stopped', until(lambda: windows() == sorted([home, eq, pl])) and len(all_()) == 3 and count('Equalizer: stopped') == 0, windows(), True)

    ok('the equalizer hears which session the player has', until(lambda: count(r'Equalizer: session \d+ of ' + re.escape(P)) >= 1))
    s = re.findall(r'plays in session (\d+)', log()); h = re.findall(r'Equalizer: session (\d+) of', log())
    ok('and it is the same number', s and h and s[0] == h[0], f'{s} {h}')
    ok('its receiver in the manifest hears it, and one that is not exported does not', until(lambda: count('manifest heard android.media.action') == 1) and count('WRONG') == 0)
    ok('the tone is four times as strong', loud(pl, 7000, 8300), level(pl))
    start(P, 'Player', '--es send switch')
    ok('switched off, it is as it was', loud(pl, 1900, 2100), level(pl))
    start(P, 'Player', '--es send switch')
    ok('and on again', loud(pl, 7000, 8300), level(pl))
    ok('one that is there already is not started again', count('Player: page made') == 1 and len(all_()) == 3)

    icon(2)
    ok('a click on one that is open brings its window', until(lambda: upper() == eq) and count('page made 1') == 1 and last('equalizer') == eq, f'{eq} {upper()}')
    home_button(pl)
    ok('the home button brings the home screen, and the app stays as it is', until(lambda: upper() == home) and len(all_()) == 3 and loud(pl, 7000, 8300), f'{home} {upper()}')

    ok('and says how many are open', until(lambda: '2 apps open' in adb('uiautomator dump /dev/tty'), 6))

    # the notification of the equalizer, in the window of the player
    w = window(pl)
    drag(w, (200, 6), (200, 600)); time.sleep(.8); tap(w, 65, 193)
    ok('a button in its notification does what it says', loud(pl, 1900, 2100), level(pl))
    time.sleep(.5); tap(w, 65, 193); loud(pl, 7000, 8300)
    n = count('new intent the notification'); tap(w, 200, 120)
    ok('and a click on it brings its window', until(lambda: count('new intent the notification') == n + 1) and until(lambda: upper() == eq), f'{eq} {upper()}')

    start(P, 'Player', '--es send loud')
    ok('it changes the volume of the device', until(lambda: count('Equalizer: volume 6') == 1))
    start(E, 'Knobs'); start(P, 'Player', '--ei loud 15')
    ok('and the player changes it again', until(lambda: open(DATA + '/data/system/volume').read().split()[3] == '15'))
    start(P, 'Player', '--es send word')
    ok('the player hears that the equalizer wants to be heard now', until(lambda: count('Player: focus -2') == 1))
    start(P, 'Player', '--es send done')
    ok('and that it is done', until(lambda: count('Player: focus 1$') == 1))
    adb('settings put global mate one')
    ok('a setting that changes elsewhere is heard at once', until(lambda: count('Equalizer: setting one') == 1))
    ok('the log of all of them is in one place', 'command switch' in adb('logcat -d'))
    ok('the player cannot read the files of the equalizer', count("the other one's file: readable") == 0 and count('not readable') > 0)
    q = subprocess.Popen([EXE, '--sys', SYS, '--data', T + '/other', '--no-adb', '--offline', '--no-stats', '--script', 'wait 100'], stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    try: out = q.communicate(timeout=6)[0].decode(errors='replace')
    except subprocess.TimeoutExpired: q.kill(); out = q.communicate()[0].decode(errors='replace')
    ok('a second device does not start', q.returncode != 0, f'{q.returncode} {out.strip()[:110]}')

    # Back on its last page: it has a service that its user sees
    key(window(eq), 0x1b)
    ok('without a page, but with a service: its window is small, and it goes on', until(lambda: small(eq)) and alive(eq) and loud(pl, 7000, 8300), level(pl))
    n = count('page made'); start(P, 'Player', '--es send push'); time.sleep(1.5)
    ok('from there it does not come by itself', count('Background activity start was blocked') == 1 and small(eq) and count('page made') == n)
    icon(2)
    ok('but with a click', until(lambda: count('Equalizer: page made 2') == 1) and until(lambda: not small(eq)) and last('equalizer') == eq)
    start(P, 'Player', '--es send switch'); loud(pl, 1900, 2100)
    start(P, 'Player', '--es send all')
    ok('an effect for everything (session 0) counts for the other app, too', loud(pl, 7000, 8300) and count('command all') == 1, level(pl))

    start(P, 'Player', '--es send fall')
    ok('the equalizer falls, and nobody else does', until(lambda: not alive(eq)) and alive(pl) and until(lambda: windows() == sorted([home, pl])), windows())
    ok('its effect is gone with it', loud(pl, 1900, 2100), level(pl))
    icon(2)
    ok('it opens anew', until(lambda: count('Equalizer: page made 1$') == 2 and windows() == sorted([home, pl, last('equalizer')])), windows())
    e2 = last('equalizer')
    close(e2)
    ok('the cross of its window ends it, and only that', until(lambda: not alive(e2), 4) and count('service ends') >= 0 and alive(pl) and alive(home), all_())
    icon(2); until(lambda: last('equalizer') != e2 and count('Equalizer: page made 1$') == 3); e3 = last('equalizer')
    adb('am force-stop ' + E)
    ok('the shell stops it', until(lambda: not alive(e3)) and alive(pl) and alive(home), all_())
    h = k.OpenProcess(1, 0, pl); k.TerminateProcess(h, 1); k.CloseHandle(h)
    ok('one that is killed from outside takes nobody with it', until(lambda: windows() == [home]) and alive(home), windows())

    icon(2); until(lambda: count('Equalizer: page made 1$') == 4); time.sleep(.5) # (a window that comes takes a finger away from the one below)
    icon(3); until(lambda: count('Player: page made') == 2)
    p2, e4 = last('player'), last('equalizer'); time.sleep(.5)
    close(home)
    ok('without the window of the home screen the apps go on', until(lambda: windows() == sorted([p2, e4])) and alive(home) and loud(p2, 7000, 8300), windows())
    key(window(p2), 0x1b)
    ok('Back on its last page ends an app without a service', until(lambda: not alive(p2), 5) and alive(e4), all_())
    close(e4)
    ok('and with the last window everything ends', until(lambda: not all_(), 8), all_())

    # an app that the program is started for
    n = count('Player: page made'); first = subprocess.Popen([EXE, '--open', '/data/app/player.apk', *opts], env=env)
    ok('started for one app, only that has a window', until(lambda: count('Player: page made') == n + 1) and until(lambda: windows() == [last('player')]) and len(all_()) == 2, f'{all_()} {windows()}')
    p3 = last('player'); s = adb(f'am start -W -n {E}/id.tinydroid.mate.Knobs'); e5 = last('equalizer')
    ok('one that adb opens and waits for has a window, too', 'Status: ok' in s and until(lambda: windows() == sorted([p3, e5])), f'{s[-90:]!r} {windows()}')
    s = adb('uiautomator dump /dev/tty')
    ok('and adb looks at that one', f'package="{E}"' in s and P not in s, s[:80])
    os.makedirs(DATA + '/data/local/tmp', exist_ok=True); shutil.copy(EQ, DATA + '/data/local/tmp/new.apk')
    s = adb('pm install -r /data/local/tmp/new.apk', 15)
    ok('an update of it ends it, and nobody else', 'Success' in s and until(lambda: not alive(e5)) and windows() == [p3] and len(all_()) == 2, f'{s!r} {windows()}')
    home_button(p3)
    ok('the home screen comes when somebody wants it', until(lambda: windows() == sorted([first.pid, last('player')])), windows())
    h = k.OpenProcess(1, 0, first.pid); k.TerminateProcess(h, 1); k.CloseHandle(h)
    ok('without its process nothing goes on', until(lambda: not all_()), all_())
finally:
    for p in all_():
        h = k.OpenProcess(1, 0, p); k.TerminateProcess(h, 1); k.CloseHandle(h)
    if os.environ.get('KEEP'): print(T)
    else: time.sleep(.5); shutil.rmtree(T, ignore_errors=True)
print(f'{done - bad} of {done}')
sys.exit(bad > 0)
