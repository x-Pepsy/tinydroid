//! A window and a process for each app (core/src/fw/mate.rs says what they have to do with each other, apps.rs who starts and ends them). These are no more devices: the process of the home
//! screen has the claim (one.rs), it alone starts the others, each app is there once at most, and all of them end with it. Between it and each app there is a line: a pair of pipes without a
//! name. Only these two have handles to it, so nobody else can listen or say anything.
use super::api::*;
use std::collections::HashMap;
use std::sync::{atomic::*, Mutex};

#[link(name = "kernel32")]
extern "system" {
    fn CreatePipe(r: *mut H, w: *mut H, rights: usize, size: u32) -> i32;
    fn PeekNamedPipe(h: H, b: *mut u8, n: u32, got: *mut u32, there: *mut u32, left: *mut u32) -> i32;
    fn SetNamedPipeHandleState(h: H, mode: *const u32, most: usize, wait: usize) -> i32;
    fn LockFileEx(h: H, how: u32, zero: u32, lo: u32, hi: u32, o: *mut Overlapped) -> i32;
    fn UnlockFileEx(h: H, zero: u32, lo: u32, hi: u32, o: *mut Overlapped) -> i32;
}
#[link(name = "user32")]
extern "system" { fn PostThreadMessageW(t: u32, m: u32, a: usize, b: isize) -> i32; }

/// Who is there: process and thread as numbers, then its package, which an app knows a little later
pub const HELLO: u8 = 16;
/// Something of the core (fw::mate::Word): from an app, and for whom; to an app, and from whom
pub const TO: u8 = 17;
pub const FROM: u8 = 18;
/// To an app: who else is there (number and package), and who has gone
pub const THERE: u8 = 19;
pub const GONE: u8 = 20;
/// To an app: save and end; or only end
pub const END: u8 = 21;
/// To an app: come to the front, maybe with an intent
pub const COME: u8 = 22;
/// From an app: open this, as from the home screen; the home screen is wanted; somebody has touched this window
pub const OPEN: u8 = 23;
pub const SHOW: u8 = 24;
pub const FRONT: u8 = 25;
/// From an app that ends in a moment: open it once more, at the same place (`Again`); its last words for the user, and whether it has crashed; its user has closed it
pub const AGAIN: u8 = 26;
pub const SAID: u8 = 27;
pub const BYE: u8 = 28;
/// From an app that breaks: error, place in the program, the four edges of its window, whether it has run for long
pub const BROKE: u8 = 29;
/// From an app: it has opened a page in the browser and waits for the answer (link.rs); the process of this package has to end
pub const BACK: u8 = 30;
pub const STOP: u8 = 31;
/// From an app: its budget of memory in MiB, which depends on what was set when it was opened
pub const BUDGET: u8 = 32;

/// The number of this process; 0 is the home screen, and any process where there is no other one
static SLOT: AtomicU32 = AtomicU32::new(0);
pub fn slot() -> u32 { SLOT.load(Ordering::Relaxed) }
/// Is this the window of an app?
pub fn app() -> bool { slot() != 0 }

const ROOM: u32 = 1 << 20;
/// So much may wait for somebody who does not listen
const MOST: usize = 64 << 20;
pub struct Line { r: H, w: H, out: Vec<u8>, inb: Vec<u8>, pub pid: u32, tid: u32, pub pkg: String, pub dead: bool }
/// The ends for a process that does not have them yet
pub struct Ends(H, H);
impl Ends {
    /// For one that is about to be started: it inherits them, and then they are closed here. What it reads on its command line
    pub fn hand(&self) -> String { unsafe { for h in [self.0, self.1] { SetHandleInformation(h, 1, 1); } } format!("{},{}", self.0, self.1) }
}
impl Drop for Ends { fn drop(&mut self) { unsafe { CloseHandle(self.0); CloseHandle(self.1); } } }
impl Line {
    fn new(r: H, w: H) -> Line {
        // whoever does not listen does not hold up the other one
        unsafe { SetNamedPipeHandleState(w, &1, 0, 0); for h in [r, w] { SetHandleInformation(h, 1, 0); } }
        Line { r, w, out: vec![], inb: vec![], pid: 0, tid: 0, pkg: String::new(), dead: false }
    }
    /// A line, and its other end
    pub fn pair() -> Option<(Line, Ends)> {
        let (mut a, mut b) = ((0, 0), (0, 0));
        unsafe {
            if CreatePipe(&mut a.0, &mut a.1, 0, ROOM) == 0 { return None; }
            if CreatePipe(&mut b.0, &mut b.1, 0, ROOM) == 0 { CloseHandle(a.0); CloseHandle(a.1); return None; }
        }
        Some((Line::new(a.0, b.1), Ends(b.0, a.1)))
    }
    /// The process of an app: its end of the line, from what `hand` has said, and its number
    pub fn of(r: H, w: H, slot: u32) -> Line { SLOT.store(slot, Ordering::Relaxed); LAST.store(w, Ordering::Relaxed); Line::new(r, w) }
    pub fn hello(&mut self, pkg: &str) {
        let mut b: Vec<u8> = [std::process::id(), unsafe { GetCurrentThreadId() }].iter().flat_map(|n| n.to_le_bytes()).collect();
        b.extend(pkg.bytes());
        self.say(HELLO, &b);
    }
    pub fn say(&mut self, kind: u8, b: &[u8]) {
        if self.dead { return; }
        if self.out.len() + b.len() > MOST { self.dead = true; return; }
        self.out.extend((b.len() as u32 + 1).to_le_bytes());
        self.out.push(kind);
        self.out.extend(b);
    }
    /// The same with a number in front
    pub fn word(&mut self, kind: u8, n: u32, b: &[u8]) { self.say(kind, &[&n.to_le_bytes(), b].concat()); }
    fn send(&mut self) {
        let mut n = 0;
        while n < self.out.len() {
            // by way of the stack: Windows does not read what the packer has locked (disk.rs)
            let mut s = [0u8; 4096];
            let k = (self.out.len() - n).min(s.len());
            s[..k].copy_from_slice(&self.out[n..n + k]);
            let mut did = 0;
            if unsafe { WriteFile(self.w, s.as_ptr(), k as u32, &mut did, std::ptr::null_mut()) } == 0 { self.dead = unsafe { GetLastError() } != 232 || self.gone(); break; }
            if did == 0 { break; }
            n += did as usize;
        }
        // (its loop waits for messages, and a pipe is none)
        if n > 0 { self.out.drain(..n); if self.tid != 0 { unsafe { PostThreadMessageW(self.tid, 0, 0, 0); } } }
        WHOLE.store(self.out.is_empty(), Ordering::Relaxed);
    }
    /// Has the other side closed it? What it has said before that can still be read.
    pub fn gone(&self) -> bool { unsafe { PeekNamedPipe(self.r, std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) == 0 } }
    /// Until all of it is on its way, for so long at most
    pub fn flush(&mut self, ms: u128) { let t = std::time::Instant::now(); loop { self.send(); if self.out.is_empty() || self.dead || t.elapsed().as_millis() > ms { return; } unsafe { Sleep(2); } } }
    /// What there is to say goes, and what has come is given back.
    pub fn turn(&mut self) -> Vec<(u8, Vec<u8>)> {
        if !self.out.is_empty() { self.send(); }
        loop {
            let mut n = 0;
            if unsafe { PeekNamedPipe(self.r, std::ptr::null_mut(), 0, std::ptr::null_mut(), &mut n, std::ptr::null_mut()) } == 0 { self.dead = true; break; }
            if n == 0 { break; }
            let (mut s, mut got) = ([0u8; 4096], 0);
            if unsafe { ReadFile(self.r, s.as_mut_ptr(), n.min(4096), &mut got, std::ptr::null_mut()) } == 0 { self.dead = true; break; }
            self.inb.extend_from_slice(&s[..got as usize]);
        }
        let (mut v, mut at) = (vec![], 0);
        while let Some(h) = self.inb.get(at..at + 4) {
            let n = u32::from_le_bytes(h.try_into().unwrap()) as usize;
            if n == 0 || n > MOST { self.dead = true; break; }
            let Some(b) = self.inb.get(at + 4..at + 4 + n) else { break };
            v.push((b[0], b[1..].to_vec()));
            at += 4 + n;
        }
        self.inb.drain(..at);
        for (k, b) in &v {
            if let (HELLO, Some((n, pkg))) = (*k, b.split_at_checked(8)) {
                let n = |i: usize| u32::from_le_bytes(n[i..i + 4].try_into().unwrap());
                (self.pid, self.tid, self.pkg) = (n(0), n(4), String::from_utf8_lossy(pkg).into_owned());
            }
        }
        v
    }
}
impl Drop for Line { fn drop(&mut self) { unsafe { CloseHandle(self.r); CloseHandle(self.w); } } }
/// The number in front of something, and the rest
pub fn number(b: &[u8]) -> Option<(u32, &[u8])> { b.split_first_chunk().map(|(n, r)| (u32::from_le_bytes(*n), r)) }

/// The end of the line for somebody who may not use the heap any more, and whether nothing is on its way that has only been said in part
static LAST: AtomicIsize = AtomicIsize::new(0);
static WHOLE: AtomicBool = AtomicBool::new(true);
/// The process of an app cannot go on: the home screen hears why, opens it again or tells its user. False: this is no such process.
pub fn broke(code: u32) -> bool {
    if !app() { return false; }
    let (r, long) = super::window::lies();
    let n = [code, super::BROKE.load(Ordering::Relaxed), r.l as u32, r.t as u32, r.r as u32, r.b as u32, long as u32];
    let mut b = [0u8; 5 + 28];
    b[0] = 29;
    b[4] = BROKE;
    for (i, v) in n.iter().enumerate() { b[5 + i * 4..9 + i * 4].copy_from_slice(&v.to_le_bytes()); }
    let mut did = 0;
    if WHOLE.load(Ordering::Relaxed) { unsafe { WriteFile(LAST.load(Ordering::Relaxed), b.as_ptr(), 33, &mut did, std::ptr::null_mut()); } }
    true
}

// ---- what all of them write ----
/// The file whose bytes are the locks, one for each name; how often this process has each of them
static LOCKS: Mutex<Option<(H, HashMap<u32, u32>)>> = Mutex::new(None);
/// From now on there may be several processes.
pub fn share(data: &str) {
    let h = unsafe { CreateFileW(super::fs::long(&format!("{data}/data/system/.lock")).as_ptr(), 0xc000_0000, 7, 0, 4, 0x80, 0) };
    if h != BAD { *LOCKS.lock().unwrap() = Some((h, HashMap::new())); }
}
/// Get what has this name for this process alone, within so many ms, or let go of it. Windows takes it back from a process that ends, however it ends.
pub fn claim(p: &str, on: bool, ms: u64) -> bool {
    let mut g = LOCKS.lock().unwrap_or_else(|e| e.into_inner());
    let Some((h, had)) = g.as_mut() else { return true };
    let at = p.bytes().fold(0x811c_9dc5u32, |a, b| (a ^ b as u32).wrapping_mul(0x0100_0193));
    let n = had.get(&at).copied().unwrap_or(0);
    let mut o = Overlapped { lo: at, ..Default::default() };
    if !on {
        if n == 1 { had.remove(&at); unsafe { UnlockFileEx(*h, 0, 1, 0, &mut o); } } else if n > 1 { had.insert(at, n - 1); }
        return true;
    }
    let t = std::time::Instant::now();
    while n == 0 && unsafe { LockFileEx(*h, 3, 0, 1, 0, &mut o) } == 0 {
        // (something else than that somebody has it: it has to do without)
        if unsafe { GetLastError() } != 33 { break; }
        if t.elapsed().as_millis() as u64 >= ms { return false; }
        unsafe { Sleep(2); }
    }
    had.insert(at, n + 1);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_line() {
        let (mut a, e) = Line::pair().unwrap();
        // (as another process gets it)
        let mut b = Line::new(e.0, e.1);
        std::mem::forget(e);
        b.hello("a.b");
        b.turn();
        assert_eq!(a.turn().len(), 1);
        assert_eq!((a.pid, a.pkg.as_str(), a.dead), (std::process::id(), "a.b", false));
        // more than there is room for in the pipe: nobody waits, and it comes in order
        let big: Vec<u8> = (0..3 << 20).map(|i| (i / 7) as u8).collect();
        a.say(1, &big);
        a.word(2, 7, b"x");
        let mut got = vec![];
        for _ in 0..50 { a.turn(); got.extend(b.turn()); }
        assert!(got.len() == 2 && got[0].0 == 1 && got[0].1 == big && got[1].0 == 2 && number(&got[1].1) == Some((7, &b"x"[..])));
        // the last words of one that has gone are heard
        a.say(3, b"bye");
        a.flush(100);
        drop(a);
        assert_eq!(b.turn(), [(3, b"bye".to_vec())]);
        b.turn();
        assert!(b.dead && b.gone());
    }
    #[test]
    fn a_lock() {
        let d = std::env::temp_dir().join(format!("tinydroid-lock-{}", std::process::id()));
        std::fs::create_dir_all(d.join("data/system")).unwrap();
        share(d.to_str().unwrap());
        assert!(claim("x", true, 0) && claim("x", true, 0));
        // (another handle is as another process)
        let first = LOCKS.lock().unwrap().take();
        share(d.to_str().unwrap());
        assert!(!claim("x", true, 20) && claim("y", true, 0));
        let second = std::mem::replace(&mut *LOCKS.lock().unwrap(), first);
        claim("x", false, 0);
        let first = std::mem::replace(&mut *LOCKS.lock().unwrap(), second);
        assert!(!claim("x", true, 20), "it was claimed twice");
        let second = std::mem::replace(&mut *LOCKS.lock().unwrap(), first);
        claim("x", false, 0);
        *LOCKS.lock().unwrap() = second;
        assert!(claim("x", true, 0));
        if let Some((h, _)) = LOCKS.lock().unwrap().take() { unsafe { CloseHandle(h); } }
        let _ = std::fs::remove_dir_all(d);
    }
}
