//! Other processes of the device, as a program sees them: in /proc, as receivers of signals, and as somebody who can do something for it. Each program has a process of its own (adb/exec.rs), and
//! what one of them knows of the others comes through the pipes between them (adb/kin.rs). `Files::kids` has all that descend from this one. What only the process itself can say, such as what
//! it has open, is asked there, and the thread that wants to know waits for the answer.
use super::child;
use super::proc::*;
use crate::adb::exec;
use crate::links::O_NOFOLLOW;
use crate::vfs::{FKind, Fd, Kid, OpenFile, Queue, Served, Stat, O_PATH, S_LNK};
use crate::vm::*;
use std::rc::Rc;

/// What is said of those who are here
pub fn report(vm: &mut Vm) {
    if vm.proc().exe.is_empty() { return; }
    // (one that has fallen is as good as gone)
    let Some(Some(t)) = vm.threads.get(vm.main_tid as usize) else { return };
    let jail = t.jail.mode() as u32;
    let tty = !vm.ext.files.terminals().is_empty();
    let p = vm.proc();
    let all = (!p.empty).then_some((p.who, &p.cwd, jail)).into_iter().chain(p.aside.iter().map(|q| q.seen()));
    let mut here = vec![];
    let f = &mut vm.ext.files;
    // (one that has become another program is known from there)
    for (w, cwd, jail) in all.filter(|x| x.0.turned == 0) {
        here.push(w.pid);
        let of = if w.pid == child::first() { p.from } else { w.of };
        if f.kids.get(&w.pid).is_some_and(|k| (k.by, k.of, k.group, k.mask, k.jail, k.tty) == (0, of, w.group, w.mask, jail, tty) && k.cwd == *cwd) { continue; }
        f.kids.insert(w.pid, Kid { of, group: w.group, tty, mask: w.mask, jail, cwd: cwd.clone(), exe: p.exe.clone(), line: p.line.clone(), by: 0 });
        f.met += 1;
    }
    let gone: Vec<u32> = f.kids.iter().filter(|(p, k)| k.by == 0 && !here.contains(p)).map(|x| *x.0).collect();
    // (a child that is about to begin as a program is still there)
    for g in gone { if !exec::runs(vm, g) { vm.ext.files.kids.remove(&g); vm.ext.files.met += 1; } }
}

// ---- /proc ----
/// Is this a name below another process? Then which one, and what follows
pub fn of<'a>(vm: &mut Vm, p: &'a str) -> Option<(u32, &'a str)> {
    let r = p.strip_prefix("/proc/")?;
    let (n, rest) = r.split_once('/').unwrap_or((r, ""));
    let n = n.parse().ok()?;
    (n != child::me(vm) && vm.ext.files.kids.contains_key(&n)).then_some((n, rest))
}
/// A name that begins where a process is, or in an open folder. Its "..", too, count from there, so this goes before anything else
pub fn from(vm: &mut Vm, p: &str) -> Option<String> {
    let mut w = p.strip_prefix("/proc/")?.splitn(3, '/');
    let (who, what, rest) = (w.next()?, w.next()?, w.next()?);
    let me = who == "self" || who.parse() == Ok(child::me(vm));
    match what {
        "cwd" if me => Some(format!("{}/{rest}", vm.proc().cwd)),
        "cwd" => Some(format!("{}/{rest}", vm.ext.files.kids.get(&who.parse().ok()?)?.cwd)),
        "fd" if me => { let (n, rest) = rest.split_once('/')?; Some(format!("{}/{rest}", vm.ext.files.behind(&format!("/proc/self/fd/{n}"))?)) }
        _ => None,
    }
}
/// Where links below another process lead to
pub fn link(vm: &mut Vm, p: &str) -> Option<String> {
    let (n, rest) = of(vm, p)?;
    let k = &vm.ext.files.kids[&n];
    match rest { "cwd" => Some(k.cwd.clone()), "exe" => Some(k.exe.clone()), _ => None }
}
/// What is known of it without asking. Nothing: it has to be asked
pub fn file(vm: &mut Vm, n: u32, rest: &str) -> Option<Vec<u8>> {
    let (me, above, reaper) = { let p = vm.proc(); (p.who.pid, p.from, p.reaper) };
    let all = &vm.ext.files.kids;
    let k = all.get(&n)?;
    // (whose parent is gone belongs to whoever looks after such)
    let up = if k.of < 2 || all.contains_key(&k.of) || k.of == me || k.of == above { k.of } else { reaper };
    let comm: String = k.exe.rsplit('/').next().unwrap_or("").chars().take(15).collect();
    Some(match rest {
        "stat" => format!("{n} ({comm}) S {up} {0} {0} {1} -1 1077952832 100 0 0 0 0 0 0 0 10 -10 1 0 100 1000000 1000 18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n", k.group, if k.tty { 136 << 8 } else { 0 }).into_bytes(),
        "status" => format!("Name:\t{comm}\nUmask:\t{:04o}\nState:\tS (sleeping)\nTgid:\t{n}\nNgid:\t0\nPid:\t{n}\nPPid:\t{up}\nTracerPid:\t0\nUid:\t10085\t10085\t10085\t10085\nGid:\t10085\t10085\t10085\t10085\nFDSize:\t256\nThreads:\t1\nSeccomp:\t{}\n", k.mask, k.jail).into_bytes(),
        "cmdline" => k.line.iter().map(|a| format!("{a}\0")).collect::<String>().into_bytes(),
        "comm" => format!("{comm}\n").into_bytes(),
        _ => return None,
    })
}
/// What this process has open there: `fd/N`, or one of the files that /proc/self has
fn own(vm: &mut Vm, pid: u32, rest: &str) -> Option<Fd> {
    if let Some(n) = rest.strip_prefix("fd/") {
        let n: usize = n.parse().ok()?;
        return if pid == child::me(vm) { vm.ext.files.fds.get(n)?.clone() } else { vm.proc().aside.iter().find(|q| q.seen().0.pid == pid)?.has(n) };
    }
    let fd = open_path(vm, &format!("/proc/self/{rest}"), 0, 0).ok()?;
    vm.ext.files.lift(fd)
}
/// The same of another process: this thread waits for it
fn ask(vm: &mut Vm, c: &mut Ctx, pid: u32, rest: &str) -> Result<Option<Fd>, Trap> {
    let t = vm.t().id;
    let q = match vm.ext.files.hopes.iter().position(|h| h.0 == (t, pid, rest.to_string())) {
        Some(i) => {
            let q = vm.ext.files.hopes[i].1.clone();
            let got = match vm.ext.files.parcel(&q) { Err((_, mut l, _)) => Some(l.pop()), Ok(_) if Rc::strong_count(&q) == 2 => Some(None), Ok(_) => None };
            if let Some(f) = got { vm.ext.files.hopes.remove(i); return Ok(f.inspect(|f| { let mut f = f.borrow_mut(); if let Some(r) = f.path.strip_prefix("/proc/self/") { f.path = format!("/proc/{pid}/{r}"); } })); }
            q
        }
        None => {
            if vm.proc().aside.iter().any(|q| q.seen().0.pid == pid && q.seen().0.turned == 0) { return Ok(own(vm, pid, rest)); }
            let q = Queue::default();
            if !exec::want(vm, pid, rest.into(), q.clone()) { return Ok(None); }
            vm.ext.files.hopes.push(((t, pid, rest.into()), q.clone()));
            q
        }
    };
    drop(q);
    if !matches!(c.pend, Pend::Until(_)) { c.pend = Pend::Until(u64::MAX); }
    vm.t().wake_at = u64::MAX;
    Err(Trap::Block(Wait::Io(-1, false)))
}
/// Open this for a moment, under some number
fn by_number<T>(vm: &mut Vm, f: Fd, g: impl FnOnce(&mut Vm, i32) -> T) -> T { let n = vm.ext.files.add_fd(f); let r = g(vm, n); vm.ext.files.lift(n); r }
/// A system call about a name that only another process can answer: openat, newfstatat, readlinkat and faccessat. None: it is not one of these
pub fn named(vm: &mut Vm, c: &mut Ctx, nr: u64, a: &[u64; 6]) -> Result<Option<u64>, Trap> {
    let flags = a[2] as i32;
    let mut p = path_at(vm, a[0] as i32, a[1]);
    // (one that was opened by its name alone, and now to be read)
    if nr == 56 && flags & O_PATH == 0 { if let Some(l) = vm.ext.files.behind(&p).filter(|l| l.starts_with("/proc/")) { p = l; } }
    let Some((pid, rest)) = of(vm, &p) else { return Ok(None) };
    let no = |e: i32| Ok(Some(-(e as i64) as u64));
    if !rest.starts_with("fd/") {
        // (the rest is known, or it is only a name so far)
        if nr != 56 || flags & O_PATH != 0 || matches!(rest, "stat" | "status" | "cmdline" | "comm") || !has(rest) { return Ok(None); }
        return match ask(vm, c, pid, rest)? { Some(f) => Ok(Some(vm.ext.files.add_fd(f) as u64)), None => no(2) };
    }
    let Some(f) = ask(vm, c, pid, rest)? else { return no(2) };
    let s = by_number(vm, f.clone(), |vm, n| vm.ext.files.fstat(n));
    let Ok(s) = s else { return no(2) };
    let path = f.borrow().path.clone();
    let text = if path.starts_with('/') { path.clone() } else { called(&s) };
    let follow = match nr { 56 => flags & O_NOFOLLOW == 0, 79 => a[3] & 0x100 == 0, n => n != 78 };
    let link = Stat { mode: S_LNK | 0o777, size: text.len() as u64, mtime: 0, ino: 1 << 48 | 3, nlink: 1 };
    Ok(Some(match nr {
        78 => { let n = text.len().min(a[3] as usize); sl(a[2], n as u64).copy_from_slice(&text.as_bytes()[..n]); n as u64 }
        79 => { stat_out(a[2], if follow { &s } else { &link }, vm.ext.uid()); 0 }
        48 => 0,
        _ if !follow => if flags & O_PATH != 0 { vm.ext.files.add(OpenFile { kind: FKind::Place(link, Some(text)), pos: 0, flags, path: p }) as u64 } else { return no(40) },
        // (what has a name is opened once more, and everything else is the same once more)
        _ if matches!(f.borrow().kind, FKind::File(_) | FKind::Dir | FKind::Place(..)) => match open_path(vm, &path, flags, 0) { Ok(n) => n as u64, Err(x) => return no(x) },
        _ => vm.ext.files.add_fd(f) as u64,
    }))
}

// ---- what others want from here ----
/// A signal for somebody here, or for one of those that descend from him
fn strike(vm: &mut Vm, pid: u32, sig: u32) {
    let me = vm.proc().who;
    if pid == child::first() { child::heard(vm, sig); }
    else if pid == me.pid { let t = super::signal::any(vm, vm.main_tid, sig); super::signal::send(vm, 0, t, sig); }
    else if !child::tell(vm, pid, sig) { exec::kill(vm, pid as i32, sig as i32); }
}
/// What to do with a socket, as it travels: what it is, and the number or the name that goes with it
pub fn wish(what: u8, n: u32, name: &[u8]) -> Vec<u8> { let mut v = vec![what]; v.extend(n.to_le_bytes()); v.extend(name); v }
/// Something is to be done with a socket of another process. Its answer
pub fn favour(vm: &mut Vm, c: &mut Ctx, fd: i32, wish: Vec<u8>) -> NRes {
    let Ok(f) = vm.ext.files.get(fd) else { return Ok(-9i64 as u64) };
    let (from, to) = match &f.borrow().kind { FKind::There(i, o, _) => (i.clone(), o.clone()), _ => return Ok(-22i64 as u64) };
    // (its place says whether the question is on its way)
    if f.borrow().pos == 0 { f.borrow_mut().pos = 1; let me = vm.ext.files.me; vm.ext.files.deliver(&to, &wish, vec![], me); }
    match vm.ext.files.parcel(&from) {
        Err((b, ..)) => { f.borrow_mut().pos = 0; Ok(b.first_chunk().map_or(-5, |b| i32::from_le_bytes(*b)) as i64 as u64) }
        Ok(_) if Rc::strong_count(&from) == 2 => Ok(-9i64 as u64),
        Ok(_) => { if !matches!(c.pend, Pend::Until(_)) { c.pend = Pend::Until(u64::MAX); } vm.t().wake_at = u64::MAX; Err(Trap::Block(Wait::Io(-1, false))) }
    }
}
/// The same on this side. None: it takes more time
fn grant(vm: &mut Vm, f: &Fd, b: &[u8]) -> Option<i32> {
    let (Some(what), Some(n)) = (b.first().copied(), b.get(1..5).and_then(|b| b.first_chunk()).map(|b| u32::from_le_bytes(*b))) else { return Some(-22) };
    let name = &b[5..];
    let waits = f.borrow().patient();
    let r = by_number(vm, f.clone(), |vm, fd| match what {
        b'C' => vm.ext.files.unix_connect(fd, name).map(|_| 0),
        b'B' => vm.ext.files.unix_bind(fd, name).map(|_| 0),
        b'b' => bind(vm, fd, name, n as u16).map(|_| 0),
        b'c' if inside(vm, fd, name, n as u16) => Ok(0),
        b'c' => { let h = match vm.ext.files.get(fd)?.borrow().kind { FKind::Net(h) => h, _ => return Err(106) }; match vm.host.net_connect(h, name, n as u16) { Ok(()) | Err(106) => Ok(0), Err(x) => Err(x) } }
        b'w' => vm.ext.files.hear(fd, &String::from_utf8_lossy(name), n),
        b'u' => vm.ext.files.unhear(fd, n as i32).map(|_| 0),
        _ => Err(22),
    });
    match r { Err(115 | 114 | 11) if waits && what == b'c' => None, Ok(n) => Some(n), Err(x) => Some(-x) }
}
/// Everything that others have asked for since the last time. True: something of it takes time, so somebody has to look again
pub fn serve(vm: &mut Vm) -> bool {
    for (pid, sig) in std::mem::take(&mut vm.ext.files.struck) { strike(vm, pid, sig as u32); }
    for (pid, rest, q) in std::mem::take(&mut vm.ext.files.wanted) {
        if vm.ext.files.kids.get(&pid).is_some_and(|k| k.by != 0) && exec::want(vm, pid, rest.clone(), q.clone()) { continue; }
        let f = if vm.ext.files.kids.get(&pid).is_some_and(|k| k.by == 0) { own(vm, pid, &rest) } else { None };
        vm.ext.files.deliver(&q, b".", f.into_iter().collect(), 0);
    }
    let (mut all, mut busy) = (std::mem::take(&mut vm.ext.files.served), false);
    all.retain_mut(|s| {
        let Served { f: Some(f), asks, says, late } = s else { return false };
        loop {
            let b = match late.take() { Some(b) => b, None => match vm.ext.files.parcel(asks) { Err((b, ..)) => b, Ok(_) => break } };
            match grant(vm, f, &b) { Some(r) => vm.ext.files.deliver(says, &r.to_le_bytes(), vec![], 0), None => { (*late, busy) = (Some(b), true); break; } }
        }
        Rc::strong_count(asks) > 1
    });
    vm.ext.files.served.extend(all);
    busy
}
