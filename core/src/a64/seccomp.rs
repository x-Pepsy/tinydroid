//! seccomp: a thread says which system calls it and all that it starts may still make, and there is no way back. The filters are small programs (classic BPF) that the
//! app brings along. They are checked and run as Linux does it, in front of `kernel`, so they see what native code asks for and nothing of what we do for ourselves.
//! What Java does here makes no system calls and is not seen, and neither would be the commands that are built in: whoever has a filter cannot start those (adb/exec.rs).
//! A program with a process of its own gets the filters of whoever starts it (`text`, `read`).
use super::proc::*;
use crate::vm::*;
use std::sync::Arc;

const EPERM: i64 = 1;
const EACCES: i64 = 13;
const EFAULT: i64 = 14;
const EINVAL: i64 = 22;
const ENOMEM: i64 = 12;
const ENOSYS: i64 = 38;
const EOPNOTSUPP: i64 = 95;
/// SIGSYS
pub const SYS: u32 = 31;
/// AUDIT_ARCH_AARCH64
pub const ARCH: u32 = 0xc000_00b7;
/// struct seccomp_data
const DATA: u32 = 64;
/// Instructions that one filter may have, and all of a thread together
const MOST: usize = 4096;
const ALL: usize = 32768;

// what a filter answers, the strictest first
const KILL_PROCESS: u32 = 0x8000_0000;
const KILL_THREAD: u32 = 0;
const TRAP: u32 = 0x0003_0000;
const ERRNO: u32 = 0x0005_0000;
const USER_NOTIF: u32 = 0x7fc0_0000;
const TRACE: u32 = 0x7ff0_0000;
const LOG: u32 = 0x7ffc_0000;
const ALLOW: u32 = 0x7fff_0000;
const ACTION: u32 = 0xffff_0000;

/// struct sock_filter
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Ins { pub code: u16, pub jt: u8, pub jf: u8, pub k: u32 }
/// One filter, and those that were there before it
pub struct Filter { code: Vec<Ins>, log: bool, before: Link }
type Link = Option<Arc<Filter>>;
/// What a thread has given up
#[derive(Clone, Default)]
pub struct Jail { /* programs get no more rights than whoever starts them */ calm: bool, /* read, write, and the end: nothing else */ strict: bool, last: Link }

/// Is this a program that ends and reads nothing that is not there? As `bpf_check_classic` and `seccomp_check_filter` have it
fn check(p: &[Ins]) -> bool {
    let n = p.len();
    if n == 0 || n > MOST { return false; }
    for (i, x) in p.iter().enumerate() {
        let ok = match x.code {
            // a word of `seccomp_data`, and how long that is
            0x20 => x.k % 4 == 0 && x.k < DATA,
            0x80 | 0x81 | 0x00 | 0x01 => true,
            0x60 | 0x61 | 0x02 | 0x03 => x.k < 16,
            0x06 | 0x16 | 0x07 | 0x87 => true,
            // + - * & | ^ with a number or X, / and << >> with X, and the sign
            0x04 | 0x0c | 0x14 | 0x1c | 0x24 | 0x2c | 0x54 | 0x5c | 0x44 | 0x4c | 0xa4 | 0xac | 0x3c | 0x6c | 0x7c | 0x84 => true,
            0x34 => x.k != 0,
            0x64 | 0x74 => x.k < 32,
            // jumps go forward only, and not behind the end
            0x05 => (x.k as usize) < n - i - 1,
            0x15 | 0x1d | 0x25 | 0x2d | 0x35 | 0x3d | 0x45 | 0x4d => i + 1 + (x.jt.max(x.jf) as usize) < n,
            _ => false,
        };
        if !ok { return false; }
    }
    if !matches!(p[n - 1].code, 0x06 | 0x16) { return false; }
    // nobody reads a place that is not written on every way there
    let mut known = vec![!0u16; n];
    let mut now = 0u16;
    for (i, x) in p.iter().enumerate() {
        now &= known[i];
        match x.code {
            0x02 | 0x03 => now |= 1 << x.k,
            0x60 | 0x61 if now >> x.k & 1 == 0 => return false,
            0x05 => { known[i + 1 + x.k as usize] &= now; now = !0; }
            c if c & 7 == 5 => { known[i + 1 + x.jt as usize] &= now; known[i + 1 + x.jf as usize] &= now; now = !0; }
            _ => {}
        }
    }
    true
}
/// What a program that was checked says about this call
fn run(p: &[Ins], d: &[u32; 16]) -> u32 {
    let (mut a, mut x, mut m, mut pc) = (0u32, 0u32, [0u32; 16], 0usize);
    loop {
        let Ins { code, jt, jf, k } = p[pc];
        pc += 1;
        let v = if code & 8 != 0 { x } else { k };
        let mut jump = |yes: bool| pc += if yes { jt } else { jf } as usize;
        match code {
            0x20 => a = d[k as usize / 4],
            0x80 => a = DATA, 0x81 => x = DATA,
            0x00 => a = k, 0x01 => x = k,
            0x60 => a = m[k as usize], 0x61 => x = m[k as usize],
            0x02 => m[k as usize] = a, 0x03 => m[k as usize] = x,
            0x07 => x = a, 0x87 => a = x,
            0x04 | 0x0c => a = a.wrapping_add(v), 0x14 | 0x1c => a = a.wrapping_sub(v), 0x24 | 0x2c => a = a.wrapping_mul(v),
            // (to divide by nothing ends it with 0)
            0x34 | 0x3c => { if v == 0 { return 0; } a /= v }
            0x54 | 0x5c => a &= v, 0x44 | 0x4c => a |= v, 0xa4 | 0xac => a ^= v,
            0x64 | 0x6c => a = a.wrapping_shl(v), 0x74 | 0x7c => a = a.wrapping_shr(v),
            0x84 => a = a.wrapping_neg(),
            0x05 => pc += k as usize,
            0x15 | 0x1d => jump(a == v), 0x25 | 0x2d => jump(a > v), 0x35 | 0x3d => jump(a >= v), 0x45 | 0x4d => jump(a & v != 0),
            0x16 => return a,
            _ => return k,
        }
    }
}
fn data(nr: u64, ip: u64, a: &[u64; 6]) -> [u32; 16] {
    let mut d = [0; 16];
    (d[0], d[1], d[2], d[3]) = (nr as u32, ARCH, ip as u32, (ip >> 32) as u32);
    for (i, v) in a.iter().enumerate() { (d[4 + i * 2], d[5 + i * 2]) = (*v as u32, (*v >> 32) as u32); }
    d
}
fn filters(mut l: &Link) -> impl Iterator<Item = &Arc<Filter>> { std::iter::from_fn(move || { let f = l.as_ref()?; l = &f.before; Some(f) }) }

impl Jail {
    /// Nothing asks about its system calls
    pub fn open(&self) -> bool { self.last.is_none() && !self.strict }
    /// PR_GET_SECCOMP
    pub fn mode(&self) -> i64 { if self.strict { 1 } else if self.last.is_some() { 2 } else { 0 } }
    pub fn calm(&self) -> bool { self.calm }
    /// The strictest answer of all filters, the newest one first, and whether somebody wants to read about it
    fn ask(&self, nr: u64, ip: u64, a: &[u64; 6]) -> (u32, bool) {
        if self.strict { return (if matches!(nr, 63 | 64 | 93 | 139) { ALLOW } else { KILL_THREAD }, true); }
        let d = data(nr, ip, a);
        let mut r = (ALLOW, false);
        // (less than nothing is the strictest: that is how Linux compares them)
        for f in filters(&self.last) { let v = run(&f.code, &d); if ((v & ACTION) as i32) < (r.0 & ACTION) as i32 { r = (v, f.log); } }
        r
    }
    fn add(&mut self, code: Vec<Ins>, log: bool) -> Result<(), i64> {
        if !check(&code) { return Err(EINVAL); }
        // (Linux counts four more for each that was there before)
        if code.len() + filters(&self.last).map(|f| f.code.len() + 4).sum::<usize>() > ALL { return Err(ENOMEM); }
        self.last = Some(Arc::new(Filter { code, log, before: self.last.take() }));
        Ok(())
    }
    /// Is what `o` has the beginning of what this one has?
    fn holds(&self, o: &Jail) -> bool { match &o.last { None => !o.strict, Some(l) => filters(&self.last).any(|f| Arc::ptr_eq(f, l)) } }
    /// For a program in another process: the filters, the first one first
    pub fn text(&self) -> Vec<String> {
        let mut v: Vec<String> = filters(&self.last).map(|f| (if f.log { "l" } else { "-" }).to_string() + &f.code.iter().map(|x| format!("{:04x}{:02x}{:02x}{:08x}", x.code, x.jt, x.jf, x.k)).collect::<String>()).collect();
        v.push(format!("{} {}", self.calm as u8, self.strict as u8));
        v.reverse();
        v
    }
    /// None: this is not what somebody else has written
    pub fn read(v: &[String]) -> Option<Jail> {
        let (calm, strict) = match v.first()?.as_str() { "0 0" => (false, false), "1 0" => (true, false), "0 1" => (false, true), "1 1" => (true, true), _ => return None };
        let mut j = Jail { calm, strict, last: None };
        for t in &v[1..] {
            let (log, t) = match t.split_at_checked(1)? { ("l", t) => (true, t), ("-", t) => (false, t), _ => return None };
            if t.len() % 16 != 0 || !t.is_ascii() { return None; }
            let code = (0..t.len()).step_by(16).map(|i| { let n = |a: usize, b: usize| u32::from_str_radix(&t[i + a..i + b], 16).ok(); Some(Ins { code: n(0, 4)? as u16, jt: n(4, 6)? as u8, jf: n(6, 8)? as u8, k: n(8, 16)? }) }).collect::<Option<Vec<_>>>()?;
            j.add(code, log).ok()?;
        }
        Some(j)
    }
}
/// (a chain may be long, and one after the other is let go without going deeper)
impl Drop for Filter { fn drop(&mut self) { let mut l = self.before.take(); while let Some(f) = l { l = Arc::try_unwrap(f).ok().and_then(|mut f| f.before.take()); } } }

/// What becomes of a system call
pub enum Gate { /* it is made */ Go, /* this is the answer */ Is(u64), /* a handler runs next */ On, /* whoever wanted it ends by this signal: the whole process, or the thread alone */ End(u32, bool) }
/// Would this thread make the call that it is at, and nobody would hear of it? For those who are on another processor (hands.rs)
pub fn free(vm: &Vm, c: &Ctx, a: &[u64; 6]) -> bool { let j = &vm.t().jail; j.open() || j.ask(c.cpu.x[8], c.cpu.pc, a) == (ALLOW, false) }
/// The call `nr`, in front of the kernel. The program counter is behind it
pub fn gate(vm: &mut Vm, c: &mut Ctx, nr: u64, a: &[u64; 6]) -> Gate {
    let j = vm.t().jail.clone();
    // (the one with which we end a thread is none of its own)
    if j.open() || c.cpu.pc == vm.proc().sigret + 8 { return Gate::Go; }
    let (r, log) = j.ask(nr, c.cpu.pc, a);
    let (what, v) = (r & ACTION, r & 0xffff);
    if what == ALLOW { return Gate::Go; }
    let ends = !matches!(what, TRAP | ERRNO | USER_NOTIF | TRACE | LOG);
    if log || ends || what == LOG { let at = locate(vm, c.cpu.pc); vm.log(if ends { 6 } else { 4 }, "seccomp", &format!("system call {nr}({:x}, {:x}, {:x}) at {at}: {}", a[0], a[1], a[2], match what { TRAP => "a signal", ERRNO => "an error", USER_NOTIF | TRACE => "nobody to ask", LOG => "allowed", _ => "the end" })); }
    match what {
        LOG => Gate::Go,
        ERRNO => Gate::Is(-(v.min(4095) as i64) as u64),
        // (there is nobody who watches it)
        TRACE | USER_NOTIF => Gate::Is(-ENOSYS as u64),
        TRAP => if super::signal::forbidden(vm, c, nr, v) { Gate::On } else { Gate::End(SYS, false) },
        _ => Gate::End(if j.strict { 9 } else { SYS }, what == KILL_THREAD),
    }
}
/// The end of a thread or of its process, whoever would like to hear of it. Its registers say how it goes on
pub fn end(vm: &mut Vm, c: &mut Ctx, sig: u32, alone: bool) -> Result<(), Trap> {
    c.pend = Pend::None;
    let app = vm.proc().exe.is_empty();
    // Others may go on without it. In an app that is so for one that native code has made: nobody can take one of Java out of the middle of what it does
    if alone && if app { c.tid != vm.main_tid && !c.started && c.of == 0 && c.frames.len() <= 1 } else { vm.proc().ctx.len() > 1 } {
        let r = syscall(vm, c, 93, [sig as u64, 0, 0, 0, 0, 0]).map(|_| ());
        if let Err(Trap::Block(_)) = r { c.cpu.pc -= 4; }
        return r;
    }
    if !app { (c.cpu.x[8], c.cpu.pc) = (super::signal::FALL + sig as u64, vm.proc().sigret + 4); return Ok(()); }
    let r = report(vm, c, &super::cpu::Stop::Svc);
    vm.log(6, "native", &format!("ended by a filter for system calls\n    {r}"));
    if vm.t().realm == 0 {
        let at = upper(vm, c);
        vm.proc().fell = sig as i32;
        vm.ext.fw.fall.last.get_or_insert((if sig == SYS { "SIGSYS" } else { "SIGKILL" }.into(), at));
        vm.ext.fw.cmds.push("crash native code stopped: a system call that the app has forbidden itself".into());
    }
    Err(Trap::Exit(128 + sig as i32))
}
/// Something that we do for a thread without the system call that Android makes for it: what it would be told. None: go on
pub fn denied(vm: &Vm, nr: u64, a: [u64; 6]) -> Option<i32> {
    let j = &vm.t().jail;
    if j.open() { return None; }
    let r = j.ask(nr, 0, &a).0;
    match r & ACTION { ALLOW | LOG => None, ERRNO if r & 0xffff != 0 => Some((r & 0xffff).min(4095) as i32), _ => Some(EPERM as i32) }
}

// ---- how somebody gives it up ----
/// prctl: what has to do with this. None: it is another option
pub fn prctl(vm: &mut Vm, a: &[u64; 6]) -> Option<i64> {
    let none = |from: usize| a[from..5].iter().all(|v| *v == 0);
    Some(match a[0] as u32 {
        21 => vm.t().jail.mode(),
        22 => match a[1] { 1 => strict(vm), 2 => filter(vm, 0, a[2]), _ => -EINVAL },
        38 => if a[1] != 1 || !none(2) { -EINVAL } else { vm.t().jail.calm = true; 0 },
        39 => if !none(1) { -EINVAL } else { vm.t().jail.calm as i64 },
        _ => return None,
    })
}
/// seccomp(2)
pub fn seccomp(vm: &mut Vm, op: u32, flags: u64, p: u64) -> i64 {
    match op {
        0 => if flags as u32 != 0 || p != 0 { -EINVAL } else { strict(vm) },
        1 => filter(vm, flags as u32, p),
        2 => if flags as u32 != 0 { -EINVAL } else { match super::trap::catch(|| r32(p)) { None => -EFAULT, Some(KILL_PROCESS | KILL_THREAD | TRAP | ERRNO | TRACE | LOG | ALLOW) => 0, Some(_) => -EOPNOTSUPP } },
        _ => -EINVAL,
    }
}
fn strict(vm: &mut Vm) -> i64 { let j = &mut vm.t().jail; if j.last.is_some() { return -EINVAL; } j.strict = true; 0 }
const TSYNC: u32 = 1;
fn filter(vm: &mut Vm, flags: u32, p: u64) -> i64 {
    // (2: write down what it forbids, 4: about processors. Nobody can be asked instead, so there is no 8)
    if flags & !7 != 0 { return -EINVAL; }
    let Some((n, at)) = super::trap::catch(|| (r32(p) as usize & 0xffff, r64(p + 8))) else { return -EFAULT };
    if n == 0 || n > MOST { return -EINVAL; }
    let mut j = vm.t().jail.clone();
    if !j.calm { return -EACCES; }
    let Some(code) = super::trap::catch(|| (0..n as u64).map(|i| { let (a, k) = (r32(at + i * 8), r32(at + i * 8 + 4)); Ins { code: a as u16, jt: (a >> 16) as u8, jf: (a >> 24) as u8, k } }).collect::<Vec<_>>()) else { return -EFAULT };
    if j.strict { return -EINVAL; }
    // all threads get it, or none does
    let others = if flags & TSYNC != 0 { kin(vm) } else { vec![] };
    if let Some(t) = others.iter().find(|t| { let o = &vm.thread(**t).jail; !j.holds(o) }) { return *t as i64; }
    if let Err(e) = j.add(code, flags & 2 != 0) { return -e; }
    for t in others { vm.thread(t).jail = j.clone(); }
    vm.t().jail = j;
    0
}
/// The other threads of this process. (The one that makes those of Java is ours)
fn kin(vm: &mut Vm) -> Vec<u32> {
    let (me, realm, maker, program) = (vm.t().id, vm.t().realm, vm.proc().maker, !vm.proc().exe.is_empty());
    let l: Vec<u32> = if program { vm.proc().ctx.keys().copied().collect() } else { vm.threads.iter().flatten().filter(|t| t.realm == realm && !t.dead).map(|t| t.id).collect() };
    l.into_iter().filter(|t| *t != me && *t != maker).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn i(code: u16, jt: u8, jf: u8, k: u32) -> Ins { Ins { code, jt, jf, k } }
    fn jail(l: &[&[Ins]]) -> Jail { let mut j = Jail { calm: true, ..Default::default() }; for p in l { j.add(p.to_vec(), false).unwrap(); } j }
    /// `nr` gets `what`, everything else may go on
    fn only(nr: u32, what: u32) -> Vec<Ins> { vec![i(0x20, 0, 0, 4), i(0x15, 1, 0, ARCH), i(6, 0, 0, KILL_PROCESS), i(0x20, 0, 0, 0), i(0x15, 0, 1, nr), i(6, 0, 0, what), i(6, 0, 0, ALLOW)] }
    const A: [u64; 6] = [0x1_0000_0002, 2, 3, 4, 5, 0xffff_ffff_0000_0006];

    #[test]
    fn a_program_that_is_not_sound_is_not_taken() {
        let end = i(6, 0, 0, ALLOW);
        assert!(check(&[end]));
        assert!(check(&only(5, ERRNO)));
        for p in [
            vec![], vec![i(0, 0, 0, 1)], // no end
            vec![i(0x20, 0, 0, 64), end], vec![i(0x20, 0, 0, 2), end], // not a word of what there is
            vec![i(0x28, 0, 0, 0), end], vec![i(0x30, 0, 0, 0), end], vec![i(0x40, 0, 0, 0), end], vec![i(0xb1, 0, 0, 0), end], vec![i(0x94, 0, 0, 3), end], vec![i(0x0e, 0, 0, 0), end], vec![i(0xffff, 0, 0, 0), end], // nothing for seccomp
            vec![i(0x34, 0, 0, 0), end], vec![i(0x64, 0, 0, 32), end], vec![i(0x74, 0, 0, 99), end], vec![i(0x02, 0, 0, 16), end],
            vec![i(5, 0, 0, 1), end], vec![i(5, 0, 0, u32::MAX), end], vec![i(0x15, 1, 0, 0), end], vec![i(0x15, 0, 1, 0), end], // behind the end
            vec![i(0x60, 0, 0, 3), end], // never written
            vec![i(0x15, 0, 1, 0), i(0x02, 0, 0, 3), i(0x60, 0, 0, 3), end], // only on one way
        ] { assert!(!check(&p), "{p:?}"); }
        assert!(check(&[i(0x15, 0, 2, 0), i(0x02, 0, 0, 3), i(5, 0, 0, 1), i(0x03, 0, 0, 3), i(0x60, 0, 0, 3), end]));
        assert!(check(&vec![end; MOST]) && !check(&vec![end; MOST + 1]));
    }
    #[test]
    fn a_program_computes_as_on_linux() {
        let d = data(277, 0x12_3456_7890, &A);
        let r = |p: &[Ins]| { let mut p = p.to_vec(); p.push(i(0x16, 0, 0, 0)); assert!(check(&p), "{p:?}"); run(&p, &d) };
        // where everything is
        for (k, v) in [(0, 277), (4, ARCH), (8, 0x3456_7890), (12, 0x12), (16, 2), (20, 1), (24, 2), (56, 6), (60, u32::MAX)] { assert_eq!(r(&[i(0x20, 0, 0, k)]), v, "at {k}"); }
        assert_eq!(r(&[i(0x80, 0, 0, 0)]), 64);
        assert_eq!(r(&[i(0x81, 0, 0, 0), i(0x87, 0, 0, 0)]), 64);
        for (c, a, k, v) in [(0x04, u32::MAX, 2, 1), (0x14, 1, 2, u32::MAX), (0x24, 1 << 31, 3, 1 << 31), (0x34, 7, 2, 3), (0x54, 6, 3, 2), (0x44, 6, 3, 7), (0xa4, 6, 3, 5), (0x64, 3, 31, 1 << 31), (0x74, 1 << 31, 31, 1)] {
            assert_eq!(r(&[i(0, 0, 0, a), i(c, 0, 0, k)]), v, "{c:x}");
            assert_eq!(r(&[i(0, 0, 0, a), i(1, 0, 0, k), i(c | 8, 0, 0, 0)]), v, "{c:x} with X");
        }
        assert_eq!(r(&[i(0, 0, 0, 5), i(0x84, 0, 0, 0)]), -5i32 as u32);
        // to divide by nothing: the thread ends
        assert_eq!(r(&[i(0, 0, 0, ALLOW), i(1, 0, 0, 0), i(0x3c, 0, 0, 0)]), KILL_THREAD);
        assert_eq!(r(&[i(0, 0, 0, 9), i(0x02, 0, 0, 15), i(0, 0, 0, 1), i(0x61, 0, 0, 15), i(0x87, 0, 0, 0)]), 9);
        for (c, a, k, yes) in [(0x15, 5, 5, true), (0x15, 5, 6, false), (0x25, 5, 5, false), (0x25, 1 << 31, 5, true), (0x35, 5, 5, true), (0x35, 4, 5, false), (0x45, 6, 2, true), (0x45, 6, 1, false)] {
            let p = [i(0, 0, 0, a), i(c, 1, 0, k), i(6, 0, 0, 100), i(6, 0, 0, 200)];
            assert!(check(&p));
            assert_eq!(run(&p, &d), if yes { 200 } else { 100 }, "{c:x} {a} {k}");
        }
        assert_eq!(run(&[i(5, 0, 0, 1), i(6, 0, 0, 1), i(6, 0, 0, 2)], &d), 2);
    }
    #[test]
    fn the_strictest_of_all_filters_counts() {
        let order = [KILL_PROCESS, KILL_THREAD, TRAP, ERRNO, USER_NOTIF, TRACE, LOG, ALLOW];
        for (x, a) in order.iter().enumerate() { for b in &order[x..] {
            assert_eq!(jail(&[&only(5, *a), &only(5, *b)]).ask(5, 0, &A).0, *a, "{a:x} {b:x}");
            assert_eq!(jail(&[&only(5, *b), &only(5, *a)]).ask(5, 0, &A).0, *a, "{a:x} {b:x}");
        } }
        // of two that are as strict the newer one says which error it is
        assert_eq!(jail(&[&only(5, ERRNO | 1), &only(5, ERRNO | 13)]).ask(5, 0, &A).0, ERRNO | 13);
        assert_eq!(jail(&[&only(5, ERRNO | 1)]).ask(6, 0, &A).0, ALLOW);
        let s = Jail { strict: true, ..Default::default() };
        assert!([63, 64, 93, 139].iter().all(|n| s.ask(*n, 0, &A).0 == ALLOW) && s.ask(56, 0, &A).0 == KILL_THREAD && !s.open());
        assert!(Jail::default().open() && !jail(&[&only(5, ALLOW)]).open());
    }
    #[test]
    fn a_program_gets_the_filters_of_whoever_starts_it() {
        let mut j = jail(&[&only(5, ERRNO | 1), &only(5, ERRNO | 13)]);
        j.add(only(7, TRAP | 3), true).unwrap();
        let o = Jail::read(&j.text()).unwrap();
        assert_eq!(o.text(), j.text());
        assert!(o.calm() && o.mode() == 2);
        for n in [5, 6, 7] { assert_eq!(o.ask(n, 0, &A), j.ask(n, 0, &A)); }
        assert!(Jail::read(&Jail::default().text()).unwrap().open());
        // what nobody can have written is not taken for an open door
        let t = |l: &[&str]| Jail::read(&l.iter().map(|s| s.to_string()).collect::<Vec<_>>()).is_none();
        assert!(t(&[]) && t(&["2 0"]) && t(&["1 0", ""]) && t(&["1 0", "-"]) && t(&["1 0", "-0006"]) && t(&["1 0", "-0000000000000000"]) && t(&["1 0", "x0006000000000000"]) && t(&["1 0", "-000600000000000g"]));
    }
    #[test]
    fn there_is_an_end_to_how_many_there_are() {
        let mut j = Jail::default();
        let big = vec![i(6, 0, 0, ALLOW); MOST];
        for _ in 0..7 { j.add(big.clone(), false).unwrap(); }
        assert_eq!(j.add(big, false), Err(ENOMEM));
        let was = j.clone();
        while j.add(vec![i(6, 0, 0, ALLOW)], false).is_ok() {}
        assert!(j.holds(&was) && j.holds(&Jail::default()) && !was.holds(&j) && !j.holds(&jail(&[&only(5, ALLOW)])) && !j.holds(&Jail { strict: true, ..Default::default() }));
    }
}
