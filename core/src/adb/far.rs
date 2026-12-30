//! Commands of the shell that concern another process. With a window for each app (fw/mate.rs) adb and the console talk to the home screen, and an app that was opened from there has a process of
//! its own: what is typed, tapped or asked about goes to that one, and what it says comes back.
use super::sh::{Fds, Io, Sh};
use super::{Conn, Cx, Job, Pipe};
use crate::fw::mate::{FAR, HUB};
use crate::machine::Machine;
use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::rc::Rc;
use std::task::{Context, Waker};

/// One that runs elsewhere: whose process that is, what it has said (and whether it complains), and how it has ended
struct Call { slot: u32, said: VecDeque<(bool, Vec<u8>)>, code: Option<i32> }
/// One that runs here for the home screen
struct Work { id: u32, cx: Cx, job: Option<Job>, out: [Rc<Pipe>; 2], code: Rc<Cell<i32>> }
#[derive(Default)]
pub struct Far { last: u32, calls: BTreeMap<u32, Call>, works: Vec<Work>, /* what `monkey` still has to do there */ pub left: u32 }
/// `fell`: it has not ended by itself
impl Far { pub fn gone(&mut self, slot: u32, fell: bool) { for c in self.calls.values_mut().filter(|c| c.slot == slot) { c.code.get_or_insert(fell as i32); } } }

fn piece(what: u8, id: u32, b: &[u8]) -> Vec<u8> { [&[what][..], &id.to_le_bytes(), b].concat() }

/// Which process is this for? None: it is done here. The one of the app that is named, or of the app in front
pub fn whose(cx: &Cx, name: &str, a: &[String]) -> Option<u32> {
    let m = &cx.vm().ext.fw.mate;
    if !m.on || m.slot != HUB || cx.app() { return None; }
    let named = m.others.iter().find(|(_, p)| !p.is_empty() && a.iter().skip(1).any(|x| x.strip_prefix(&p[..]).is_some_and(|r| r.is_empty() || r.starts_with('/')))).map(|x| *x.0);
    // (one that is just opening hears it as soon as it can)
    let front = || (m.front != HUB).then_some(m.front);
    let w = |i: usize| a.get(i).map_or("", |x| x);
    let am = |w: &str| matches!(w, "broadcast" | "startservice" | "start-service" | "startforegroundservice" | "start-foreground-service" | "stopservice" | "stop-service" | "stack" | "task" | "waited" | "get-config");
    match name {
        "input" | "screencap" | "uiautomator" | "wm" | "fps" | "game" | "gl" | "cores" | "web" | "rotate" | "rate" => front(),
        "ps" | "pidof" | "pgrep" | "kill" | "killall" | "pkill" | "top" => named.or_else(front),
        "dumpsys" if !matches!(w(1), "" | "-l" | "package" | "diskstats" | "battery" | "power") => named.or_else(front),
        "am" if am(w(1)) => named.or_else(front),
        "cmd" if w(1) == "activity" && am(w(2)) => named.or_else(front),
        _ => None,
    }
}
/// Whoever does not wait any more has ended it.
struct Until<'a>(&'a Cx, u32, u32);
impl Drop for Until<'_> { fn drop(&mut self) { let m = &mut self.0.vm().ext.fw.mate; if m.far.calls.remove(&self.2).is_some_and(|c| c.code.is_none()) { m.say(self.1, FAR, piece(b'k', self.2, &[])); } } }
/// Run it there. Its exit code
pub async fn run(cx: &Cx, slot: u32, cwd: &str, a: &[String], fd: &Fds) -> i32 {
    let id = {
        let m = &mut cx.vm().ext.fw.mate;
        m.far.last += 1;
        let id = m.far.last;
        m.far.calls.insert(id, Call { slot, said: VecDeque::new(), code: None });
        m.say(slot, FAR, piece(b'r', id, std::iter::once(cwd).chain(a.iter().map(|x| &x[..])).collect::<Vec<_>>().join("\0").as_bytes()));
        id
    };
    cx.moved();
    let _end = Until(cx, slot, id);
    loop {
        let x = cx.until(|| { let c = cx.vm().ext.fw.mate.far.calls.get_mut(&id)?; match c.said.pop_front() { Some(x) => Some(Ok(x)), None => c.code.map(Err) } }).await;
        match x { Ok((bad, b)) => { if !(if bad { &fd.e } else { &fd.o }).write(cx, &b).await { return 1; } } Err(c) => return c }
    }
}
/// How far `monkey` is, for the home screen: the app may end at any time, and is opened again there.
pub fn left(cx: &Cx, n: u32) { let m = &mut cx.vm().ext.fw.mate; if m.on { m.say(HUB, FAR, piece(b'm', 0, &n.to_le_bytes())); } }
/// An app opens, and the command goes on in its process.
pub async fn follow(cx: &Cx, cwd: &str, a: &[String], fd: &Fds) -> i32 { match opened(cx).await { Some(s) => run(cx, s, cwd, a, fd).await, None => 1 } }
/// The process of the app that was just asked for, as soon as it can answer
pub async fn opened(cx: &Cx) -> Option<u32> {
    // (the host hears of it once this has had its turn)
    cx.sleep(50_000_000).await;
    let end = cx.vm().host.now() + 30_000_000_000;
    loop {
        let m = &cx.vm().ext.fw.mate;
        if m.others.get(&m.front).is_some_and(|p| !p.is_empty()) && m.front != HUB { return Some(m.front); }
        if cx.vm().host.now() > end || cx.leaving() { return None; }
        cx.sleep(10_000_000).await;
    }
}
/// Something from the other side
pub fn heard(m: &mut Machine, from: u32, b: &[u8]) {
    let Some((what, Some((id, b)))) = b.split_first().map(|(w, r)| (*w, r.split_first_chunk())) else { return };
    let id = u32::from_le_bytes(*id);
    let far = &mut m.vm.ext.fw.mate.far;
    match what {
        // (only the home screen has adb, and only it says so)
        b'r' if from == HUB => {
            let s = String::from_utf8_lossy(b).into_owned();
            let mut w = s.split('\0').map(String::from);
            let (cwd, a): (String, Vec<String>) = (w.next().unwrap_or_default(), w.collect());
            if a.is_empty() { return; }
            let (cx, out, code): (Cx, [Rc<Pipe>; 2], Rc<Cell<i32>>) = (Conn::new().cx, Default::default(), Rc::new(Cell::new(1)));
            // numbers of questions to Java that no other shell of this process has
            cx.0.next.set(1 << 31 | id << 12);
            let (c, [o, e], k) = (cx.clone(), out.clone(), code.clone());
            let job: Job = Box::pin(async move {
                let mut sh = Sh::new(c);
                sh.cwd = cwd;
                let r = super::cmds::run(&mut sh, a, Fds { i: Io::Null, o: Io::Pipe(o), e: Io::Pipe(e) }).await;
                k.set(r);
            });
            far.works.push(Work { id, cx, job: Some(job), out, code });
            if m.vm.ext.adb.is_none() { m.vm.ext.adb = Some(Default::default()); }
        }
        b'k' if from == HUB => if let Some(i) = far.works.iter().position(|w| w.id == id) { let w = far.works.remove(i); end(m, w); },
        b'o' | b'e' => if let Some(c) = far.calls.get_mut(&id).filter(|c| c.slot == from) { c.said.push_back((what == b'e', b.to_vec())); },
        b'm' => if let Some(n) = b.first_chunk() { far.left = u32::from_le_bytes(*n); },
        b'd' => if let (Some(c), Some(n)) = (far.calls.get_mut(&id).filter(|c| c.slot == from), b.first_chunk()) { c.code = Some(i32::from_le_bytes(*n)); },
        _ => {}
    }
}
fn end(m: &mut Machine, w: Work) { drop(w.job); for fd in w.cx.0.shut.take() { let _ = m.vm.ext.files.close(fd); } }
/// In every turn: what runs here for the home screen goes on. When to come back, in ns
pub fn turn(m: &mut Machine) -> u64 {
    if m.vm.ext.fw.mate.far.works.is_empty() { return u64::MAX; }
    let mut works = std::mem::take(&mut m.vm.ext.fw.mate.far.works);
    let (mut next, mut done) = (u64::MAX, vec![]);
    m.vm.ext.files.watch.shell.set(true);
    for (i, w) in works.iter_mut().enumerate() {
        w.cx.0.m.set(m);
        for _ in 0..16 {
            w.cx.0.moved.set(false);
            w.cx.0.wake.set(u64::MAX);
            if let Some(j) = &mut w.job { if j.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_ready() { w.job = None; } }
            for (k, p) in [b'o', b'e'].into_iter().zip(&w.out) { let b: Vec<u8> = p.q.borrow_mut().drain(..).collect(); if !b.is_empty() { m.vm.ext.fw.mate.say(HUB, FAR, piece(k, w.id, &b)); w.cx.moved(); } }
            for fd in w.cx.0.shut.take() { let _ = m.vm.ext.files.close(fd); }
            if w.job.is_none() { m.vm.ext.fw.mate.say(HUB, FAR, piece(b'd', w.id, &w.code.get().to_le_bytes())); done.push(i); break; }
            if !w.cx.0.moved.get() { break; }
        }
        let at = w.cx.0.wake.get();
        next = next.min(if w.cx.0.moved.get() { 0 } else if at == u64::MAX { at } else { at.saturating_sub(m.vm.host.now()) });
    }
    m.vm.ext.files.watch.shell.set(false);
    for i in done.into_iter().rev() { works.remove(i); }
    m.vm.ext.fw.mate.far.works = works;
    next
}
