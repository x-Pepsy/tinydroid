#!/usr/bin/env python3
"""The shell and the small tools of Android 11 as real programs, for a system image that has none.

  shell.py <image> [--ndk folder] [--from folder]

What the shell of Tinydroid has built in makes no system calls, so a filter for these (seccomp) cannot
hold it back, and a program that relies on one does not get it. Such a program needs system/bin/sh and
system/bin/toybox as files. They are built here from Google's sources for android-11.0.0_r48, the way
their Android.bp says, but without SELinux and libcrypto, which the image has no libraries for: toybox
has its own MD5 and SHA-1 then, and no SHA-2. They need nothing but libc, liblog and libz.

--from: where toybox.tar.gz and mksh.tar.gz lie already. Otherwise they are fetched, 1.8 MB.
Without --ndk: $ANDROID_NDK_HOME. NOTICE.txt of the image gets the licences of both.
"""
import sys, os, re, tarfile, hashlib, subprocess, tempfile, glob, urllib.request
from concurrent.futures import ThreadPoolExecutor

TAG = 'android-11.0.0_r48'
# the server packs them anew each time, so the archives have no checksum of their own; but git has a number for everything that is in them
TREES = {'toybox': '4dc72a4a153486d86e427ac07b3eeb38b47e3eb3', 'mksh': '8df00446c980799ef3af0050d3c1c4cc5a1c88d3'}
# what cannot be without SELinux
OFF = ['TOYBOX_LIBCRYPTO', 'TOYBOX_SELINUX', 'GETENFORCE', 'SETENFORCE', 'LOAD_POLICY', 'RESTORECON', 'RUNCON', 'CHCON', 'SHA224SUM', 'SHA256SUM', 'SHA384SUM', 'SHA512SUM']

def tree(t):
    """git's number for what is in this archive"""
    top = {}
    for m in t.getmembers():
        p = [x for x in m.name.split('/') if x not in ('', '.')]
        if not p or m.isdir(): continue
        d = top
        for x in p[:-1]: d = d.setdefault(x, {})
        d[p[-1]] = (b'120000', m.linkname.encode()) if m.issym() else (b'100755' if m.mode & 0o100 else b'100644', t.extractfile(m).read())
    h = lambda kind, b: hashlib.sha1(b'%s %d\0' % (kind, len(b)) + b).digest()
    def of(d):
        r = [(n.encode() + b'/', b'40000', of(x)) if isinstance(x, dict) else (n.encode(), x[0], h(b'blob', x[1])) for n, x in d.items()]
        return h(b'tree', b''.join(mode + b' ' + n.rstrip(b'/') + b'\0' + i for n, mode, i in sorted(r)))
    return of(top).hex()

def source(name, have, to):
    p = os.path.join(have or to, name + '.tar.gz')
    if not have:
        print('fetching', name); urllib.request.urlretrieve(f'https://android.googlesource.com/platform/external/{name}/+archive/refs/tags/{TAG}.tar.gz', p)
    d = os.path.join(to, name)
    with tarfile.open(p) as t:
        if tree(t) != TREES[name]: sys.exit(f'{p} is not {name} of {TAG}')
        for m in t.getmembers():
            if m.isfile(): t.extract(m, d, **({'filter': 'data'} if hasattr(tarfile, 'data_filter') else {}))
    return d

def strings(bp, key):
    """All strings of the lists with this name in a part of an Android.bp"""
    return [re.sub(r'\\(.)', r'\1', s) for l in re.findall(r'\b' + key + r': \[(.*?)\n\s*\]', re.sub(r'(?m)^\s*//.*$', '', bp), re.S) for s in re.findall(r'"((?:\\.|[^"\\])*)"', l)]

def build(cc, d, srcs, flags, libs, out):
    o = os.path.join(d, 'out'); os.makedirs(o)
    def one(f):
        r = subprocess.run([cc, '--target=aarch64-linux-android30', '-c', '-fPIE', '-Os', '-w', *flags, '-o', os.path.join(o, f.replace('/', '_') + '.o'), f], cwd=d, capture_output=True, text=True)
        return f'{f}\n{r.stderr}' if r.returncode else ''
    with ThreadPoolExecutor(min(6, os.cpu_count() or 1)) as x: bad = [e for e in x.map(one, srcs) if e]
    if bad: sys.exit('\n'.join(bad))
    subprocess.run([cc, '--target=aarch64-linux-android30', '-pie', '-s', '-Wl,--gc-sections', '-Wl,-z,max-page-size=16384', '-Wl,--build-id=none', '-o', out] + sorted(glob.glob(o + '/*.o')) + libs, check=True)
    os.chmod(out, 0o755); print(f'  {out}, {os.path.getsize(out) >> 10} KiB')

def main():
    a = sys.argv[1:]; opt = {}; pos = []
    while a:
        x = a.pop(0)
        if x.startswith('--'): opt[x[2:]] = a.pop(0)
        else: pos.append(x)
    ndk = opt.get('ndk') or os.environ.get('ANDROID_NDK_HOME')
    if len(pos) != 1 or not ndk: sys.exit(__doc__)
    cc = next((f for f in glob.glob(os.path.join(ndk, 'toolchains/llvm/prebuilt/*/bin/clang*')) if os.path.basename(f) in ('clang', 'clang.exe')), None) or sys.exit(f'{ndk} has no clang')
    to = os.path.abspath(os.path.join(pos[0], 'system/bin')); os.makedirs(to, exist_ok=True)
    with tempfile.TemporaryDirectory() as w:
        d = source('toybox', opt.get('from'), w); bp = open(os.path.join(d, 'Android.bp')).read()
        # (the lists for a Linux computer and for a Mac are not for us)
        bp = re.sub(r'\n        (linux_glibc|darwin): \{.*?\n        \},', '', bp, flags=re.S).split('// toybox for /system')[0]
        c = os.path.join(d, 'android/device/generated/config.h'); s = open(c).read()
        for n in OFF: s = s.replace(f'#define CFG_{n} 1\n', f'#define CFG_{n} 0\n').replace(f'#define USE_{n}(...) __VA_ARGS__\n', f'#define USE_{n}(...)\n')
        open(c, 'w', newline='\n').write(s)
        srcs = [f for f in strings(bp, 'srcs') if not re.search(r'/(getenforce|setenforce|load_policy|restorecon|runcon|chcon)\.c$', f)]
        build(cc, d, srcs, [f for f in strings(bp, 'cflags') if not f.startswith('-W')] + ['-Iandroid/device', '-I.'], ['-lz', '-llog'], os.path.join(to, 'toybox'))
        # each of them has a name of its own. An image for Windows has a list in place of links
        names = [n for n in strings(bp, 'symlinks') if n.upper() not in OFF]; l = os.path.join(pos[0], 'links.txt')
        if os.path.exists(l):
            old = [x for x in open(l, encoding='utf-8').read().split('\n') if x and not x.endswith('\ttoybox')]
            open(l, 'w', encoding='utf-8', newline='\n').write('\n'.join(old + [f'/system/bin/{n}\ttoybox' for n in names]) + '\n')
        else:
            for n in names:
                if not os.path.lexists(os.path.join(to, n)): os.symlink('toybox', os.path.join(to, n))
        m = source('mksh', opt.get('from'), w); bp = open(os.path.join(m, 'Android.bp')).read().split('cc_binary')[0]
        build(cc, m, strings(bp, 'srcs'), [f for f in strings(bp, 'cflags') if not f.startswith('-W')] + ['-Isrc'], [], os.path.join(to, 'sh'))
        # as mkimage.py writes them
        n = os.path.join(pos[0], 'NOTICE.txt'); line = lambda c: '\n' + c * 60 + '\n'; s = open(n, encoding='utf-8').read() if os.path.exists(n) else 'Notices for the parts of Android in this folder'
        for f, x in (('/system/bin/toybox', d + '/LICENSE'), ('/system/bin/sh', m + '/NOTICE')):
            if line('=') + f + line('-') not in s: s = s.rstrip('\n') + line('=') + f + line('-') + open(x, encoding='utf-8').read().strip('\n') + '\n'
        open(n, 'w', encoding='utf-8', newline='\n').write(s)
if __name__ == '__main__': main()
