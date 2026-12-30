//! Pictures in VP9, with the decoder that Windows 11 brings along ("VP9 Video Extensions"). Like ear.rs, but nobody waits for its thread: the device goes on while it works.
use super::api::*;
use super::ear::{end, find, free, CoInitializeEx, Mf, CHANGED, MAJOR, SUBTYPE, TRANSFORM};
use super::web::{com, guid, slot, Guid, P, R};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use tinydroid_core::vp9::{Eye, Eyes};

const DECODERS: Guid = guid(0xd6c02d4b, 0x6833, 0x45b4, 0x971a_05a4_b04b_ab91);
const VIDEO: Guid = guid(0x73646976, 0, 0x10, 0x8000_00aa_0038_9b71);
const VP9: Guid = guid(0x30395056, 0, 0x10, 0x8000_00aa_0038_9b71);
const NV12: Guid = guid(0x3231564e, 0, 0x10, 0x8000_00aa_0038_9b71);
const SIZE: Guid = guid(0x1652c33d, 0xd6b2, 0x4012, 0xb834_7203_0849_a37d);
type Enum = unsafe extern "system" fn(Guid, u32, *const [Guid; 2], P, *mut *mut P, *mut u32) -> R;
#[link(name = "ole32")]
extern "system" { fn CoTaskMemFree(p: *mut u16); }

/// What both sides look at, on pages of its own (see ear.rs). `picture`: where the last one is, 0: nowhere. The packet is on other pages, `room` bytes of them.
#[repr(C)]
struct Desk { mf: Mf, list: Enum, ask: H, done: H, over: AtomicU32, packet: usize, room: usize, n: usize, picture: usize, w: u32, h: u32 }
pub struct Its { desk: *mut Desk, busy: bool }

/// Is there one? That costs next to nothing: nothing is loaded yet.
pub fn known() -> Option<Eyes> {
    static YES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let yes = *YES.get_or_init(|| unsafe {
        let f = far("kernel32.dll", c"GetPackagesByPackageFamily");
        if f == 0 { return false; }
        let f: unsafe extern "system" fn(*const u16, *mut u32, *mut P, *mut u32, *mut u16) -> i32 = std::mem::transmute(f);
        let (mut n, mut l) = (0, 0);
        // it says how many there are, and that there is no room for their names
        f(wide("Microsoft.VP9VideoExtensions_8wekyb3d8bbwe").as_ptr(), &mut n, std::ptr::null_mut(), &mut l, std::ptr::null_mut());
        n > 0 && find().is_some()
    });
    if yes { Some(open) } else { None }
}
fn open() -> Option<Box<dyn Eye>> {
    let (mf, list) = (find()?, far("mfplat.dll", c"MFTEnumEx"));
    if list == 0 { return None; }
    unsafe {
        let desk = super::page::grab(4096) as *mut Desk;
        if desk.is_null() { return None; }
        let (ask, done) = (CreateEventW(0, 0, 0, std::ptr::null()), CreateEventW(0, 0, 0, std::ptr::null()));
        desk.write(Desk { mf, list: std::mem::transmute(list), ask, done, over: AtomicU32::new(0), packet: 0, room: 0, n: 0, picture: 0, w: 0, h: 0 });
        let t = CreateThread(0, 1 << 20, work, desk as *mut c_void, 0x1_0000, std::ptr::null_mut());
        if t == 0 { CloseHandle(ask); CloseHandle(done); VirtualFree(desk as usize, 0, 0x8000); return None; }
        CloseHandle(t);
        Some(Box::new(Its { desk, busy: false }))
    }
}
impl Eye for Its {
    fn packet(&mut self, p: &[u8]) {
        self.done(true);
        unsafe {
            let d = &mut *self.desk;
            d.picture = 0;
            if p.len() > d.room {
                if d.room > 0 { VirtualFree(d.packet, 0, 0x8000); }
                d.room = (p.len() * 3 / 2).next_multiple_of(64 << 10);
                d.packet = super::page::grab(d.room);
                if d.packet == 0 { d.room = 0; return; }
            }
            std::ptr::copy_nonoverlapping(p.as_ptr(), d.packet as *mut u8, p.len());
            d.n = p.len();
            self.busy = true;
            SetEvent(d.ask);
        }
    }
    fn done(&mut self, wait: bool) -> bool {
        if self.busy && unsafe { WaitForSingleObject((*self.desk).done, if wait { u32::MAX } else { 0 }) } == 0 { self.busy = false; }
        !self.busy
    }
    fn picture(&mut self) -> Option<(usize, usize, &[u8])> {
        let d = unsafe { &*self.desk };
        if self.busy || d.picture == 0 { return None; }
        let (w, h) = (d.w as usize, d.h as usize);
        Some((w, h, unsafe { std::slice::from_raw_parts(d.picture as *const u8, bytes(d.w, d.h)) }))
    }
}
// it may be in the middle of a packet: then it ends after that one
impl Drop for Its { fn drop(&mut self) { unsafe { let d = &*self.desk; d.over.store(1, SeqCst); SetEvent(d.ask); } } }
fn bytes(w: u32, h: u32) -> usize { let (w, h) = (w as usize, h as usize); w * h + 2 * w.div_ceil(2) * h.div_ceil(2) }

/// The decoder, a sample for what comes out, its memory, how much that is, and whether we look into it
#[derive(Default)]
struct Tools { t: P, sample: P, room: P, size: u32, held: bool }
unsafe extern "system" fn work(a: *mut c_void) -> u32 {
    let d = a as *mut Desk;
    let (mf, ask, done) = ((*d).mf, (*d).ask, (*d).done);
    let com = CoInitializeEx(0, 0) >= 0;
    let on = (mf.begin)(0x2_0070, 1) >= 0;
    let mut t = Tools::default();
    let mut ready = false;
    let mut tried = false;
    loop {
        WaitForSingleObject(ask, u32::MAX);
        if (*d).over.load(SeqCst) != 0 { break; }
        // with the first packet: it knows the size
        if !tried { tried = true; ready = on && begin(d, &mut t); }
        if ready { decode(d, &mut t); }
        SetEvent(done);
    }
    if t.held { com!(t.room, 4); }
    for p in [t.t, t.sample, t.room] { free(p); }
    if (*d).room > 0 { VirtualFree((*d).packet, 0, 0x8000); }
    end(mf, on, com, ask, done, d as usize)
}
unsafe fn begin(d: *mut Desk, t: &mut Tools) -> bool {
    let (mut l, mut n) = (std::ptr::null_mut(), 0);
    // decoders without hardware: they answer at once, and their pictures are in our memory
    if ((*d).list)(DECODERS, 1, &[VIDEO, VP9], 0, &mut l, &mut n) < 0 || l.is_null() { return false; }
    for i in 0..n as usize { let a = *l.add(i); if t.t == 0 { com!(a, 33, &TRANSFORM => *const Guid, &mut t.t => *mut P); } free(a); }
    CoTaskMemFree(l as *mut u16);
    let mut k = 0;
    if t.t == 0 || ((*d).mf.kind)(&mut k) < 0 { return false; }
    let mut ok = true;
    for (g, v) in [(&MAJOR, &VIDEO), (&SUBTYPE, &VP9)] { ok &= com!(k, 24, g => *const Guid, v => *const Guid) >= 0; }
    // any size: it takes that from the stream
    ok &= com!(k, 22, &SIZE => *const Guid, 640 << 32 | 360 => u64) >= 0;
    ok = ok && com!(t.t, 15, 0 => u32, k => P, 0 => u32) >= 0;
    free(k);
    ok && choose(d, t)
}
/// Brightness, then U and V in turns
unsafe fn choose(d: *mut Desk, t: &mut Tools) -> bool {
    for i in 0.. {
        let (mut k, mut g, mut size) = (0, NV12, 0u64);
        if com!(t.t, 14, 0 => u32, i => u32, &mut k => *mut P) < 0 { return false; }
        com!(k, 10, &SUBTYPE => *const Guid, &mut g => *mut Guid);
        com!(k, 8, &SIZE => *const Guid, &mut size => *mut u64);
        let ok = g == NV12 && com!(t.t, 16, 0 => u32, k => P, 0 => u32) >= 0;
        free(k);
        if !ok { continue; }
        ((*d).w, (*d).h) = ((size >> 32) as u32, size as u32);
        // flags, size, alignment
        let mut need = [0u32; 3];
        if com!(t.t, 7, 0 => u32, &mut need => *mut [u32; 3]) < 0 { return false; }
        if need[1] <= t.size { return true; }
        for p in [&mut t.sample, &mut t.room] { free(*p); *p = 0; }
        t.size = need[1];
        return ((*d).mf.sample)(&mut t.sample) >= 0 && ((*d).mf.buffer)(t.size, &mut t.room) >= 0 && com!(t.sample, 42, t.room => P) >= 0;
    }
    false
}
unsafe fn decode(d: *mut Desk, t: &mut Tools) {
    #[repr(C)] struct Out { id: u32, sample: P, status: u32, events: P }
    if t.held { com!(t.room, 4); t.held = false; }
    let n = (*d).n;
    let (mut s, mut b, mut p) = (0, 0, 0usize);
    let mut ok = ((*d).mf.sample)(&mut s) >= 0 && ((*d).mf.buffer)(n as u32, &mut b) >= 0 && com!(b, 3, &mut p => *mut usize, 0 => usize, 0 => usize) >= 0;
    if ok {
        std::ptr::copy_nonoverlapping((*d).packet as *const u8, p as *mut u8, n);
        com!(b, 4);
        ok = com!(b, 6, n as u32 => u32) >= 0 && com!(s, 42, b => P) >= 0 && com!(t.t, 24, 0 => u32, s => P, 0 => u32) >= 0;
    }
    free(b);
    free(s);
    // how much the last picture has: asking for one more takes that away
    let mut len = 0u32;
    while ok {
        if t.sample == 0 || t.room == 0 { return; }
        com!(t.room, 6, 0 => u32);
        let (mut o, mut status) = (Out { id: 0, sample: t.sample, status: 0, events: 0 }, 0u32);
        let r = com!(t.t, 25, 0 => u32, 1 => u32, &mut o => *mut Out, &mut status => *mut u32);
        free(o.events);
        if r == CHANGED && choose(d, t) { continue; }
        if r < 0 { break; }
        com!(t.room, 5, &mut len => *mut u32);
    }
    if len as usize >= bytes((*d).w, (*d).h) && com!(t.room, 3, &mut p => *mut usize, 0 => usize, 0 => usize) >= 0 { t.held = true; (*d).picture = p; }
}

#[cfg(test)]
mod tests {
    use tinydroid_core::video::Decoder;
    /// VP9=file.ivf cargo test: writes the pictures next to it, plane by plane, as ffmpeg does with -pix_fmt yuv420p
    #[test]
    fn a_film() {
        let Ok(l) = std::env::var("VP9") else { return };
        let eyes = super::known().unwrap();
        for f in l.split(';') {
            let b = std::fs::read(f).unwrap();
            let u = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
            let (mut d, mut at, mut all, mut n, mut waits) = (Decoder::vp9(eyes), 32, vec![], 0, 0);
            let t = std::time::Instant::now();
            while at + 12 <= b.len() {
                let k = u(at).min(b.len() - at - 12);
                d.push(&b[at + 12..at + 12 + k], u(at + 4) as i64);
                at += 12 + k;
                while let Some(p) = d.frame() {
                    // as a player does it: first in small pieces
                    p.want();
                    while !d.work(300) { assert!(d.waits()); waits += 1; std::thread::sleep(std::time::Duration::from_micros(200)); }
                    p.look();
                    let [_, _, w, h] = p.crop;
                    for k in 0..3 { let ((o, st), s) = (p.plane(k), (k > 0) as usize); for y in 0..h >> s { all.extend(&p.px[o + y * st..][..w >> s]); } }
                    n += 1;
                }
            }
            println!("{f}: {n} pictures, {:?} in all, looked {waits} times, {} bad", t.elapsed(), d.bad());
            assert!(n > 0 && d.bad() == 0);
            std::fs::write(format!("{f}.yuv"), all).unwrap();
        }
    }
}
