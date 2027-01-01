// Some texts follow Android (Apache-2.0), see NOTICE
//! Runtime.exec and ProcessBuilder. There are no other processes: what an app starts is a job of the same
//! shell that adb talks to, with pipes that Java reads and writes like any other. A job sees what a program
//! of an app sees: its own user, and nothing that only the shell of adb may do.
use super::sh::{Fds, Io, Sh};
use super::*;
use crate::natives::io::wake_io;
use crate::vfs::{FKind, Fd, OpenFile, EAGAIN};
use crate::a64::seccomp::Jail;
use crate::pty::Pty;
use crate::vm::{Nats, NRes, Trap, Vm, Wait, A};

type Queue = Rc<RefCell<VecDeque<u8>>>;
/// The end of a pipe that a job has. However often the shell passes it on, it counts once: a pipe is closed when nobody else has the queue.
pub struct End(Queue);
/// As much as a pipe of Linux holds
const FULL: usize = 64 << 10;
/// Writes to a queue that a file descriptor reads; false if nobody has it open any more.
pub async fn put(cx: &Cx, e: &End, b: &[u8]) -> bool {
    let q = &e.0;
    for c in b.chunks(16 << 10) {
        cx.until(|| if q.borrow().len() < FULL || Rc::strong_count(q) == 1 { Some(()) } else { None }).await;
        if Rc::strong_count(q) == 1 { return false; }
        q.borrow_mut().extend(c);
        wake_io(cx.vm());
    }
    true
}
/// Some bytes, nothing once the other side has closed.
pub async fn take(cx: &Cx, e: &End, n: usize) -> Vec<u8> { let q = &e.0; cx.until(|| if !q.borrow().is_empty() || Rc::strong_count(q) == 1 { Some(()) } else { cx.vm().ext.files.dry(q); None }).await; let mut q = q.borrow_mut(); let k = n.min(q.len()); q.drain(..k).collect() }

/// `code`: how it ended, less than 0 is the signal that did it. `native`: a child of native code, which waits for it itself. `tty`: the terminal in front of it.
pub struct Proc { pid: u32, /* whose child it is, if its program is its own child at times (a64/child.rs) */ of: u32, /* and in which realm that is: it hears of the end */ realm: u16, cx: Cx, job: Option<Job>, code: Rc<Cell<Option<i32>>>, native: bool, tty: Option<Rc<Pty>> }
const HUP: i32 = 1;
const INT: i32 = 2;
const TERM: i32 = 15;

/// Programs that a phone does not have, or that are not for apps
pub fn hidden(n: &str) -> bool { matches!(n, "fps" | "game" | "gl" | "cores" | "web" | "rotate" | "rate" | "help" | "start" | "stop") }
/// May a program of an app do this? The answer of a phone if not: exit code and complaint.
pub fn refused(name: &str, a: &[String]) -> Option<(i32, String)> {
    let w = |i: usize| a.get(i).map_or("", |x| x.as_str());
    let deny = |s: String| Some((255, s));
    match name {
        "fps" | "game" | "gl" | "cores" | "web" | "rotate" | "rate" | "help" => Some((127, format!("/system/bin/sh: {}: inaccessible or not found\n", a[0]))),
        "input" | "monkey" | "uiautomator" | "svc" | "content" | "appops" | "ime" | "run-as" | "start" | "stop" => deny(format!("{name}: Permission denied\n")),
        "reboot" => Some((1, "reboot: Operation not permitted\n".into())),
        "screencap" => Some((1, "Capturing failed.\n".into())),
        "setprop" => Some((1, format!("setprop: failed to set property '{}' to '{}'\n", w(1), w(2)))),
        "dumpsys" => deny(format!("Permission Denial: can't dump {} from pid=4321, uid=10085 due to missing android.permission.DUMP permission\n", if w(1).is_empty() { "services" } else { w(1) })),
        "cmd" if w(1) != "package" => deny(format!("cmd: Failure calling service {}: Operation not permitted\n", w(1))),
        "cmd" | "pm" => { let k = if name == "cmd" { 2 } else { 1 }; if matches!(w(k), "" | "list" | "path" | "has-feature" | "get-install-location" | "get-max-users" | "resolve-activity" | "query-activities") { None } else { deny(format!("\nException occurred while executing '{}':\njava.lang.SecurityException: Neither user 10085 nor current process has the permission for this\n", w(k))) } }
        "am" => if matches!(w(1), "" | "start" | "start-activity" | "broadcast" | "startservice" | "start-service" | "stopservice" | "get-current-user" | "to-uri" | "to-intent-uri") { None } else { deny(format!("\nException occurred while executing '{}':\njava.lang.SecurityException: Permission Denial: {} from pid=4321, uid=10085\n", w(1), w(1))) },
        "settings" if matches!(w(1), "put" | "delete" | "reset") => deny("\nException occurred while executing:\njava.lang.SecurityException: Permission denial: writing to settings requires:android.permission.WRITE_SECURE_SETTINGS\n".into()),
        _ => None,
    }
}
/// May whoever wants this run what we have built in, or a script, which is read by the shell that is built in? That makes no system calls, so no filter would hold it back: it is not for
/// somebody who relies on one.
pub fn barred(cx: &Cx, prog: &str) -> bool {
    let no = !cx.0.jail.borrow().open();
    if no { cx.vm().log(5, "seccomp", &format!("{prog} is built in, and a filter for system calls could not hold it back: it does not start")); }
    no
}
/// The program that the image has for such a one, if it has any: that makes system calls like all others
pub fn real(cx: &Cx, prog: &str) -> Option<String> { if cx.0.jail.borrow().open() { return None; } crate::a64::proc::real_tool(cx.vm(), prog.rsplit('/').next().unwrap_or("")).map(|f| f.into()) }
/// Can this be started? An error number if not.
fn there(cx: &Cx, prog: &str, cwd: &str) -> Result<(), i32> {
    let n = prog.rsplit('/').next().unwrap_or("");
    let known = !hidden(n) && cmds::file(cx, n);
    let ours = |by: &str| if real(cx, by).is_none() && barred(cx, prog) { Err(13) } else { Ok(()) };
    if !prog.contains('/') { return if known { ours(n) } else { Err(2) }; }
    if known && ["/system/bin/", "/vendor/bin/", "/bin/"].iter().any(|d| prog.strip_prefix(d) == Some(n)) { return ours(n); }
    let p = crate::vfs::norm(&if prog.starts_with('/') { prog.into() } else { format!("{cwd}/{prog}") });
    cmds::stat(cx, &p, true)?;
    // scripts are read by the shell, programs get a process of their own
    let f = &mut cx.vm().ext.files;
    let fd = f.open(&p, 0, 0)?;
    let mut b = [0u8; 20];
    let r = f.read(fd, &mut b, Some(0), &mut |_| {});
    let _ = f.close(fd);
    match r { Ok(Some(n)) if n > 1 && &b[..2] == b"#!" => ours("sh"), Ok(Some(20)) if &b[..5] == b"\x7fELF\x02" && b[18] == 183 => Ok(()), Ok(Some(_)) if &b[..4] == b"\x7fELF" => Err(8), _ => Err(13) }
}
/// A file or a pipe that somebody else has open, too. Where writing goes on is the same for both, and a pipe has one reader or writer then, not two: its other side sees
/// the end although a shell keeps for itself what it hands to a program. It is closed when the last one lets it go.
pub struct Held { left: Rc<RefCell<Vec<Fd>>>, f: Option<Fd> }
impl Drop for Held { fn drop(&mut self) { self.left.borrow_mut().extend(self.f.take()); } }
impl Held {
    // (it has a number only for that moment)
    fn with<T>(&self, cx: &Cx, g: impl FnOnce(&mut Vm, i32) -> T) -> Option<T> { let vm = cx.vm(); let n = vm.ext.files.add_fd(self.f.clone()?); let r = g(vm, n); vm.ext.files.fds[n as usize] = None; Some(r) }
    pub fn same(&self, o: &Held) -> bool { matches!((&self.f, &o.f), (Some(a), Some(b)) if Rc::ptr_eq(a, b)) }
    /// Some bytes, nothing at the end.
    pub async fn read(&self, cx: &Cx, n: usize) -> Vec<u8> {
        cx.until(|| self.with(cx, |vm, i| vm.ext.files.readable(i)).unwrap_or(true).then_some(())).await;
        let mut v = vec![0; n];
        let k = self.with(cx, |vm, i| { let h = &mut vm.host; vm.ext.files.read(i, &mut v, None, &mut |b| h.random(b)) }).and_then(|r| r.ok().flatten()).unwrap_or(0);
        v.truncate(k);
        v
    }
    /// False if nobody reads it any more.
    pub async fn write(&self, cx: &Cx, b: &[u8]) -> bool {
        let mut b = b;
        while !b.is_empty() {
            match cx.until(|| match self.with(cx, |vm, i| vm.ext.files.write(i, &b[..b.len().min(FULL)], None)) { Some(Err(EAGAIN)) => None, r => Some(r) }).await { Some(Ok(n)) if n > 0 => b = &b[n..], _ => return false }
        }
        true
    }
}
/// What jobs have let go is closed now. Was there anything?
fn settle(vm: &mut Vm) -> bool { let l = vm.ext.files.left.take(); let any = !l.is_empty(); for f in l { vm.ext.files.end(f, false); } any }
/// What the shell makes of an open file
fn io_of(vm: &Vm, f: &Fd, out: bool) -> Io {
    match &f.borrow().kind {
        FKind::Log(p) => Io::Say(*p),
        FKind::File(_) | FKind::Mem(_) | FKind::Chan(..) => Io::Open(Rc::new(Held { left: vm.ext.files.left.clone(), f: Some(f.clone()) })),
        FKind::Pty(e) if out => Io::Tty(e.p.out.clone()),
        _ => Io::Null,
    }
}
/// The number of the next program
pub fn number(vm: &mut Vm) -> u32 {
    let mut b = [0; 4];
    // (a program does not know which numbers the others have: it takes one that hardly anybody has)
    let pid = if vm.proc().exe.is_empty() { vm.next_seq as u32 % 20_000 + 5000 } else { vm.host.random(&mut b); u32::from_le_bytes(b) % 4_000_000 + 25_000 };
    vm.next_seq += 1;
    pid
}
fn add(vm: &mut Vm, p: Proc) { vm.ext.adb.get_or_insert_with(Default::default).jobs.push(p); }

// ---- children of native code (a64/child.rs) ----
/// Can this be started from there? An error number if not
pub fn able(vm: &mut Vm, prog: &str, dir: &str) -> Result<(), i32> { let cx = Conn::new().cx; let p = if prog.contains('/') { prog.to_string() } else { format!("./{prog}") }; *cx.0.own.borrow_mut() = Some(VecDeque::new()); *cx.0.jail.borrow_mut() = vm.t().jail.clone(); Probe { vm }.with(&cx, |cx| there(cx, &p, dir)) }
/// One that has ended without becoming a program
pub fn over(vm: &mut Vm, pid: u32, of: u32, code: i32) { let realm = vm.realm(); add(vm, Proc { pid, of, realm, cx: Conn::new().cx, job: None, code: Rc::new(Cell::new(Some(code))), native: true, tty: None }); let me = vm.t().id; bell(vm, me, of, realm); }
/// What a program finds open: the first three, and others with their numbers
pub struct Has { pub f: [Option<Fd>; 3], pub more: Vec<(i32, Fd)>, /* signals that it does not hear, and those that are held back */ pub deaf: u64, pub held: u64, /* what it has given up (a64/seccomp.rs) */ pub jail: Jail }
pub fn launch(vm: &mut Vm, who: crate::a64::child::Who, argv: Vec<String>, env: Vec<String>, dir: String, Has { f, more, deaf, held, jail }: Has) -> Result<(), i32> {
    let cx = Conn::new().cx;
    cx.0.next.set(who.pid << 12);
    cx.0.pid.set((who.pid, who.of));
    cx.0.mask.set((held, deaf));
    *cx.0.jail.borrow_mut() = jail;
    cx.0.loose.set(true);
    *cx.0.own.borrow_mut() = Some(VecDeque::new());
    let tty = f.iter().flatten().chain(more.iter().map(|x| &x.1)).find_map(|f| f.borrow().tty().filter(|e| !e.master).map(|e| e.p.clone()));
    cx.0.left.set((who.mask, vm.proc().reaper));
    for (n, x) in &more {
        let same = |y: &Fd| Rc::ptr_eq(x, y);
        let twin = f.iter().position(|y| y.as_ref().is_some_and(same)).map(|i| i as i32).or_else(|| more.iter().find(|y| same(&y.1)).map(|y| y.0).filter(|y| y != n));
        if let Some(t) = twin { cx.0.words.borrow_mut().push(format!("{n} {t}")); continue; }
        match &*x.borrow() {
            f @ OpenFile { kind: FKind::Chan(Some(i), Some(o)), .. } if f.whole() => { cx.0.lines.borrow_mut().push((*n, f.flags, f.path.clone(), i.clone(), o.clone())); continue; }
            OpenFile { kind: FKind::Dir, flags, path, .. } => { cx.0.words.borrow_mut().push(format!("{n} d {flags} {path}")); continue; }
            _ => {}
        }
        if cx.0.more.borrow().len() == 16 { continue; }
        let k = match &x.borrow().kind { FKind::Pty(e) if !e.master => "t", FKind::Chan(Some(_), None) => "r", FKind::Chan(None, _) => "w", FKind::Chan(..) => "b", FKind::File(_) | FKind::Mem(_) | FKind::Null => ["r", "w", "b", "b"][x.borrow().flags as usize & 3], _ => continue };
        let io = if matches!(k, "r" | "w" | "b") { io_of(vm, x, k == "w") } else { Io::Null };
        cx.0.more.borrow_mut().push((format!("{n} {k}"), io));
    }
    // (the keys are for somebody else)
    let quiet = tty.is_some() && f[0].as_ref().is_none_or(|f| f.borrow().tty().is_none());
    cx.0.group.set(who.group);
    let io = |k: usize| f[k].as_ref().map_or(Io::Null, |x| io_of(vm, x, k > 0));
    let fd = Fds { i: io(0), o: io(1), e: io(2) };
    let code: Rc<Cell<Option<i32>>> = Default::default();
    let (c, k, t) = (cx.clone(), code.clone(), tty.clone());
    // its end of the terminal is open for as long as it runs
    let held = tty.as_ref().map(|p| crate::pty::End::new(p, false));
    let job: Job = Box::pin(async move {
        let mut sh = Sh::new(c);
        sh.environment(env);
        sh.cwd = crate::vfs::norm(&dir);
        if quiet { *sh.cx.0.tty.borrow_mut() = t.clone(); }
        let r = match &t { Some(t) if !quiet => super::sh::terminal(&mut sh, argv, t, fd).await, _ => cmds::run(&mut sh, argv, fd).await };
        drop(held);
        k.set(Some(sh.over.unwrap_or(r) & 255));
    });
    // (0: nobody waits for it)
    let realm = vm.realm();
    add(vm, Proc { pid: who.pid, of: if who.of == 1 { 0 } else { who.of }, realm, cx, job: Some(job), code, native: true, tty });
    Ok(())
}
/// Does one of them still run?
pub fn working(vm: &Vm) -> bool { vm.ext.adb.as_ref().is_some_and(|s| s.jobs.iter().any(|p| p.job.is_some())) }
/// The job that a process belongs to which is somewhere further down (`vfs::Kid`)
fn far(vm: &mut Vm, pid: u32) -> Option<Cx> { let by = vm.ext.files.kids.get(&pid)?.by; vm.ext.adb.as_ref()?.jobs.iter().find(|p| p.job.is_some() && p.cx.id() == by).map(|p| p.cx.clone()) }
/// What such a process has in /proc under this name goes into the queue, as the file of a message. False: there is none
pub fn want(vm: &mut Vm, pid: u32, name: String, to: crate::vfs::Queue) -> bool { far(vm, pid).map(|cx| cx.0.wants.borrow_mut().push((pid, name, to))).is_some() }
/// Is there a job with this number that is not over?
pub fn runs(vm: &mut Vm, pid: u32) -> bool { vm.ext.adb.as_ref().is_some_and(|s| s.jobs.iter().any(|p| p.job.is_some() && (p.pid == pid || p.cx.0.pid.get().0 == pid))) }
/// The group of one of them, and setpgid for it if there is a new one
pub fn group(vm: &mut Vm, pid: u32, new: u32) -> Option<u32> { let p = vm.ext.adb.as_ref()?.jobs.iter().find(|p| p.native && p.pid == pid)?; if new != 0 { p.cx.0.group.set(new); } Some(p.cx.0.group.get()) }
/// This one goes on under the number of somebody who was there before
pub fn stands(vm: &mut Vm, pid: u32, who: (u32, u32)) { if let Some(p) = vm.ext.adb.as_ref().and_then(|s| s.jobs.iter().find(|p| p.pid == pid)) { p.cx.0.pid.set(who); } }
/// Is this job in front of its terminal?
pub fn front(t: &Pty, group: u32) -> bool { let f = t.front.get(); f == 0 || f == group }
/// A key of the terminal ends programs, or its window has another size: for those in front
pub fn strike(vm: &mut Vm, t: &Rc<Pty>, sig: u8) {
    if let Some(s) = &vm.ext.adb { for p in s.jobs.iter().filter(|p| p.job.is_some() && p.cx.0.tty.borrow().as_ref().is_some_and(|x| Rc::ptr_eq(x, t)) && front(t, p.cx.0.group.get())) { p.cx.0.sig.set(sig); } }
}
/// This one is at its end: nobody waits for its children any more
pub fn leave(vm: &mut Vm, pid: u32) {
    let Some(s) = &mut vm.ext.adb else { return };
    s.jobs.retain(|p| p.of != pid || p.job.is_some());
    for p in &mut s.jobs { if p.of == pid { p.of = 0; } }
}
/// The child that somebody waits for: `who` as waitpid has it. None: there is no such child; Some(None): it still runs. `keep`: somebody else asks again
pub fn ended(vm: &mut Vm, who: i32, keep: bool) -> Option<Option<(u32, i32)>> {
    let of = crate::a64::child::me(vm);
    let l = &mut vm.ext.adb.as_mut()?.jobs;
    let mine = |p: &Proc| p.native && p.of == of && (who == -1 || who == 0 || p.pid == who.unsigned_abs() || who < 0 && p.cx.0.group.get() == who.unsigned_abs());
    if !l.iter().any(mine) { return None; }
    let Some(i) = l.iter().position(|p| mine(p) && p.job.is_none() && p.code.get().is_some()) else { return Some(None) };
    let r = (l[i].pid, l[i].code.get().unwrap());
    if !keep { l.remove(i); }
    Some(Some(r))
}
/// kill(2) for a program that the app has started, for all that belong to it, or for processes further down. None: it is none of these.
pub fn kill(vm: &mut Vm, who: i32, sig: i32) -> Option<i64> {
    let near = direct(vm, who, sig);
    let group = if who == 0 { vm.proc().who.group } else { who.unsigned_abs() };
    if who == -1 || group == 0 { return near; }
    let v: Vec<u32> = vm.ext.files.kids.iter().filter(|(p, k)| k.by != 0 && if who > 0 { **p == group } else { k.group == group }).map(|x| *x.0).collect();
    let mut any = near.is_some();
    for pid in v {
        // (the program of a job itself has heard it)
        if vm.ext.adb.as_ref().is_some_and(|s| s.jobs.iter().any(|p| p.cx.0.pid.get().0 == pid && (p.pid == pid || p.cx.0.real.get()))) && near.is_some() { continue; }
        let Some(cx) = far(vm, pid) else { continue };
        any = true;
        if (1..65).contains(&sig) { cx.0.struck.borrow_mut().push((pid, sig as u8)); }
    }
    any.then_some(0)
}
fn direct(vm: &mut Vm, who: i32, sig: i32) -> Option<i64> {
    let own = if who == 0 && !vm.proc().exe.is_empty() { vm.proc().who.group } else { who.unsigned_abs() };
    let l = &mut vm.ext.adb.as_mut()?.jobs;
    let (mut any, mut hit) = (false, vec![]);
    for p in l.iter_mut().filter(|p| who != -1 && own != 0 && (who != 0 && p.pid == own || who <= 0 && p.native && p.cx.0.group.get() == own)) {
        any = true;
        // (a program hears it itself, except for what nobody can hear)
        if p.job.is_some() && p.cx.0.real.get() && matches!(sig, 1..=8 | 10..=18 | 20..=64) { p.cx.0.hits.set(p.cx.0.hits.get() | 1 << (sig - 1)); continue; }
        // to stop and go on, a change of the window, and what nobody hears
        if matches!(sig, 0 | 17..=23 | 28) || p.job.is_none() { continue; }
        p.code.set(Some(-sig));
        hit.push((p.job.take(), p.native, p.of, p.realm));
    }
    for (j, native, of, realm) in hit { drop(j); settle(vm); wake_io(vm); if native { let me = vm.t().id; bell(vm, me, of, realm); } }
    any.then_some(0)
}
/// SIGCHLD for `of` in this realm, if it listens for that. `me`: the thread that has ended somebody, or 0
fn bell(vm: &mut Vm, me: u32, of: u32, realm: u16) {
    const CHLD: u32 = 17;
    if crate::a64::child::tell(vm, of, CHLD) || of != crate::a64::child::me(vm) { return; }
    // (whoever had the last turn may belong to another one)
    let Some(main) = vm.main_of(realm) else { return };
    if vm.cur.is_null() || !vm.proc().sigs.get(&crate::a64::signal::at(realm, CHLD)).is_some_and(|h| h[0] > 1) && !crate::a64::signal::held(vm, CHLD) { return; }
    let to = crate::a64::signal::any(vm, main, CHLD);
    crate::a64::signal::send(vm, me, to, CHLD);
}

/// java.lang.UNIXProcess.forkAndExec(program, arguments, count, environment, count, directory, descriptors, redirectErrorStream)
fn start(vm: &mut Vm, a: A) -> NRes {
    let text = |vm: &Vm, r: u32| -> Vec<String> { if r == 0 { return vec![]; } let b = vm.heap.bytes(r); let b = b.strip_suffix(&[0]).unwrap_or(b); if b.is_empty() { vec![] } else { b.split(|c| *c == 0).map(|x| String::from_utf8_lossy(x).into_owned()).collect() } };
    let prog = text(vm, a.r(1)).concat();
    let mut argv = vec![prog.clone()];
    // arguments may be empty, so the count says how many there are
    let block = vm.heap.bytes(a.r(2)).to_vec();
    argv.extend(block.split(|c| *c == 0).take(a.u(3) as usize).map(|x| String::from_utf8_lossy(x).into_owned()));
    let env = if a.r(4) == 0 { None } else { Some(text(vm, a.r(4))) };
    let dir = if a.r(6) == 0 { vm.proc().cwd.clone() } else { text(vm, a.r(6)).concat() };
    let (fds, joined) = (a.r(7), a.z(8));
    let cx = Conn::new().cx;
    let me = vm.t().id;
    cx.0.shell.set(vm.ext.fw.callers.iter().any(|c| c.0 == me && c.1 == SHELL as i32));
    // only what looks at the virtual machine alone is used until the job runs
    let say = |e: i32| crate::natives::lang::err("Ljava/io/IOException;", format!("error={e}, {}", strerror(e)));
    // (Java starts a process without a system call, and a filter may forbid that: clone, then execve)
    if let Some(e) = [(220, [17, 0, 0, 0, 0, 0]), (221, [0; 6])].into_iter().find_map(|(n, a)| crate::a64::seccomp::denied(vm, n, a)) { return say(e); }
    *cx.0.jail.borrow_mut() = vm.t().jail.clone();
    let mut probe = Probe { vm };
    if let Err(e) = probe.with(&cx, |cx| { if !dir.is_empty() && !cmds::dir(cx, &dir) { return Err(2); } there(cx, &prog, &dir) }) { return say(e); }
    let vm = probe.vm;
    if vm.ext.adb.is_none() { vm.ext.adb = Some(Default::default()); }
    // our ends of the three pipes
    let mut end = |vm: &mut Vm, i: u32, out: bool| -> Result<Io, i32> {
        let at = 8 + i * 4;
        let fd = vm.heap.r32(fds, at) as i32;
        // a file that Java has opened for this stays Java's. The number must not come back: it would be taken for our end of a pipe, and closed a second time
        // when the program is over, whatever has that number by then
        vm.heap.w32(fds, at, u32::MAX);
        if fd >= 0 { let f = vm.ext.files.get(fd)?; return Ok(io_of(vm, &f, out)); }
        let q: Queue = Default::default();
        let k = if out { FKind::Chan(Some(q.clone()), None) } else { FKind::Chan(None, Some(q.clone())) };
        let n = vm.ext.files.add(OpenFile { kind: k, pos: 0, flags: if out { 0 } else { 1 }, path: String::new() });
        vm.heap.w32(fds, at, n as u32);
        Ok(Io::Queue(Rc::new(End(q))))
    };
    let io = (|| { let i = end(vm, 0, false)?; let o = end(vm, 1, true)?; let e = if joined { o.clone() } else { end(vm, 2, true)? }; Ok(Fds { i, o, e }) })();
    let fd: Fds = match io { Ok(f) => f, Err(e) => return say(e) };
    let pid = number(vm);
    cx.0.next.set(pid << 12);
    cx.0.pid.set((pid, crate::a64::child::first()));
    // (an app holds back some, and what it starts begins like that)
    cx.0.mask.set((crate::a64::proc::QUIET, crate::a64::signal::deaf(vm)));
    *cx.0.own.borrow_mut() = Some(VecDeque::new());
    let code: Rc<Cell<Option<i32>>> = Default::default();
    let (c, k) = (cx.clone(), code.clone());
    let who = if cx.0.shell.get() { "shell" } else { "u0_a85" };
    // what the app has set for itself its programs have, too
    let mut own: Vec<String> = [("USER", who), ("LOGNAME", who), ("PATH", "/system/bin:/system/xbin")].map(|(n, v)| format!("{n}={v}")).into();
    if !cx.0.shell.get() { own.extend(crate::a64::proc::environ(vm)); }
    let job: Job = Box::pin(async move {
        let mut sh = Sh::new(c);
        match env { Some(v) => sh.environment(v), None => sh.inherit(own) }
        sh.cwd = if dir.is_empty() { "/".into() } else { crate::vfs::norm(&dir) };
        let r = cmds::run(&mut sh, argv, fd).await;
        k.set(Some(sh.over.unwrap_or(r) & 255));
    });
    if vm.trace & crate::vm::T_NATIVE != 0 { vm.log(3, "exec", &format!("{pid}: {prog}")); }
    let realm = vm.realm();
    vm.ext.adb.as_mut().unwrap().jobs.push(Proc { pid, of: 4321, realm, cx, job: Some(job), code, native: false, tty: None });
    Ok(pid as u64)
}
/// A program that has the terminal, for as long as it does: it hears of Ctrl-C itself
struct Busy(Cx);
impl Busy { fn new(cx: &Cx) -> Busy { cx.0.busy.set(cx.0.busy.get() + 1); Busy(cx.clone()) } }
impl Drop for Busy { fn drop(&mut self) { self.0.0.busy.set(self.0.0.busy.get() - 1); } }
/// A program for ARM64, with a process of its own. Its exit code. Children that it leaves behind go on without anybody who waits for them.
pub async fn program(cx: &Cx, path: String, cwd: String, args: Vec<String>, env: Vec<String>, fd: Fds) -> i32 {
    let code: Rc<Cell<Option<i32>>> = Default::default();
    let mut job: Job = Box::pin(serve(cx.clone(), path, cwd, args, env, fd, code.clone()));
    let more = std::future::poll_fn(|w| match job.as_mut().poll(w) { std::task::Poll::Ready(_) => std::task::Poll::Ready(false), _ if code.get().is_some() => std::task::Poll::Ready(true), _ => std::task::Poll::Pending }).await;
    if more { add(cx.vm(), Proc { pid: 0, of: 0, realm: 0, cx: cx.clone(), job: Some(job), code: Default::default(), native: true, tty: None }); }
    code.get().unwrap_or(128 + 13)
}
/// What it reads and writes is handed on until nobody of it is left. `code`: how it has ended itself
async fn serve(cx: Cx, path: String, cwd: String, args: Vec<String>, env: Vec<String>, fd: Fds, code: Rc<Cell<Option<i32>>>) {
    let cx = &cx;
    let f = &mut cx.vm().ext.files;
    let dirs: Vec<String> = env.iter().filter_map(|e| e.strip_prefix("LD_LIBRARY_PATH=")).flat_map(|v| v.split(':')).chain(path.rsplit_once('/').map(|x| x.0)).filter(|d| !d.is_empty()).map(|d| d.to_string()).collect();
    let (names, libs) = (f.fs.names(), f.archives());
    cx.system(|vm| vm.ext.files.unpack_for(&path, &dirs));
    let who = if cx.app() { String::new() } else { cx.vm().ext.files.watch.user.borrow().clone().unwrap_or("shell".into()) };
    // a terminal in front of it: which of the three lead there
    let t = cx.0.tty.borrow().clone();
    let on = t.as_ref().map_or(0, |t| { let to = |o: &Io| matches!(o, Io::Tty(q) if Rc::ptr_eq(q, &t.out)) as u8; matches!(&fd.i, Io::Keys(p) if Rc::ptr_eq(p, t)) as u8 | to(&fd.o) << 1 | to(&fd.e) << 2 });
    let more = cx.0.more.take();
    let t = t.filter(|_| on != 0 || more.iter().any(|x| x.0.ends_with('t'))).map(|p| crate::pty::End::new(&p, false));
    let tty = t.as_ref().map_or(String::new(), |t| t.p.describe(on));
    let mut size = t.as_ref().map(|t| t.p.size.get());
    // (what it says and what it complains about stay in their order if both go to the same place)
    let mut far: Vec<String> = more.iter().map(|x| x.0.clone()).collect();
    // (one of several that a script starts has a number that nobody else knows)
    let (pid, of) = match cx.0.pid.get() { (0, _) => (number(cx.vm()), crate::a64::child::first()), (p, _) if !cx.0.real.get() => (number(cx.vm()), p), p => p };
    let (held, deaf) = cx.0.mask.get();
    // the servers that the device has are there for it, too, and the other way round
    let mut kin = super::kin::Kin::parent(cx.id());
    let open = kin.say(&mut cx.vm().ext.files, false).map_or(String::new(), |b| String::from_utf8_lossy(&b).into_owned());
    for (n, flags, path, i, o) in cx.0.lines.take() { far.push(format!("{n} m {} {flags} {path}", kin.lend(Some(i), Some(o)))); }
    far.extend(cx.0.words.take());
    far.extend(fd.o.same(&fd.e).then(|| "2 1".into()));
    // (it is known before it says anything, and its first word about itself takes the place of this)
    let group = if cx.0.real.get() { cx.0.group.get() } else { pid };
    let kid = crate::vfs::Kid { of, group, tty: t.is_some(), mask: cx.0.left.get().0, jail: cx.0.jail.borrow().mode() as u32, cwd: cwd.clone(), exe: path.clone(), line: args.clone(), by: 0 };
    kin.hear(&mut cx.vm().ext.files, &[&b"k"[..], &pid.to_le_bytes(), kid.text().as_bytes()].concat());
    let p = crate::vm::Program { me: [pid as u64, of as u64, held, deaf, group as u64, cx.0.left.get().0 as u64, cx.0.left.get().1 as u64], path, cwd, who, tty, more: far, args, env, names, libs, open, jail: cx.0.jail.borrow().text() };
    let r = match cx.vm().host.launch(&p) { Ok(r) => r, Err(e) => { kin.over(&mut cx.vm().ext.files); fd.e.write(cx, format!("/system/bin/sh: {}: {}\n", p.path, strerror(e)).as_bytes()).await; code.set(Some(126)); return; } };
    let r = RefCell::new(r);
    // (and a piece that it had no room for)
    let kin = RefCell::new((kin, None));
    // nothing is read for it before it asks: what it does not want is still there for whoever started it
    let hungry = Cell::new(false);
    let input = async { while on & 1 == 0 { cx.until(|| hungry.take().then_some(())).await; let b = fd.i.read(cx, FULL).await; let mut b = &b[..]; if b.is_empty() { break; } while !b.is_empty() { match cx.until(|| match r.borrow_mut().put(b) { Some(0) => None, x => Some(x) }).await { Some(n) => b = &b[n..], None => return } } } r.borrow_mut().shut(); };
    let errors = async { while let Some(b) = cx.until(|| match r.borrow_mut().get(1) { Some(b) if b.is_empty() => None, x => Some(x) }).await { if !fd.e.write(cx, &b).await { r.borrow_mut().leave(1); break; } } };
    let _busy = t.as_ref().map(|_| Busy::new(cx));
    let asked = Cell::new(false);
    let wants: Vec<Cell<bool>> = more.iter().map(|_| Cell::new(false)).collect();
    let inputs: Vec<usize> = (0..more.len()).filter(|i| more[*i].0.ends_with(['r', 'b'])).collect();
    let more = RefCell::new(more.into_iter().map(|x| Some(x.1)).collect::<Vec<_>>());
    let out = async {
        let (mut b, mut heard): (Vec<u8>, bool) = (vec![], true);
        while let Some(x) = cx.until(|| match r.borrow_mut().get(0) { Some(b) if b.is_empty() => None, x => Some(x) }).await {
            b.extend(x);
            while let Some(n) = b.get(..4).map(|h| 4 + u32::from_le_bytes([h[0], h[1], h[2], 0]) as usize).filter(|n| *n <= b.len()) {
                let kind = b[3];
                let d: Vec<u8> = b.drain(..n).skip(4).collect();
                match kind {
                    16.. => {
                        let i = kind as usize & 15;
                        if kind >= 48 { if let Some(w) = wants.get(i) { w.set(true); } continue; }
                        let io = more.borrow().get(i).cloned().flatten();
                        if let Some(io) = io { if !d.is_empty() { io.write(cx, &d).await; } }
                        if d.is_empty() { if let Some(x) = more.borrow_mut().get_mut(i) { *x = None; } cx.moved(); }
                    }
                    0 => if let Some(t) = &t { cx.until(|| t.room().then_some(())).await; t.p.show(&d); cx.moved(); },
                    // (it goes on until it writes again: whether that ends it is up to the program)
                    1 => if heard && !fd.o.write(cx, &d).await { heard = false; cx.until(|| r.borrow_mut().tell(5, &[]).then_some(())).await; },
                    2 => asked.set(true),
                    4 => hungry.set(true),
                    5 => code.set(d.first_chunk().map(|b| i32::from_le_bytes(*b))),
                    7 => { kin.borrow_mut().0.hear(&mut cx.vm().ext.files, &d); cx.moved(); }
                    6 => if let Some(s) = d.first().filter(|_| cx.0.real.get()) { cx.0.sent.set(cx.0.sent.get() | 1 << (s - 1)); },
                    _ => if let Some(t) = t.as_ref().filter(|_| d.len() == crate::pty::SIZE) { t.p.setup(&d); },
                }
            }
        }
    };
    let keys = async { if let Some(t) = &t { let mut b = vec![0; 1024]; loop {
        let n = cx.until(|| if asked.get() && front(&t.p, cx.0.group.get()) { t.read(&mut b).unwrap_or(Some(0)) } else { None }).await;
        asked.set(false);
        cx.until(|| r.borrow_mut().tell(1, &b[..n]).then_some(())).await;
    } } };
    let feed = async |i: usize| loop {
        cx.until(|| wants[i].take().then_some(())).await;
        let io = more.borrow()[i].clone();
        let b = match io { Some(io) => io.read(cx, 4000).await, None => vec![] };
        cx.until(|| r.borrow_mut().tell(16 + i as u8, &b).then_some(())).await;
        if b.is_empty() { return; }
    };
    let mut feeds: Vec<_> = inputs.into_iter().map(|i| (i, Some(Box::pin(feed(i))))).collect();
    let (mut input, mut o, mut e, mut keys) = (Some(Box::pin(input)), Some(Box::pin(out)), Some(Box::pin(errors)), Box::pin(keys));
    std::future::poll_fn(|w| {
        if let Some(t) = &t {
            let now = t.p.size.get();
            if size != Some(now) && r.borrow_mut().tell(2, &now.map(u16::to_le_bytes).concat()) { size = Some(now); }
            let s = cx.0.sig.get();
            if s != 0 && r.borrow_mut().tell(3, &[s]) { cx.0.sig.set(0); }
        }
        while cx.0.hits.get() != 0 {
            let h = cx.0.hits.get();
            if !r.borrow_mut().tell(4, &[h.trailing_zeros() as u8 + 1]) { break; }
            cx.0.hits.set(h & (h - 1));
            cx.0.sent.set(cx.0.sent.get() | h & h.wrapping_neg());
        }
        if o.as_mut().is_some_and(|f| f.as_mut().poll(w).is_ready()) { o = None; }
        if e.as_mut().is_some_and(|f| f.as_mut().poll(w).is_ready()) { e = None; }
        let (k, held) = &mut *kin.borrow_mut();
        for (pid, sig) in cx.0.struck.take() { k.strike(pid, sig); }
        for (pid, name, q) in cx.0.wants.take() { k.want(pid, &name, q); }
        while let Some(b) = held.take().or_else(|| k.say(&mut cx.vm().ext.files, false)) { if !r.borrow_mut().tell(7, &b) { *held = Some(b); break; } cx.moved(); }
        // (these wait for what `out` has heard)
        if input.as_mut().is_some_and(|f| f.as_mut().poll(w).is_ready()) { input = None; }
        if t.is_some() { let _ = keys.as_mut().poll(w); }
        // (what goes both ways the program may have closed meanwhile)
        for (i, f) in &mut feeds { if f.as_mut().is_some_and(|f| f.as_mut().poll(w).is_ready()) || more.borrow()[*i].is_none() { *f = None; } }
        // (what it has said last may still be on its way when it is over)
        if o.is_none() && e.is_none() { std::task::Poll::Ready(()) } else { std::task::Poll::Pending }
    }).await;
    cx.vm().ext.files.fs.links();
    kin.borrow_mut().0.over(&mut cx.vm().ext.files);
    for _ in 0..1000 { if let Some(c) = r.borrow_mut().code() { if c > 127 { cx.vm().log(5, "exec", &format!("{} ended with {c}", p.path)); } code.set(code.get().or(Some(c))); return; } cx.sleep(2_000_000).await; }
}
/// All that apps have started ends here: another one is about to take the place of this one.
pub fn end(vm: &mut Vm) { let j = vm.ext.adb.as_mut().map(|s| std::mem::take(&mut s.jobs)); drop(j); }
/// `Cx` reaches everything through the machine, which a native method does not have; for questions about files a machine around the same virtual machine will do.
struct Probe<'a> { vm: &'a mut Vm }
impl Probe<'_> { fn with<T>(&mut self, cx: &Cx, f: impl FnOnce(&Cx) -> T) -> T { cx.0.vm.set(self.vm); let r = f(cx); cx.0.vm.set(std::ptr::null_mut()); r } }

/// Let the jobs go on. Returns when to come back, in ns from now.
pub fn tick(m: &mut Machine) -> u64 {
    let mut next = if settle(&mut m.vm) { 0 } else { u64::MAX };
    let mut jobs = match &mut m.vm.ext.adb { Some(s) if !s.jobs.is_empty() => std::mem::take(&mut s.jobs), _ => return next };
    let mut w = Context::from_waker(Waker::noop());
    let mut rang = vec![];
    // (in a program they have a list of open files of their own: that of the program is another one whenever one of its children goes on)
    let own = |m: &mut Machine| { let p = m.vm.proc(); if !p.exe.is_empty() { std::mem::swap(&mut p.spare, &mut m.vm.ext.files.fds); } };
    own(m);
    // (somebody has pressed Ctrl-C: all who are in front of that terminal hear it)
    let hit: Vec<Rc<Pty>> = jobs.iter().filter_map(|p| p.tty.clone()).filter(|t| t.hit.take()).collect();
    for p in jobs.iter_mut() {
        p.cx.0.m.set(m);
        if let (Some(t), Some(_)) = (&p.tty, &p.job) {
            // somebody has closed the window, or pressed Ctrl-C (our shell looks for that itself, and a program that has the terminal gets a signal)
            if t.inp.shut.get() { p.code.set(Some(-HUP)); p.job = None; }
            else if hit.iter().any(|x| Rc::ptr_eq(x, t)) && !t.shell.get() && front(t, p.cx.0.group.get()) { if p.cx.0.busy.get() > 0 { p.cx.0.sig.set(INT as u8); } else { p.code.set(Some(-INT)); p.job = None; } }
            if p.job.is_none() { if p.native { rang.push((p.of, p.realm)); } wake_io(&mut m.vm); }
        }
        m.vm.ext.files.watch.shell.set(!p.cx.app());
        for _ in 0..16 {
            p.cx.0.moved.set(false);
            p.cx.0.wake.set(u64::MAX);
            let done = p.job.as_mut().map(|j| j.as_mut().poll(&mut w).is_ready());
            if done == Some(true) { p.job = None; }
            if p.job.is_none() { drop(p.cx.0.more.take()); }
            for fd in p.cx.0.shut.take() { let _ = m.vm.ext.files.close(fd); }
            settle(&mut m.vm);
            if done.is_none() { break; }
            // its ends of the pipes are closed with it
            if p.job.is_none() {
                // (one that a signal from here has ended is known by that)
                let c = p.code.get().unwrap_or(-TERM);
                p.code.set(Some(if c > 128 && c < 193 && p.cx.0.sent.get() >> (c - 129) & 1 != 0 { 128 - c } else { c }));
                wake_io(&mut m.vm);
                if p.native { rang.push((p.of, p.realm)); }
                next = 0;
                break;
            }
            if p.tty.is_some() && p.cx.0.moved.get() { wake_io(&mut m.vm); }
            if !p.cx.0.moved.get() { let at = p.cx.0.wake.get(); if at != u64::MAX { next = next.min(at.saturating_sub(m.vm.host.now())); } break; }
            next = 0;
        }
    }
    m.vm.ext.files.watch.shell.set(false);
    jobs.retain(|p| p.of != 0 || p.job.is_some());
    if let Some(s) = &mut m.vm.ext.adb { jobs.append(&mut s.jobs); s.jobs = jobs; }
    own(m);
    for (of, realm) in rang { bell(&mut m.vm, 0, of, realm); }
    next
}
pub fn register(n: &mut Nats) {
    n.class("Ljava/lang/UNIXProcess;");
    n.n("initIDs", |_, _| Ok(0));
    n.n("forkAndExec", start);
    // the thread that waits for the end of a program is also the one that asks the services for it: the
    // thread that started it may be the main thread, and is likely to wait, too
    n.n("waitForProcessExit", |vm, a| {
        let pid = a.u(1);
        let p = match vm.ext.adb.as_mut().and_then(|s| s.jobs.iter_mut().find(|p| p.pid == pid)) { Some(p) => p, None => return Ok(128 + TERM as u64) };
        if p.cx.0.own.borrow().as_ref().is_some_and(|q| !q.is_empty()) {
            // first the class: if it is not ready, all of this is done again
            let c = vm.boot("Ltinydroid/Adb;");
            let t = vm.t();
            vm.ensure_init(t, c)?;
            let s = vm.ext.adb.as_mut().and_then(|s| s.jobs.iter_mut().find(|p| p.pid == pid)).and_then(|p| p.cx.0.own.borrow_mut().as_mut()?.pop_front()).unwrap_or_default();
            let s = vm.str_new(&s);
            let m = vm.method(c, "run", "(Ljava/lang/String;)V");
            return Err(Trap::call(m, &[s]).then(|_, _, _| Ok(0), &[], 0).catching().retry());
        }
        match p.code.get() {
            Some(c) => { vm.ext.adb.as_mut().unwrap().jobs.retain(|p| p.pid != pid); Ok(if c < 0 { 128 - c } else { c } as u64) }
            None => { let t = vm.t(); t.wake_at = u64::MAX; Err(Trap::Block(Wait::Io(-1, false))) }
        }
    });
    n.n("destroyProcess", |vm, a| {
        kill(vm, a.u(0) as i32, TERM);
        Ok(0)
    });
}
