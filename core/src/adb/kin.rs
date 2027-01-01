//! Servers of the device for all of its processes: the app, and each program that it has started (host/src/prog.rs). On a phone they have the same ports and local sockets, so an app can talk to
//! a server that comes with it as a program, and one program to another. Here each side of the pipe between two of them has one of these. It says what is open on its side, opens what is open on
//! the other one, and hands on whoever comes there. A program may have programs of its own, so it goes on from one to the next.
//!
//! A connection that both have open from the start goes the same way, and with its messages what travels in them: who has sent them, and open files. A file is opened once more on the other side,
//! a connection becomes another line, and a socket stays where it is: what is to be done with it is done there (`FKind::There`). So a process that looks after others, as a sandbox does, hears who
//! asks and can give him something. It also knows them: each program says which processes it is, and passes on signals for them.
use crate::vfs::{Door, FKind, Fd, Files, Kid, OpenFile, Queue, Served, Stat, O_CREAT, O_EXCL, O_TRUNC};
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

/// So much of a connection may be on its way before the other side has got rid of some of it
const ROOM: usize = 64 << 10;
/// The most in one piece. `Prog::tell` has to have room for it.
pub const PIECE: usize = 12 << 10;

/// A connection: what comes from the device and what goes there, each until it has ended. `room`: how much may still be sent, `owed`: how much has come that the other side does not know to be
/// gone. The number is odd for the side that has begun it. `need`: a message is on its way in parts, this long and from this process, and so much of it is here; `fds`: the open files that
/// belong to it, `word`: what is known of the next one
struct Line { id: u32, from: Option<Queue>, to: Option<Queue>, room: i64, owed: usize, need: Option<(usize, u32)>, part: Vec<u8>, fds: Vec<Fd>, word: Vec<u8> }
impl Line { fn new(id: u32, from: Option<Queue>, to: Option<Queue>) -> Line { Line { id, from, to, room: ROOM as i64, owed: 0, need: None, part: vec![], fds: vec![], word: vec![] } } }
#[derive(Default)]
pub struct Kin { /* what is open there, and so here, too */ doors: Vec<(String, Rc<Door>)>, /* what is open here, as the other side knows it */ said: String, lines: Vec<Line>, last: u32, /* pieces that belong together and go one after the other */ out: VecDeque<Vec<u8>>, /* this side is a program, and the other one hears of its processes: what it knows of them */ child: bool, /* else the job that this is for (`Kid::by`) */ by: usize, known: BTreeMap<u32, String>, /* how much of it that is (Files::met) */ met: u64, /* and the processes that this side knows from there */ theirs: Vec<u32> }
/// The most that is copied of an open file which has no name any more
const COPY: u64 = 16 << 20;
/// All of a file that has no name, or not this one any more
fn content(f: &mut Files, h: u32) -> Option<Vec<u8>> { let n = f.fs.fstat(h).ok()?.size; if n > COPY { return None; } let mut b = vec![0; n as usize]; let mut at = 0; while at < b.len() { match f.fs.read(h, at as u64, &mut b[at..]) { Ok(k) if k > 0 => at += k, _ => break } } b.truncate(at); Some(b) }
fn alone(q: &Queue) -> bool { Rc::strong_count(q) == 1 }
fn piece(what: u8, id: u32, b: &[u8]) -> Vec<u8> { let mut v = vec![what]; v.extend((id ^ 1).to_le_bytes()); v.extend(b); v }
impl Kin {
    /// The side of a program
    pub fn child() -> Kin { Kin { child: true, ..Default::default() } }
    /// The side of whoever has started it, in this job
    pub fn parent(by: usize) -> Kin { Kin { by, ..Default::default() } }
    /// A piece from the other side
    pub fn hear(&mut self, f: &mut Files, b: &[u8]) {
        let Some((what, b)) = b.split_first() else { return };
        f.stirred = true;
        // all that is open there
        if *what == b'o' {
            let all = String::from_utf8_lossy(b);
            self.doors.retain(|d| all.lines().any(|n| n == d.0));
            for n in all.lines() { if !self.doors.iter().any(|d| d.0 == n) { if let Some(d) = f.stand(n) { self.doors.push((n.into(), d)); } } }
            return;
        }
        let Some((id, b)) = b.split_first_chunk() else { return };
        let id = u32::from_le_bytes(*id);
        // somebody there connects to this
        if *what == b'c' {
            // (who comes too late finds both directions at their end)
            let (from, to) = match f.call(&String::from_utf8_lossy(b)) { Some(FKind::Chan(from, to)) => (from, to), _ => (Some(Default::default()), Some(Default::default())) };
            self.lines.push(Line::new(id, from, to));
            return;
        }
        // one of the processes there, as `Kid::text` has it; nothing: it is over. A signal for one here
        if *what == b'k' {
            self.theirs.retain(|p| *p != id);
            match Kid::read(&String::from_utf8_lossy(b)) { Some(k) => { self.theirs.push(id); f.kids.insert(id, Kid { by: self.by, ..k }); } None => if f.kids.get(&id).is_some_and(|k| k.by == self.by) { f.kids.remove(&id); } }
            f.met += 1;
            return;
        }
        if *what == b's' { if let Some(s) = b.first() { f.struck.push((id, *s)); } return; }
        // somebody there wants what a process here has in /proc under this name: the answer is a message with it
        if *what == b'q' {
            let q: Queue = Default::default();
            self.lines.push(Line::new(id, Some(q.clone()), None));
            if let Some((p, n)) = b.split_first_chunk() { f.wanted.push((u32::from_le_bytes(*p), String::from_utf8_lossy(n).into(), q)); }
            return;
        }
        // an open file of the message that comes next, in as many parts as it takes
        if *what == b'f' {
            let Some(i) = self.lines.iter().position(|l| l.id == id) else { return };
            self.lines[i].word.extend(&b[1.min(b.len())..]);
            if b.first() == Some(&1) { let w = std::mem::take(&mut self.lines[i].word); let x = self.unpack(f, &w); self.lines[i].fds.push(x); }
            return;
        }
        let Some(l) = self.lines.iter_mut().find(|l| l.id == id) else { return };
        match *what {
            // a message: how long it is, and from whom
            b'm' => if let (Some(n), Some(p)) = (b.first_chunk(), b.last_chunk()) { l.need = Some((u32::from_le_bytes(*n) as usize, u32::from_le_bytes(*p))); }
            b'd' if l.need.is_some() && !b.is_empty() => {
                l.owed += b.len();
                l.part.extend(b);
                let (n, from) = l.need.unwrap();
                if l.part.len() < n { return; }
                let (b, fds) = (std::mem::take(&mut l.part), std::mem::take(&mut l.fds));
                l.need = None;
                match &l.to { Some(q) => f.deliver(q, &b, fds, from), None => for x in fds { f.end(x, true); } }
            }
            // bytes; none: these were all
            b'd' if b.is_empty() => l.to = None,
            b'd' => { l.owed += b.len(); if let Some(q) = &l.to { q.borrow_mut().extend(b); } }
            // so many are gone
            b'g' => l.room += b.first_chunk().map_or(0, |n| u32::from_le_bytes(*n) as i64),
            // nobody there reads any more
            _ => l.from = None,
        }
    }
    /// Both sides have a connection open from the start. What comes out of it and what goes in; the number under which the other side finds it (`lent`)
    pub fn lend(&mut self, from: Option<Queue>, to: Option<Queue>) -> u32 { self.last += 2; let id = self.last | 1; self.lines.push(Line::new(id, from, to)); id ^ 1 }
    /// The other end of such a one: what comes from there, and what goes there
    pub fn lent(&mut self, id: u32, reads: bool, writes: bool) -> (Option<Queue>, Option<Queue>) {
        let (i, o): (Option<Queue>, Option<Queue>) = (reads.then(Default::default), writes.then(Default::default));
        self.lines.push(Line::new(id, o.clone(), i.clone()));
        (i, o)
    }
    /// A signal for a process there
    pub fn strike(&mut self, pid: u32, sig: u8) { let mut b = vec![b's']; b.extend(pid.to_le_bytes()); b.push(sig); self.out.push_back(b); }
    /// What a process there has in /proc under this name comes here, as the only file of a message, or its end
    pub fn want(&mut self, pid: u32, name: &str, to: Queue) { self.last += 2; let id = self.last | 1; self.lines.push(Line::new(id, None, Some(to))); self.out.push_back(piece(b'q', id, &[&pid.to_le_bytes(), name.as_bytes()].concat())); }
    /// Nobody is there any more
    pub fn over(&mut self, f: &mut Files) { for p in self.theirs.drain(..) { if f.kids.get(&p).is_some_and(|k| k.by == self.by) { f.kids.remove(&p); f.met += 1; } } }
    /// What the other side has to know to have this open, too
    pub fn pack(&mut self, f: &mut Files, x: &Fd) -> Vec<u8> {
        let x = x.borrow();
        let (flags, pos, path) = (x.flags & !(O_CREAT | O_EXCL | O_TRUNC), x.pos, &x.path);
        let bytes = |b: &[u8]| [format!("b {flags} {pos} {path}\n").as_bytes(), b].concat();
        let named = |p: &str| format!("p {flags} {pos} {p}").into_bytes();
        let none = || { vec![b'-'] };
        match &x.kind {
            // (one that has lost its name to another, or has none, goes as what is in it)
            FKind::File(h) => if f.fs.fstat(*h).is_ok_and(|a| f.fs.stat(path, true).is_ok_and(|b| a.ino == b.ino)) { named(path) } else { content(f, *h).map_or_else(none, |b| bytes(&b)) },
            FKind::Mem(m) => content(f, m.h).map_or_else(none, |b| bytes(&b)),
            FKind::Dir => format!("d {flags} {pos} {path}").into_bytes(),
            FKind::Place(s, to) => [format!("h {flags} {} {}:{}:{}:{}{path}\n", s.mode, s.size, s.mtime, s.ino, to.is_some() as u8).as_bytes(), to.as_deref().unwrap_or("").as_bytes()].concat(),
            FKind::Null => named("/dev/null"),
            FKind::Zero => named("/dev/zero"),
            FKind::Random => named("/dev/urandom"),
            FKind::Bytes(b) => bytes(b),
            FKind::Pty(e) if !e.master => named("/dev/tty"),
            FKind::Chan(i, o) => { let (i, o) = (i.clone(), o.clone()); let (r, w) = (i.is_some() as u8, o.is_some() as u8); format!("c {flags} {} {r}{w}{path}", self.lend(i, o)).into_bytes() }
            FKind::There(i, o, k) => { let (i, o) = (i.clone(), o.clone()); format!("s {flags} {} {k}", self.lend(Some(i), Some(o))).into_bytes() }
            FKind::Net(_) | FKind::Unix(_) | FKind::Ear(_) => {
                let (asks, says): (Queue, Queue) = Default::default();
                let id = self.lend(Some(says.clone()), Some(asks.clone()));
                let k = matches!(x.kind, FKind::Ear(_)) as u8;
                drop(x);
                f.served.push(Served { f: None, asks, says, late: None });
                format!("s {flags} {id} {k}").into_bytes()
            }
            _ => none(),
        }
    }
    /// And then it has
    pub fn unpack(&mut self, f: &mut Files, b: &[u8]) -> Fd {
        let (head, rest) = b.split_at(if matches!(b.first(), Some(b'b' | b'h')) { b.iter().position(|c| *c == b'\n').map_or(b.len(), |i| i + 1) } else { b.len() });
        let head = String::from_utf8_lossy(head);
        let mut w = head.trim_end_matches('\n').splitn(4, ' ');
        let (kind, flags, n, path) = (w.next().unwrap_or(""), w.next().and_then(|x| x.parse::<i32>().ok()).unwrap_or(0), w.next().and_then(|x| x.parse::<u64>().ok()).unwrap_or(0), w.next().unwrap_or("").to_string());
        let new = |kind, pos, path| Rc::new(std::cell::RefCell::new(OpenFile { kind, pos, flags, path }));
        match kind {
            "p" => match f.once_more(&path, flags) { Ok(x) => { if !matches!(x.borrow().kind, FKind::Pty(_)) { x.borrow_mut().pos = n; } return x; } Err(e) => f.trail.add(format!("{path} came from another process and is not here: error {e}")) },
            "d" => return new(FKind::Dir, n, path),
            "h" => { let mut w = path.splitn(4, ':'); let mut v = || w.next().unwrap_or(""); let (size, mtime, ino, r) = (v().parse().unwrap_or(0), v().parse().unwrap_or(0), v().parse().unwrap_or(0), v()); return new(FKind::Place(Stat { mode: n as u32, size, mtime, ino, nlink: 1 }, r.starts_with('1').then(|| String::from_utf8_lossy(rest).into())), 0, r.get(1..).unwrap_or("").into()); }
            "b" => return new(FKind::Bytes(Rc::new(rest.to_vec())), n, path),
            "c" => { let (r, w) = (path.as_bytes().first() == Some(&b'1'), path.as_bytes().get(1) == Some(&b'1')); let (i, o) = self.lent(n as u32, r, w); return new(FKind::Chan(i, o), 0, path.get(2..).unwrap_or("").into()); }
            "s" => if let (Some(i), Some(o)) = self.lent(n as u32, true, true) { return new(FKind::There(i, o, (path == "1") as u8), 0, String::new()); },
            _ => {}
        }
        // (it is of no use, and says so at once)
        Files::over()
    }
    /// The next piece for the other side. `last`: this process ends, and what it has sent arrives nevertheless.
    pub fn say(&mut self, f: &mut Files, last: bool) -> Option<Vec<u8>> {
        if let Some(b) = self.out.pop_front() { return Some(b); }
        // (who it is goes before what it says)
        if self.child && self.met != f.met {
            let gone = self.known.keys().find(|p| !f.kids.contains_key(p)).copied();
            let (p, t) = match gone { Some(p) => (p, String::new()), None => f.kids.iter().map(|(p, k)| (*p, k.text())).find(|(p, t)| self.known.get(p) != Some(t)).unwrap_or_default() };
            if p != 0 { let b = [&b"k"[..], &p.to_le_bytes(), t.as_bytes()].concat(); if t.is_empty() { self.known.remove(&p); } else { self.known.insert(p, t); } return Some(b); }
            self.met = f.met;
        }
        let mut open = String::new();
        for (n, d) in f.doors() { if open.len() + n.len() < PIECE && !self.doors.iter().any(|x| Rc::ptr_eq(&x.1, &d)) { if !open.is_empty() { open.push('\n'); } open += &n; } }
        if open != self.said { self.said = open; return Some([&b"o"[..], self.said.as_bytes()].concat()); }
        for (name, d) in &self.doors {
            let Some((FKind::Chan(from, to), ends)) = d.next() else { continue };
            self.last += 2;
            let id = self.last | 1;
            self.lines.push(Line::new(id, from, to));
            return Some(piece(b'c', id, if ends.starts_with("tcp ") { &ends } else { name }.as_bytes()));
        }
        for i in 0..self.lines.len() {
            let l = &mut self.lines[i];
            if let Some(q) = l.from.clone().filter(|q| (l.room > 0 || last) && !q.borrow().is_empty()) {
                match f.parcel(&q) {
                    Ok(most) => {
                        let n = q.borrow().len().min(most).min(if last { PIECE } else { PIECE.min(l.room as usize) });
                        let d: Vec<u8> = q.borrow_mut().drain(..n).collect();
                        f.sent(&q, n);
                        l.room -= n as i64;
                        f.stirred = true;
                        return Some(piece(b'd', l.id, &d));
                    }
                    Err((b, fds, from)) => {
                        let id = l.id;
                        l.room -= b.len() as i64;
                        f.stirred = true;
                        for x in fds {
                            let had = f.served.len();
                            let w = self.pack(f, &x);
                            // (whoever asks for something to be done with it needs it to stay)
                            if f.served.len() > had { f.served[had].f = Some(x); } else { f.end(x, true); }
                            let n = w.chunks(PIECE).count();
                            for (i, c) in w.chunks(PIECE).enumerate() { self.out.push_back(piece(b'f', id, &[&[(i + 1 == n) as u8], c].concat())); }
                        }
                        self.out.push_back(piece(b'm', id, &[(b.len() as u32).to_le_bytes(), from.to_le_bytes()].concat()));
                        for c in b.chunks(PIECE) { self.out.push_back(piece(b'd', id, c)); }
                        return self.out.pop_front();
                    }
                }
            }
            if let Some(q) = &l.from {
                let b = q.borrow_mut();
                let end = b.is_empty() && alone(q);
                drop(b);
                if end { l.from = None; return Some(piece(b'd', l.id, &[])); }
            }
            if let Some(q) = &l.to {
                if alone(q) { l.to = None; return Some(piece(b'x', l.id, &[])); }
                if l.owed > 0 && q.borrow().len() < ROOM / 2 { let n = std::mem::take(&mut l.owed) as u32; return Some(piece(b'g', l.id, &n.to_le_bytes())); }
            }
        }
        self.lines.retain(|l| l.from.is_some() || l.to.is_some());
        None
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfs::{OpenFile, SELF, SIX};
    /// Both hand on what they have, until neither has anything left.
    fn turn(a: &mut (Kin, Files), b: &mut (Kin, Files)) { loop { let (x, y) = (a.0.say(&mut a.1, false), b.0.say(&mut b.1, false)); if x.is_none() && y.is_none() { return; } if let Some(x) = x { assert!(x.len() <= PIECE + 5); b.0.hear(&mut b.1, &x); } if let Some(y) = y { a.0.hear(&mut a.1, &y); } } }
    fn net(f: &mut Files, h: i32) -> i32 { f.add(OpenFile { kind: FKind::Net(h), pos: 0, flags: 2 | 2048, path: String::new() }) }
    fn read(f: &mut Files, fd: i32) -> Option<Vec<u8>> { let mut b = vec![0; 1 << 20]; f.read(fd, &mut b, None, &mut |_| {}).unwrap().map(|n| b[..n].to_vec()) }
    /// Messages come whole from one process to the next but one, with who has sent them and what was open
    #[test]
    fn messages() {
        let (mut a, mut b): ((Kin, Files), (Kin, Files)) = Default::default();
        let mut c = (Kin::child(), Files::default());
        let mut up = Kin::parent(7);
        b.0 = Kin::child();
        // (both sides of b: `up` is the one towards c)
        fn all(a: &mut (Kin, Files), b: &mut (Kin, Files), c: &mut (Kin, Files), up: &mut Kin) { for _ in 0..4 { turn(a, b); std::mem::swap(&mut b.0, up); turn(b, c); std::mem::swap(&mut b.0, up); } }
        let whole = |f: &mut Files, i: &Queue, o: &Queue| f.add(OpenFile { kind: FKind::Chan(Some(i.clone()), Some(o.clone())), pos: 0, flags: 2 | 2048, path: format!("{}5", crate::vfs::WHOLE) });
        let (p, q): (Queue, Queue) = Default::default();
        let near = whole(&mut a.1, &p, &q);
        let id = a.0.lend(Some(q), Some(p));
        let (i, o) = b.0.lent(id, true, true);
        let id = up.lend(i, o);
        let (i, o) = c.0.lent(id, true, true);
        let far = whole(&mut c.1, &i.unwrap(), &o.unwrap());
        c.1.me = 99;
        // one that is longer than a piece, an empty pipe's end to answer, the same with a file, and a place
        let long: Vec<u8> = (0..40_000u32).map(|x| (x * 7 >> 3) as u8).collect();
        let (r, w): (Queue, Queue) = Default::default();
        let (mine, theirs) = (whole(&mut c.1, &r, &w), whole(&mut c.1, &w, &r));
        drop((r, w));
        let x = c.1.get(theirs).unwrap();
        c.1.close(theirs).unwrap();
        let place = Rc::new(std::cell::RefCell::new(OpenFile { kind: FKind::Place(Stat { mode: 0o120777, size: 3, mtime: 5, ino: 6, nlink: 1 }, Some("a:b".into())), pos: 0, flags: 7, path: "/x/y".into() }));
        let bytes = Rc::new(std::cell::RefCell::new(OpenFile { kind: FKind::Bytes(Rc::new(vec![10; 30_000])), pos: 2, flags: 0, path: "/proc/1/maps".into() }));
        assert_eq!((c.1.send(far, &long, vec![x, place, bytes]), c.1.send(far, b"two", vec![])), (Ok(long.len()), Ok(3)));
        all(&mut a, &mut b, &mut c, &mut up);
        let mut d = vec![0; 50_000];
        let g = a.1.recv(near, &mut d).unwrap().unwrap();
        assert!(g.n == long.len() && d[..g.n] == long[..] && g.from == Some(99) && !g.cut && g.fds.len() == 3);
        { let f = g.fds[1].borrow(); assert!(f.path == "/x/y" && f.flags == 7 && matches!(&f.kind, FKind::Place(s, Some(l)) if l == "a:b" && (s.mode, s.size, s.mtime, s.ino) == (0o120777, 3, 5, 6))); }
        { let f = g.fds[2].borrow(); assert!(f.path == "/proc/1/maps" && f.pos == 2 && matches!(&f.kind, FKind::Bytes(b) if **b == vec![10; 30_000])); }
        let g2 = a.1.recv(near, &mut d).unwrap().unwrap();
        assert!(&d[..g2.n] == b"two" && g2.from == Some(99));
        // the answer goes back through the end that has come
        let back = a.1.add_fd(g.fds[0].clone());
        drop(g);
        assert_eq!(a.1.send(back, b"yes", vec![]), Ok(3));
        a.1.close(back).unwrap();
        all(&mut a, &mut b, &mut c, &mut up);
        assert_eq!((read(&mut c.1, mine), read(&mut c.1, mine)), (Some(b"yes".to_vec()), Some(vec![])));
        // who is there, and who is not any more; a signal, and a question
        c.1.kids.insert(99, Kid { of: 50, group: 99, mask: 0o22, cwd: "/a b".into(), line: vec!["x".into(), "".into()], ..Default::default() });
        c.1.met += 1;
        all(&mut a, &mut b, &mut c, &mut up);
        let k = &a.1.kids[&99];
        assert!((k.of, k.group, k.mask, &k.cwd[..], k.line.len()) == (50, 99, 0o22, "/a b", 2) && b.1.kids[&99].by == 7);
        up.strike(99, 15);
        let hope = Queue::default();
        up.want(99, "fd/3", hope.clone());
        all(&mut a, &mut b, &mut c, &mut up);
        assert!(c.1.struck == [(99, 15)] && c.1.wanted.len() == 1 && (c.1.wanted[0].0, &c.1.wanted[0].1[..]) == (99, "fd/3"));
        let to = c.1.wanted.remove(0).2;
        c.1.deliver(&to, b".", vec![], 0);
        drop(to);
        c.1.kids.clear();
        c.1.met += 1;
        all(&mut a, &mut b, &mut c, &mut up);
        assert!(matches!(b.1.parcel(&hope), Err((v, f, _)) if v == b"." && f.is_empty()) && Rc::strong_count(&hope) == 1 && a.1.kids.is_empty() && b.1.kids.is_empty());
        // and the end
        c.1.close(far).unwrap();
        c.1.close(mine).unwrap();
        all(&mut a, &mut b, &mut c, &mut up);
        assert_eq!(a.1.recv(near, &mut d).unwrap().map(|g| (g.n, g.from)), Some((0, None)));
        a.1.close(near).unwrap();
        all(&mut a, &mut b, &mut c, &mut up);
        assert!(a.0.lines.is_empty() && b.0.lines.is_empty() && c.0.lines.is_empty() && up.lines.is_empty());
    }
    #[test]
    fn one_device() {
        let (mut app, mut one, mut two): ((Kin, Files), (Kin, Files), (Kin, Files)) = Default::default();
        let other = std::cell::RefCell::new(Kin::default());
        // the app has two programs
        let swap = |app: &mut (Kin, Files)| std::mem::swap(&mut app.0, &mut *other.borrow_mut());
        let all = |app: &mut (Kin, Files), one: &mut (Kin, Files), two: &mut (Kin, Files)| for _ in 0..3 { turn(app, one); swap(app); turn(app, two); swap(app); };
        // the first one is a server at both addresses, and has a local socket
        let (a, b, l) = (net(&mut one.1, 1), net(&mut one.1, 2), one.1.unix(2 | 2048));
        assert_eq!((one.1.tcp_bind(a, (SELF, 9050)), one.1.tcp_bind(b, (SIX, 9050)), one.1.tcp_listen(a), one.1.tcp_listen(b), one.1.unix_bind(l, b"\0satu")), (Ok(()), Ok(()), Ok(Some(1)), Ok(Some(2)), Ok(())));
        all(&mut app, &mut one, &mut two);
        // so the port is taken everywhere, and nobody else gets it
        for f in [&mut app.1, &mut two.1] { let s = net(f, 3); assert_eq!((f.tcp_bind(s, (SELF, 9050)), f.tcp_bind(s, ([0; 4], 9050)), f.tcp_bind(s, (SELF, 9051)), f.doors().len()), (Err(98), Err(98), Ok(()), 3)); f.close(s).unwrap(); }
        // the app, and the other program by way of it
        for (who, ip) in [(0, SELF), (1, SIX)] {
            macro_rules! f { () => { if who == 0 { &mut app.1 } else { &mut two.1 } } }
            let c = net(f!(), 4);
            assert_eq!(f!().tcp_connect(c, &crate::vfs::seen(ip), 9050), Some(4));
            // more than is on its way at once
            let d: Vec<u8> = (0..300_000u32).map(|x| (x * 7 >> 3) as u8).collect();
            assert_eq!(f!().write(c, &d, None), Ok(d.len()));
            all(&mut app, &mut one, &mut two);
            assert_eq!(one.1.unix_accept([b, a][who], 2048), Ok(None));
            let s = one.1.unix_accept([a, b][who], 2048).unwrap().unwrap();
            assert_eq!((one.1.tcp_end(s, false), one.1.tcp_end(s, true)), (f!().tcp_end(c, true), f!().tcp_end(c, false)));
            let mut got = vec![];
            while got.len() < d.len() { got.extend(read(&mut one.1, s).unwrap()); all(&mut app, &mut one, &mut two); }
            assert!(got == d && read(&mut one.1, s).is_none());
            // one direction ends before the other
            f!().get(c).unwrap().borrow_mut().shut(1);
            all(&mut app, &mut one, &mut two);
            assert_eq!((read(&mut one.1, s), one.1.write(s, b"ya", None)), (Some(vec![]), Ok(2)));
            one.1.close(s).unwrap();
            all(&mut app, &mut one, &mut two);
            assert_eq!((read(f!(), c), read(f!(), c)), (Some(b"ya".to_vec()), Some(vec![])));
            f!().close(c).unwrap();
            all(&mut app, &mut one, &mut two);
        }
        assert!(app.0.lines.is_empty() && one.0.lines.is_empty() && two.0.lines.is_empty() && other.borrow().lines.is_empty());
        // the local socket; and whoever writes hears that nobody reads any more
        let c = two.1.unix(2 | 2048);
        two.1.unix_connect(c, b"\0satu").unwrap();
        all(&mut app, &mut one, &mut two);
        let s = one.1.unix_accept(l, 2048).unwrap().unwrap();
        one.1.close(s).unwrap();
        all(&mut app, &mut one, &mut two);
        assert_eq!((read(&mut two.1, c), two.1.write(c, b"x", None)), (Some(vec![]), Err(32)));
        // what a program has sent before its end arrives, and then its ports are free
        let c = net(&mut app.1, 5);
        assert_eq!(app.1.tcp_connect(c, &SELF, 9050), Some(5));
        all(&mut app, &mut one, &mut two);
        let s = one.1.unix_accept(a, 2048).unwrap().unwrap();
        assert_eq!(one.1.write(s, &[7; 200_000], None), Ok(200_000));
        while let Some(x) = one.0.say(&mut one.1, true) { app.0.hear(&mut app.1, &x); }
        app.0 = Kin::default();
        assert_eq!((read(&mut app.1, c).unwrap().len(), read(&mut app.1, c)), (200_000, Some(vec![])));
        let s = net(&mut app.1, 6);
        assert_eq!((app.1.tcp_bind(s, (SELF, 9050)), app.1.doors().len()), (Ok(()), 0));
    }
}
