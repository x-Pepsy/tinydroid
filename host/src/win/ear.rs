//! Sound that only Windows has a decoder for here: xHE-AAC, which Windows 11 knows since 22H2. Its AAC decoder is a "transform" of Media Foundation: packets go in, samples
//! come out. mfplat is loaded with the first sound of that kind and does not cost anything before.
//!
//! Each decoder has a thread, because the threads of apps come and go, and because it wants more stack than they have. Whoever brings a packet waits for its samples.
use super::api::*;
use super::web::{com, guid, slot, Guid, P, R};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use tinydroid_core::sound::Ear;

const DECODER: Guid = guid(0x32d186a7, 0x218f, 0x4c75, 0x8876_dd77_273a_8999);
pub const TRANSFORM: Guid = guid(0xbf94c121, 0x5b05, 0x4e6f, 0x8000_ba59_8961_414d);
pub const MAJOR: Guid = guid(0x48eba18e, 0xf8c9, 0x4687, 0xbf11_0a74_c9f9_6a8f);
pub const SUBTYPE: Guid = guid(0xf7e34c9a, 0x42e8, 0x4714, 0xb74b_cb29_d72c_35e5);
const CHANNELS: Guid = guid(0x37e48bf5, 0x645e, 0x4c5b, 0x89de_ada9_e29b_696a);
const RATE: Guid = guid(0x5faeeae7, 0x0290, 0x4c31, 0x9e8a_c534_f68d_9dba);
const BITS: Guid = guid(0xf2deb57f, 0x40fa, 0x4764, 0xaa33_ed4f_2d1f_f669);
const USER: Guid = guid(0xb6bc765f, 0x4c3b, 0x40a4, 0xbd51_2535_b66f_e09d);
const AUDIO: Guid = guid(0x73647561, 0, 0x10, 0x8000_00aa_0038_9b71);
const AAC: Guid = guid(0x1610, 0, 0x10, 0x8000_00aa_0038_9b71);
const PCM: Guid = guid(1, 0, 0x10, 0x8000_00aa_0038_9b71);
pub const CHANGED: R = 0xc00d_6d61u32 as R;

pub type Make = unsafe extern "system" fn(*mut P) -> R;
/// MFStartup, MFShutdown, MFCreateMediaType, MFCreateSample, MFCreateMemoryBuffer
#[derive(Clone, Copy)]
pub struct Mf { pub begin: unsafe extern "system" fn(u32, u32) -> R, pub end: unsafe extern "system" fn() -> R, pub kind: Make, pub sample: Make, pub buffer: unsafe extern "system" fn(u32, *mut P) -> R }
pub fn find() -> Option<Mf> {
    let f = |n: &std::ffi::CStr| far("mfplat.dll", n);
    let (a, b, c, d, e) = (f(c"MFStartup"), f(c"MFShutdown"), f(c"MFCreateMediaType"), f(c"MFCreateSample"), f(c"MFCreateMemoryBuffer"));
    // some Windows come without it
    if [a, b, c, d, e].contains(&0) { return None; }
    unsafe { Some(Mf { begin: std::mem::transmute(a), end: std::mem::transmute(b), kind: std::mem::transmute(c), sample: std::mem::transmute(d), buffer: std::mem::transmute(e) }) }
}
#[link(name = "ole32")]
extern "system" { pub fn CoInitializeEx(r: usize, how: u32) -> R; fn CoUninitialize(); fn CoCreateInstance(class: *const Guid, outer: P, how: u32, id: *const Guid, out: *mut P) -> R; }

/// What both sides look at. It has pages of its own, with the packet and the samples behind it: Windows and this thread may not meet pages of our heap, which can be locked.
/// The thread gives them back when it ends.
#[repr(C)]
struct Desk { mf: Mf, ask: H, done: H, what: AtomicU32, rate: u32, ch: u32, /* bytes in `CONFIG` or `IN`, samples in `OUT` */ n: usize }
const CONFIG: usize = 1024;
const IN: usize = 4096;
const OUT: usize = 64 << 10;
const ALL: usize = 128 << 10;
/// What is wanted, and what has become of it
const DECODE: u32 = 1;
const FORGET: u32 = 2;
const END: u32 = 3;
const FINE: u32 = 4;
const NOT: u32 = 5;

pub struct Its { desk: usize, rate: u32, ch: u32 }
/// None: this Windows does not know it.
pub fn open(config: &[u8], rate: u32, ch: u32) -> Option<Box<dyn Ear>> {
    if config.len() > IN - CONFIG || !(1..=2).contains(&ch) { return None; }
    let mf = find()?;
    unsafe {
        let desk = super::page::grab(ALL);
        if desk == 0 { return None; }
        let (ask, done) = (CreateEventW(0, 0, 0, std::ptr::null()), CreateEventW(0, 0, 0, std::ptr::null()));
        (desk as *mut Desk).write(Desk { mf, ask, done, what: AtomicU32::new(0), rate, ch, n: config.len() });
        std::ptr::copy_nonoverlapping(config.as_ptr(), (desk + CONFIG) as *mut u8, config.len());
        let t = CreateThread(0, 1 << 20, work, desk as *mut c_void, 0x1_0000, std::ptr::null_mut());
        if t == 0 { CloseHandle(ask); CloseHandle(done); VirtualFree(desk, 0, 0x8000); return None; }
        CloseHandle(t);
        WaitForSingleObject(done, u32::MAX);
        let d = &*(desk as *const Desk);
        let e = Its { desk, rate: d.rate, ch: d.ch };
        // (if it is not returned, it is dropped, and the thread ends)
        if d.what.load(SeqCst) == FINE { Some(Box::new(e)) } else { None }
    }
}
impl Its {
    fn desk(&self) -> *mut Desk { self.desk as *mut Desk }
    fn ask(&mut self, what: u32) -> bool { unsafe { let d = &*self.desk(); d.what.store(what, SeqCst); SetEvent(d.ask); WaitForSingleObject(d.done, u32::MAX); d.what.load(SeqCst) == FINE } }
}
impl Ear for Its {
    fn made(&self) -> (u32, u32) { (self.rate, self.ch) }
    fn packet(&mut self, p: &[u8], out: &mut [i16]) -> usize {
        if p.is_empty() || p.len() > OUT - IN { return 0; }
        unsafe {
            std::ptr::copy_nonoverlapping(p.as_ptr(), (self.desk + IN) as *mut u8, p.len());
            (*self.desk()).n = p.len();
            if !self.ask(DECODE) { return 0; }
            let n = (*self.desk()).n.min(out.len());
            std::ptr::copy_nonoverlapping((self.desk + OUT) as *const i16, out.as_mut_ptr(), n);
            n
        }
    }
    fn reset(&mut self) { self.ask(FORGET); }
}
impl Drop for Its { fn drop(&mut self) { unsafe { let d = &*self.desk(); d.what.store(END, SeqCst); SetEvent(d.ask); } } }

pub unsafe fn free(p: P) { if p != 0 { let f: unsafe extern "system" fn(P) -> u32 = std::mem::transmute(slot(p, 2)); f(p); } }
/// The decoder, a sample with room for what comes out, and that room
#[derive(Clone, Copy, Default)]
struct Tools { t: P, sample: P, room: P }
unsafe extern "system" fn work(a: *mut c_void) -> u32 {
    let d = a as *mut Desk;
    let (mf, ask, done) = ((*d).mf, (*d).ask, (*d).done);
    let com = CoInitializeEx(0, 0) >= 0;
    let on = (mf.begin)(0x2_0070, 1) >= 0;
    let mut t = Tools::default();
    let mut ok = on && begin(d, &mut t);
    loop {
        (*d).what.store(if ok { FINE } else { NOT }, SeqCst);
        SetEvent(done);
        WaitForSingleObject(ask, u32::MAX);
        ok = match (*d).what.load(SeqCst) { DECODE => decode(d, &t), FORGET => com!(t.t, 23, 0 => u32, 0 => usize) >= 0, _ => break };
    }
    for p in [t.t, t.sample, t.room] { free(p); }
    end(mf, on, com, ask, done, d as usize)
}
/// The last thing that such a thread does
pub unsafe fn end(mf: Mf, on: bool, com: bool, ask: H, done: H, desk: usize) -> u32 {
    if on { (mf.end)(); }
    if com { CoUninitialize(); }
    CloseHandle(ask);
    CloseHandle(done);
    VirtualFree(desk, 0, 0x8000);
    0
}
unsafe fn begin(d: *mut Desk, t: &mut Tools) -> bool {
    if CoCreateInstance(&DECODER, 0, 1, &TRANSFORM, &mut t.t) < 0 { return false; }
    let mut k = 0;
    if ((*d).mf.kind)(&mut k) < 0 { return false; }
    // what HEAACWAVEINFO has behind WAVEFORMATEX: packets without heads, and no word about the profile. Then the AudioSpecificConfig
    let mut user = [0u8; 12 + IN - CONFIG];
    let n = (*d).n;
    user[2] = 0xfe;
    std::ptr::copy_nonoverlapping((d as usize + CONFIG) as *const u8, user.as_mut_ptr().add(12), n);
    let mut ok = true;
    for (g, v) in [(&MAJOR, &AUDIO), (&SUBTYPE, &AAC)] { ok &= com!(k, 24, g => *const Guid, v => *const Guid) >= 0; }
    for (g, v) in [(&RATE, (*d).rate), (&CHANNELS, (*d).ch), (&BITS, 16)] { ok &= com!(k, 21, g => *const Guid, v => u32) >= 0; }
    ok &= com!(k, 26, &USER => *const Guid, user.as_ptr() => *const u8, 12 + n as u32 => u32) >= 0;
    // an older Windows says no here
    ok = ok && com!(t.t, 15, 0 => u32, k => P, 0 => u32) >= 0;
    free(k);
    ok && choose(d, t.t) && ((*d).mf.sample)(&mut t.sample) >= 0 && ((*d).mf.buffer)((ALL - OUT) as u32, &mut t.room) >= 0 && com!(t.sample, 42, t.room => P) >= 0
}
/// Samples of 16 bits, in one or two channels
unsafe fn choose(d: *mut Desk, t: P) -> bool {
    for i in 0.. {
        let (mut k, mut g, mut ch, mut rate, mut bits) = (0, PCM, 0u32, 0u32, 0u32);
        if com!(t, 14, 0 => u32, i => u32, &mut k => *mut P) < 0 { return false; }
        com!(k, 10, &SUBTYPE => *const Guid, &mut g => *mut Guid);
        for (n, v) in [(&CHANNELS, &mut ch), (&RATE, &mut rate), (&BITS, &mut bits)] { com!(k, 7, n => *const Guid, v => *mut u32); }
        let ok = g == PCM && bits == 16 && ch == (*d).ch && rate != 0 && com!(t, 16, 0 => u32, k => P, 0 => u32) >= 0;
        free(k);
        if ok { (*d).rate = rate; return true; }
    }
    false
}
unsafe fn decode(d: *mut Desk, t: &Tools) -> bool {
    #[repr(C)] struct Out { id: u32, sample: P, status: u32, events: P }
    let (at, n) = (d as usize, (*d).n);
    (*d).n = 0;
    let (mut s, mut b, mut p) = (0, 0, 0usize);
    let mut ok = ((*d).mf.sample)(&mut s) >= 0 && ((*d).mf.buffer)(n as u32, &mut b) >= 0 && com!(b, 3, &mut p => *mut usize, 0 => usize, 0 => usize) >= 0;
    if ok {
        std::ptr::copy_nonoverlapping((at + IN) as *const u8, p as *mut u8, n);
        com!(b, 4);
        ok = com!(b, 6, n as u32 => u32) >= 0 && com!(s, 42, b => P) >= 0 && com!(t.t, 24, 0 => u32, s => P, 0 => u32) >= 0;
    }
    free(b);
    free(s);
    if !ok { return false; }
    // everything that there is by now
    loop {
        com!(t.room, 6, 0 => u32);
        let (mut o, mut status) = (Out { id: 0, sample: t.sample, status: 0, events: 0 }, 0u32);
        let r = com!(t.t, 25, 0 => u32, 1 => u32, &mut o => *mut Out, &mut status => *mut u32);
        free(o.events);
        if r == CHANGED && choose(d, t.t) { continue; }
        // (it wants more, or it cannot go on: what is there is heard either way)
        if r < 0 { return true; }
        let mut len = 0u32;
        if com!(t.room, 3, &mut p => *mut usize, 0 => usize, &mut len => *mut u32) < 0 { return false; }
        let k = (len as usize / 2).min((ALL - OUT) / 2 - (*d).n);
        std::ptr::copy_nonoverlapping(p as *const i16, ((at + OUT) as *mut i16).add((*d).n), k);
        com!(t.room, 4);
        (*d).n += k;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// USAC=file cargo test: samples a second, channels, bytes of the config, the config, then packets with their size in front, all numbers of 32 bits. Writes the sound next to it
    #[test]
    fn a_file() {
        let Ok(f) = std::env::var("USAC") else { return };
        let b = std::fs::read(&f).unwrap();
        let u = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
        let mut at = 12 + u(8);
        let mut e = open(&b[12..at], u(0) as u32, u(4) as u32).unwrap();
        let (mut o, mut all, mut most) = (vec![0i16; 8192], vec![], 0);
        let t = std::time::Instant::now();
        while at < b.len() { let n = u(at); let k = e.packet(&b[at + 4..at + 4 + n], &mut o); most = most.max(k); all.extend(o[..k].iter().flat_map(|v| v.to_le_bytes())); at += 4 + n; }
        println!("{:?}, {} bytes, {most} samples at most, {:?}", e.made(), all.len(), t.elapsed());
        e.reset();
        // garbage is no sound, and no end either
        e.packet(&[0x5a; 300], &mut o);
        std::fs::write(f + ".pcm", all).unwrap();
    }
}
