//! What a service that its app wants to have in a process of its own takes for that process.
//!
//! There is one process for everything. Whoever is in a realm has a main thread, an Application, classes and native libraries of its own, and what is there once in a
//! process is there once for it (java/tinydroid/Realm.java, which says what goes from one to the other). Memory, files and the services of the system are the same for
//! all. An app without such a service has no realm but its own, and nothing here does anything.
use crate::class::{ClassId, Field};
use crate::heap::Ref;
use crate::vm::{NRes, Nats, Thread, Trap, Vm, Wait};
use std::collections::HashSet;

/// What is there once in a process: only one of them runs Java code at a time, and finds here what belongs to it.
const OWN: [(&str, &str); 13] = [
    ("Landroid/os/Looper;", "sMainLooper"), ("Landroid/app/ActivityThread;", "sCurrentActivityThread"), ("Landroid/app/ActivityThread;", "sMainThreadHandler"),
    ("Landroid/os/Handler;", "MAIN_THREAD_HANDLER"), ("Landroid/os/AsyncTask;", "sHandler"), ("Landroid/view/Choreographer;", "mMainInstance"), ("Ljava/lang/Thread;", "defaultUncaughtExceptionHandler"),
    ("Ljava/lang/Runtime;", "currentRuntime"),
    // the threads for work on the side: a browser ends those of its process and puts its own in the place
    ("Landroid/os/AsyncTask;", "THREAD_POOL_EXECUTOR"), ("Landroid/os/AsyncTask;", "SERIAL_EXECUTOR"), ("Landroid/os/AsyncTask;", "sDefaultExecutor"), ("Landroid/os/AsyncTask;", "sBackupExecutor"), ("Landroid/os/AsyncTask;", "sBackupExecutorQueue"),
];
/// `pid`: the number of its process, which is that of its main thread; `kept`: what `OWN` holds while others go on; `space`: where the linker has its libraries (a64/jni.rs); `keys` and `vars`: the keys of its threads and its variables (a64/own.rs);
/// `loader`: that of its classes. What is given back when it is over: `refs`, global references of its native code, and `asked`, memory as `proc::left` wants to know it
#[derive(Default)]
pub struct Realm { pub pid: u32, pub name: String, pub over: bool, gone: bool, pub space: u64, pub keys: u64, pub vars: u64, kept: [Ref; OWN.len()], loader: Ref, pub refs: HashSet<u64>, pub asked: Vec<(u64, u64, Asked)> }
/// Memory of a realm: what one of its libraries has asked for; what the linker has put behind one; and the stack of a thread, with what libc knows about that at its end
#[derive(Clone, Copy, PartialEq)]
pub enum Asked { Whole, Within, Stack }
/// The first one is the app itself. As long as it is alone there is none at all. `key`: under which libc has a thread's own table (a64/own.rs)
#[derive(Default)]
pub struct Realms { pub now: u16, pub all: Vec<Realm>, own: Vec<Field>, pub key: u32 }
/// The process of the app, for everybody in it
pub const APP: u32 = 4321;

impl Realms {
    pub fn roots(&mut self, f: &mut dyn FnMut(&mut Ref)) { for r in self.all.iter_mut().flat_map(|x| x.kept.iter_mut().chain([&mut x.loader])) { if *r != 0 { f(r) } } }
    /// Which one has this number?
    pub fn of(&self, pid: u32) -> Option<u16> { self.all.iter().position(|x| x.pid == pid && !x.over).map(|i| i as u16) }
}
impl Vm {
    /// The one that the current thread is in
    pub fn realm(&self) -> u16 { if self.cur.is_null() { 0 } else { self.t().realm } }
    /// The main thread of this one, as long as it is not over
    pub fn main_of(&self, realm: u16) -> Option<u32> { if realm == 0 { Some(self.main_tid) } else { self.realms.all.get(realm as usize).filter(|r| !r.over).map(|r| r.pid) } }
    /// The number of the process that the current thread sees
    pub fn pid(&self) -> u32 { self.realms.all.get(self.t().realm as usize).map_or(APP, |r| r.pid) }
    /// Somebody of another one goes on.
    #[cold]
    pub fn enter(&mut self, to: u16) {
        let was = std::mem::replace(&mut self.realms.now, to) as usize;
        for i in 0..self.realms.own.len() {
            let f = self.realms.own[i];
            self.realms.all[was].kept[i] = self.static_get(f) as Ref;
            let r = std::mem::take(&mut self.realms.all[to as usize].kept[i]);
            self.static_set(f, r as u64);
        }
    }
}
/// The current thread is the main thread of a new one.
fn begin(vm: &mut Vm, name: String) -> u16 {
    if vm.realms.all.is_empty() {
        vm.realms.own = OWN.iter().map(|(c, f)| { let c = vm.boot(c); vm.static_by_name(c, f) }).collect();
        let first = Realm { pid: APP, name: vm.ext.fw.pkg.clone(), ..Default::default() };
        vm.realms.all.push(first);
    }
    vm.realms.all.push(Realm { pid: vm.t().id, name, ..Default::default() });
    let n = vm.realms.all.len() as u16 - 1;
    vm.t().realm = n;
    vm.enter(n);
    vm.ext.files.realm = n;
    n
}
/// Is this one of the classes that this loader has made, or one that asks it first?
fn its(vm: &Vm, c: ClassId, loader: Ref) -> bool {
    let mut l = vm.loaders[vm.cls(c).loader() as usize].obj;
    while l != 0 && l != loader { l = vm.get_field(l, "parent") as Ref; }
    l != 0
}
/// What a realm leaves behind is not finalized, as on a phone, where nothing is there of it any more: that would lead into its native code.
fn rest(vm: &mut Vm, n: u16) {
    let (loader, c, nothing) = (vm.realms.all[n as usize].loader, vm.boot("Ljava/lang/ref/FinalizerReference;"), vm.heap.new_obj(vm.k.object));
    let head = vm.static_by_name(c, "head");
    let mut x = vm.static_get(head) as Ref;
    while x != 0 {
        let (o, dead) = (vm.heap.r32(x, vm.heap.referent_off), vm.get_field(x, "zombie") as Ref);
        if o != 0 && its(vm, vm.heap.class_of(o), loader) { vm.heap.w32(x, vm.heap.referent_off, 0); }
        if dead != 0 && its(vm, vm.heap.class_of(dead), loader) { vm.set_field(x, "zombie", nothing as u64); }
        x = vm.get_field(x, "next") as Ref;
    }
}
/// It is over, and everybody has heard of that: what it had goes. False: a thread that belongs to all is still in its code
fn clean(vm: &mut Vm, n: u16) -> bool {
    let loader = vm.realms.all[n as usize].loader;
    if vm.threads.iter().flatten().any(|t| vm.frames(t).iter().any(|(m, _)| its(vm, vm.mth(*m).class, loader))) { return false; }
    let r = &mut vm.realms.all[n as usize];
    (r.kept, r.loader) = (Default::default(), 0);
    for h in std::mem::take(&mut r.refs) { crate::a64::jni::let_go(vm, h); }
    crate::a64::proc::left(vm, n);
    true
}
/// The process of a realm ends: nobody in it goes on.
pub fn end(vm: &mut Vm, n: u16) {
    if std::mem::replace(&mut vm.realms.all[n as usize].over, true) { return; }
    rest(vm, n);
    let (l, me) = (vm.threads.iter().flatten().filter(|t| t.realm == n).map(|t| t.id).collect::<Vec<_>>(), vm.t().id);
    for id in l {
        // (one that computes on another processor comes here for its next turn)
        if let Some(c) = vm.proc().ctx.get_mut(&id) { c.tied = true; }
        let t = vm.thread(id);
        if id != me && t.on == 0 && t.wait != Wait::None { leave(vm, id); }
    }
    over(vm, n);
}
/// Behind the turn of a thread in a realm. When that is over the thread goes, too, as soon as it holds nothing that the others need: it may be in the middle of `malloc`,
/// which is the same for all. True: it is gone
pub fn after(vm: &mut Vm, t: &mut Thread) -> bool {
    let (n, id) = (t.realm, t.id);
    if !vm.realms.all[n as usize].over { return false; }
    if t.wait == Wait::None && !t.dead && crate::a64::proc::going(vm) {
        let p = vm.proc();
        if p.ctx.get(&id).is_some_and(|c| p.maps.iter().any(|m| m.5 != n && m.0 <= c.cpu.pc && c.cpu.pc < m.1)) { return false; }
    }
    // (what follows is nobody's turn)
    vm.cur = vm.thread(vm.main_tid);
    leave(vm, id);
    over(vm, n);
    true
}
/// A thread that does not go on, whatever it was doing. Its locks are found among what it knows: whoever gives one back later has it in hand.
fn leave(vm: &mut Vm, id: u32) {
    let mut l = vec![];
    vm.thread_roots(id as usize, true, &mut |r| l.push(*r));
    for r in l { if r != 0 && vm.holds(id, r) { vm.unlock_all(r); } }
    let peer = vm.thread(id).peer;
    if peer != 0 { vm.heap.w64(peer, vm.k.th_peer, 0); }
    let n = vm.thread(id).realm;
    if let Some(c) = vm.proc().ctx.remove(&id) { crate::a64::jni::env_back(vm, &c); crate::a64::proc::stack_left(vm, n, c.cpu.tpidr); }
    vm.free_thread(id);
}
/// With the last one the files go, so that whoever is at the other end of a pipe sees that nobody is there any more, and those hear it who have to do with it.
fn over(vm: &mut Vm, n: u16) {
    if vm.realms.all[n as usize].gone || vm.threads.iter().flatten().any(|t| t.realm == n) { return; }
    vm.realms.all[n as usize].gone = true;
    for fd in vm.ext.files.of(n) { let _ = crate::a64::proc::close(vm, fd); }
    vm.proc().sigs.retain(|k, _| k >> 8 != n as u32);
    let k = vm.new_thread("realm");
    let (t, thread) = (vm.thread(k), vm.k.thread);
    t.peer = vm.heap.new_obj(thread);
    vm.heap.w64(t.peer, vm.k.th_peer, k as u64);
    let (name, group) = (vm.str_new("realm"), vm.k.main_group);
    let m = vm.method(thread, "<init>", "(Ljava/lang/ThreadGroup;Ljava/lang/String;IZ)V");
    crate::interp::on_trap(vm, t, Trap::call(m, &[t.peer, group, name, 5, 1]).then(|vm, st, _| {
        let (id, peer) = (vm.t().id, vm.t().peer);
        vm.heap.w64(peer, vm.k.th_peer, id as u64);
        let c = vm.boot("Ltinydroid/Realm;");
        let m = vm.method(c, "gone", "(I)V");
        Err(Trap::call(m, &[st[0]]).then(crate::natives::lang::thread_exit, &[peer, 0], 1).catching())
    }, &[n as u32], 0));
}
/// Threads that the platform makes once for all who are in the process: they stay when whoever needed one first is over.
pub fn common(name: &str) -> bool { ["queued-work-looper", "ConnectivityThread", "FileObserver", "ForkJoinPool.commonPool"].iter().any(|n| name.starts_with(n)) }
/// A signal for another one. False: this is the number of none
pub fn kill(vm: &mut Vm, pid: u32, sig: i32) -> bool {
    let Some(n) = vm.realms.of(pid).filter(|n| *n != vm.t().realm) else { return false };
    if matches!(sig, 1..=3 | 6 | 9 | 15) { if n == 0 { vm.exit_code = Some(128 + sig); } else { end(vm, n); } }
    true
}
/// Where a binder is at home, None: everywhere. Those of the system are, and what already stands for one of another realm
fn home(vm: &mut Vm, b: Ref) -> Option<u16> {
    let (k, any) = (vm.heap.class_of(b), vm.boot("Landroid/os/Binder;"));
    if vm.cls(k).flags & crate::class::CF_AUTOSTUB != 0 || vm.cls(k).desc().starts_with(b"Ltinydroid/") || !vm.instance_of(k, any) { None } else { (vm.get_field(b, "mObject") as u16).checked_sub(1) }
}
/// A binder as whoever reads it out of a parcel sees it: from another realm it is one that asks over there
pub fn near(vm: &mut Vm, b: Ref) -> NRes {
    if b == 0 || vm.realms.all.is_empty() || home(vm, b).is_none_or(|h| h == vm.t().realm) { return Ok(b as u64); }
    let c = vm.boot("Ltinydroid/Realm;");
    let m = vm.method(c, "far", "(Landroid/os/IBinder;)Landroid/os/IBinder;");
    Err(Trap::call(m, &[b]).then(|_, _, r| r.map_err(Trap::Throw), &[], 0))
}
/// And as it is written into one: the binder itself
pub fn plain(vm: &mut Vm, b: Ref) -> Ref { if b == 0 || vm.realms.all.is_empty() || vm.cls(vm.heap.class_of(b)).desc() != b"Ltinydroid/Realm$Far;" { b } else { vm.get_field(b, "b") as Ref } }
pub fn register(n: &mut Nats) {
    n.class("Ltinydroid/Realm;");
    n.n("begin", |vm, a| {
        // what this class makes when it begins the app has, and then the new one once more
        let (t, c) = (vm.t(), vm.boot("Landroid/os/AsyncTask;"));
        vm.ensure_init(t, c)?;
        let s = vm.str_get(a.r(0));
        let n = begin(vm, s);
        let m = vm.method(c, "<clinit>", "()V");
        Err(Trap::call(m, &[]).then(|_, st, r| r.map(|_| st[0] as u64).map_err(Trap::Throw), &[n as u32], 0))
    });
    n.n("now", |vm, _| Ok(vm.t().realm as u64));
    // (a thread that does something for another one)
    n.n("enter", |vm, a| {
        let to = a.i(0) as u16;
        let was = std::mem::replace(&mut vm.t().realm, to);
        if was != to { vm.enter(to); vm.ext.files.realm = to; }
        Ok(was as u64)
    });
    n.n("home", |vm, a| Ok(home(vm, a.r(0)).map_or(-1, |h| h as i32) as u32 as u64));
    n.n("own", |vm, a| { vm.realms.all[a.i(0) as usize].loader = a.r(1); Ok(0) });
    n.n("clean", |vm, a| Ok(clean(vm, a.i(0) as u16) as u64));
    n.n("pid", |vm, a| Ok(vm.realms.all.get(a.i(0) as usize).map_or(APP, |r| r.pid) as u64));
}
