//! VP9 with 8 bits, with a decoder that this computer brings along: only the headers are read here. They say which packets show a picture, and how large it is.
use crate::h265::params::Bits;
use crate::video::*;
use std::rc::Rc;

/// A decoder of the computer. It works on its own while we do something else.
pub trait Eye {
    /// Begin with a packet; the one before is done.
    fn packet(&mut self, p: &[u8]);
    /// Is it done? `wait`: it is when this returns.
    fn done(&mut self, wait: bool) -> bool;
    /// What the last packet shows: width, height, the brightness line by line without gaps, then U and V in turns
    fn picture(&mut self) -> Option<(usize, usize, &[u8])>;
}
/// How to get one
pub type Eyes = fn() -> Option<Box<dyn Eye>>;

/// The header of a frame. `keep`: which of the eight places for old pictures it goes to
#[derive(Debug, PartialEq, Clone, Copy)]
struct Head { shown: bool, key: bool, w: usize, h: usize, keep: u32, /* what the colours mean, if it says so: how, and with all 256 steps */ colour: Option<(u32, bool)> }
/// `old`: sizes of the pictures in the eight places
fn head(d: &[u8], old: &[(usize, usize); 8]) -> Option<Head> {
    let mut b = Bits::plain(d[..d.len().min(64)].to_vec());
    // other profiles have more bits or finer colours
    if b.u(2) != 2 || b.u(2) != 0 { return None; }
    let known = |s: (usize, usize)| if s.0 == 0 { None } else { Some(s) };
    if b.flag() { let (w, h) = known(old[b.u(3) as usize])?; return Some(Head { shown: true, key: false, w, h, keep: 0, colour: None }); }
    let (key, shown, strict) = (!b.flag(), b.flag(), b.flag());
    let size = |b: &mut Bits| (b.u(16) as usize + 1, b.u(16) as usize + 1);
    let (mut colour, mut keep) = (None, 255);
    let (w, h);
    if key {
        if b.u(24) != 0x49_8342 { return None; }
        let c = b.u(3);
        if c == 7 { return None; }
        colour = Some((c, b.flag()));
        (w, h) = size(&mut b);
    } else {
        let alone = !shown && b.flag();
        if !strict { b.skip(2); }
        if alone { if b.u(24) != 0x49_8342 { return None; } keep = b.u(8); (w, h) = size(&mut b); }
        else {
            keep = b.u(8);
            let r = [0; 3].map(|_| { let r = b.u(3); b.skip(1); old[r as usize] });
            // as large as one that it is made from, or it says how large
            let same = r.iter().find(|_| b.flag());
            (w, h) = match same { Some(s) => known(*s)?, None => { known(r[0])?; size(&mut b) } };
        }
    }
    Some(Head { shown, key, w, h, keep, colour })
}
/// A packet can have several frames, with an index at its end; all but one are only there for others.
fn frames(d: &[u8]) -> Vec<&[u8]> {
    let e = *d.last().unwrap_or(&0) as usize;
    let (n, m) = ((e & 7) + 1, (e >> 3 & 3) + 1);
    let k = 2 + n * m;
    if e >> 5 != 6 || d.len() < k || d[d.len() - k] as usize != e { return vec![d]; }
    let (mut o, mut at) = (vec![], 0);
    for s in d[d.len() - k + 1..d.len() - 1].chunks_exact(m) {
        let l = s.iter().rev().fold(0, |a, b| a << 8 | *b as usize);
        if l > d.len() - k - at { break; }
        if l > 0 { o.push(&d[at..at + l]); }
        at += l;
    }
    o
}

struct State { t: Told, eyes: Eyes, eye: Option<Box<dyn Eye>>, /* it has a packet */ busy: bool, pic: Option<Rc<Frame>>, old: [(usize, usize); 8], colour: (u32, bool), size: Option<(usize, usize)> }
impl State { fn new(eyes: Eyes) -> State { State { t: Told::default(), eyes, eye: None, busy: false, pic: None, old: Default::default(), colour: Default::default(), size: None } } }
pub fn reader(eyes: Eyes) -> Box<dyn Reader> { Box::new(State::new(eyes)) }
/// Whole macroblocks, as everywhere
fn whole(w: usize, h: usize) -> (usize, usize, [usize; 4]) { (w.next_multiple_of(16), h.next_multiple_of(16), [0, 0, w & !1, h & !1]) }
impl Reader for State {
    fn told(&mut self) -> &mut Told { &mut self.t }
    fn heard(&self) -> &Told { &self.t }
    fn fresh(&self, _: bool) -> Box<dyn Reader> { reader(self.eyes) }
    fn packets(&self) -> bool { true }
    // the index is at the end
    fn head(&self, d: &[u8]) -> usize { d.len() }
    fn first(&self, _: &[u8]) -> bool { true }
    fn now(&self) -> Option<&Rc<Frame>> { self.pic.as_ref() }
    fn size(&self) -> Option<(usize, usize, [usize; 4])> { self.size.map(|(w, h)| whole(w, h)) }
    fn nal(&mut self, d: &[u8], pts: i64) -> Option<()> {
        self.finish();
        let mut seen = None;
        for f in frames(d) {
            let h = head(f, &self.old)?;
            if h.w.min(h.h) < 2 || h.w * h.h > 1 << 25 { return None; }
            for i in 0..8 { if h.keep >> i & 1 != 0 { self.old[i] = (h.w, h.h); } }
            if let Some(c) = h.colour { self.colour = c; }
            if self.size.is_none() || h.shown { self.size = Some((h.w, h.h)); }
            if h.shown { seen = Some(h); }
        }
        if let Some(s) = seen {
            self.t.ids += 1;
            let (id, (w, h, crop), (c, full)) = (self.t.ids, whole(s.w, s.h), self.colour);
            // later pictures can be made from any of them
            let f = || Frame { w, h, crop, px: Px::new(w * h * 3 / 2), pts, full, bt709: match c { 1 | 3 => false, 2 => true, _ => wide(s.w, s.h) }, key: s.key, poc: id as i32, id, refd: true, ..Default::default() };
            self.pic = Some(if self.t.job == Job::Plan { self.t.promise(f()) } else { self.t.promised(f) });
        }
        if self.t.job != Job::Plan {
            if self.eye.is_none() { self.eye = (self.eyes)(); }
            if let Some(e) = &mut self.eye { e.packet(d); self.busy = true; }
        }
        Some(())
    }
    fn waits(&self) -> bool { self.busy }
    fn step(&mut self, n: &mut usize) -> bool {
        if !self.busy { return true; }
        let e = match &mut self.eye { Some(e) => e, None => return true };
        if !e.done(*n >= NOW) { return false; }
        self.busy = false;
        if let Some(f) = &self.pic {
            f.px.open(&**f);
            match e.picture() { Some((w, h, p)) => fill(f, w, h, p), None => { self.t.bad += 1; f.px.grey(); } }
        }
        true
    }
    fn finish(&mut self) {
        let f = match self.pic.take() { Some(f) => f, None => return };
        if self.t.job == Job::Plan { self.t.out.push_back(f); return; }
        // there was nobody to decode it
        if f.px.is_empty() { f.px.open(&*f); f.px.grey(); }
        self.t.kept(&f);
    }
}
/// The picture as it came, each plane by itself, and what is outside of it like its edge
fn fill(f: &Frame, w: usize, h: usize, p: &[u8]) {
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    if p.len() < w * h + 2 * cw * ch { return f.px.grey(); }
    let ((u, st), (v, _)) = (f.plane(1), f.plane(2));
    // nobody has seen it yet
    let o = unsafe { std::slice::from_raw_parts_mut(f.px.as_ptr() as *mut u8, f.px.len()) };
    let n = w.min(f.w);
    for y in 0..f.h { let s = &p[y.min(h - 1) * w..][..n]; let d = &mut o[y * f.w..][..f.w]; d[..n].copy_from_slice(s); d[n..].fill(s[n - 1]); }
    let (us, vs) = o[u..].split_at_mut(v - u);
    let n = cw.min(st);
    for y in 0..f.h / 2 {
        let s = &p[w * h + y.min(ch - 1) * 2 * cw..][..2 * n];
        let (a, b) = (&mut us[y * st..][..st], &mut vs[y * st..][..st]);
        for ((s, a), b) in s.chunks_exact(2).zip(&mut a[..n]).zip(&mut b[..n]) { *a = s[0]; *b = s[1]; }
        a[n..].fill(s[2 * n - 2]);
        b[n..].fill(s[2 * n - 1]);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    struct Fake(Vec<u8>, u8);
    impl Eye for Fake {
        fn packet(&mut self, p: &[u8]) { self.1 += 1; self.0 = if p.len() > 30 { vec![] } else { (0..20 * 18 * 3 / 2).map(|i| if i < 360 { self.1 } else { 100 + (i & 1) as u8 }).collect() }; }
        fn done(&mut self, _: bool) -> bool { true }
        fn picture(&mut self) -> Option<(usize, usize, &[u8])> { if self.0.is_empty() { None } else { Some((20, 18, &self.0)) } }
    }
    /// (value, bits), one after the other
    fn bits(l: &[(u32, u32)]) -> Vec<u8> { let mut o = vec![]; let mut n = 0; for (v, k) in l { for i in (0..*k).rev() { if n % 8 == 0 { o.push(0); } *o.last_mut().unwrap() |= ((v >> i & 1) as u8) << (7 - n % 8); n += 1; } } o }
    fn key(shown: u32) -> Vec<u8> { bits(&[(2, 2), (0, 2), (0, 1), (0, 1), (shown, 1), (0, 1), (0x498342, 24), (2, 3), (0, 1), (19, 16), (17, 16), (0, 8)]) }
    /// made from the picture in place 3, as large as that one, and put to place 1
    fn next() -> Vec<u8> { bits(&[(2, 2), (0, 2), (0, 1), (1, 1), (1, 1), (0, 1), (0, 2), (2, 8), (3, 3), (0, 1), (0, 3), (0, 1), (0, 3), (0, 1), (1, 1), (0, 8)]) }
    #[test]
    fn headers() {
        let none = [(0, 0); 8];
        assert_eq!(head(&key(1), &none), Some(Head { shown: true, key: true, w: 20, h: 18, keep: 255, colour: Some((2, false)) }));
        // nothing to go on from
        assert_eq!(head(&next(), &none), None);
        assert_eq!(head(&next(), &[(20, 18); 8]), Some(Head { shown: true, key: false, w: 20, h: 18, keep: 2, colour: None }));
        // ten bits
        assert_eq!(head(&bits(&[(2, 2), (1, 2), (0, 20)]), &none), None);
        let (a, b) = (key(0), next());
        let two = [&a[..], &b, &[0xc1, a.len() as u8, b.len() as u8, 0xc1]].concat();
        assert_eq!(frames(&two), [&a[..], &b]);
        assert_eq!(frames(&a), [&a[..]]);
        for n in 0..two.len() { for f in frames(&two[..n]) { head(f, &none); } }
    }
    #[test]
    fn pictures_come_when_they_are_wanted() {
        let mut d = Decoder::vp9(|| Some(Box::new(Fake(vec![], 0))));
        let (a, b) = (key(0), next());
        d.push(&key(1), 5);
        d.push(&[&a[..], &b, &[0xc1, a.len() as u8, b.len() as u8, 0xc1]].concat(), 6);
        // only for others
        d.push(&key(0), 7);
        d.push(&[1, 2, 3], 8);
        d.push(&next(), 9);
        d.push(&[&next()[..], &[0; 40]].concat(), 10);
        assert_eq!(d.size(), Some((32, 32, [0, 0, 20, 18])));
        let l: Vec<_> = std::iter::from_fn(|| d.frame()).collect();
        assert_eq!(l.iter().map(|f| f.pts).collect::<Vec<_>>(), [5, 6, 9, 10]);
        let see = |i: usize| { l[i].look(); let f = l[i].frame(); let (u, v) = (f.plane(1), f.plane(2)); (f.px[0], f.px[f.w * f.h - 1], f.px[u.0], f.px[v.0 + v.1 - 1]) };
        // (the third packet and the one that is none have been there, too)
        assert_eq!([see(2), see(0), see(1)], [(4, 4, 100, 101), (1, 1, 100, 101), (2, 2, 100, 101)]);
        assert_eq!(see(3), (128, 128, 128, 128));
        // without a decoder they are grey
        let mut d = Decoder::vp9(|| None);
        d.push(&key(1), 0);
        let f = d.frame().unwrap();
        f.look();
        assert_eq!(f.frame().px[0], 128);
    }
}
