//! A window for each app, on Windows. The process of the home screen is there from the first moment to the last (`Hub`): it has the claim of the device, adb, and a line to the process of each
//! app that is open (win/mate.rs). It starts them, passes on what they say to each other, and hears how they end. An app (`App`) ends when its user closes its window, when it is done or falls,
//! or when its files are about to change, and never because somebody opens another one or goes to the home screen.
use crate::{apk, details, fell, leave, link, os, tally, SAY};
use os::api::*;
use os::mate::{self, Line, *};
use os::window as w;
use std::time::Instant;
use tinydroid_core::fw::mate::{ALL, HUB, MOST};
use tinydroid_core::machine::Machine;
use tinydroid_core::tr;

fn toast(m: &mut Machine, s: &str) { if let Some((ms, t)) = s.split_once(' ') { tinydroid_core::fw::sysui::toast(&mut m.vm, t, ms.parse().unwrap_or(5000)); } }
fn text(b: &[u8]) -> String { String::from_utf8_lossy(b).into_owned() }

/// An app that is to open once more when it has ended: with what, what it says to its user then, and its window
#[derive(Default)]
struct Again { cmd: String, say: String, place: String, room: String, before: String }
struct One {
    slot: u32, line: Line, child: H, apk: String, budget: u32,
    /// its package was told to the others
    told: bool,
    /// it was told to end, and has time until then
    until: Option<Instant>,
    /// what it has said before it ended
    again: Option<Again>, said: Option<(bool, String)>, closed: bool, broke: Option<[u32; 7]>,
}
#[derive(Default)]
pub struct Hub { all: Vec<One>, /* what this process was started with */ same: Vec<String>, logs: bool, since: Option<Instant>, /* all of it ends */ over: bool }
impl Hub {
    pub fn new(same: Vec<String>, since: Instant, logs: bool, data: &str, m: &mut Machine) -> Hub {
        mate::share(data);
        m.mate_begin(HUB, false);
        Hub { same, since: Some(since), logs, ..Default::default() }
    }
    /// How much memory the apps that are open have for themselves, in KiB, how many they are, and the sum of their budgets (Home.java)
    pub fn holds(&self) -> (u64, u32, u32) { (self.all.iter().map(|x| { let mut c = Counters { cb: 96, ..Default::default() }; if unsafe { K32GetProcessMemoryInfo(x.child, &mut c, 96) } != 0 { c.pws as u64 >> 10 } else { 0 } }).sum(), self.all.len() as u32, self.all.iter().map(|x| x.budget).sum()) }
    /// Is an app open?
    pub fn any(&self) -> bool { !self.all.is_empty() }
    /// "<apk> <intent>", as from the home screen: a window for this app, or the one that it has comes to the front. "bring <apk>": a file that nobody has looked into yet
    pub fn open(&mut self, m: &mut Machine, cmd: &str) {
        if let Some(f) = cmd.strip_prefix("bring ") { m.tell("Ltinydroid/Mate;", "host(Ljava/lang/String;)V", &format!("bring {f}")); return; }
        self.start(m, Again { cmd: cmd.into(), ..Default::default() });
    }
    fn start(&mut self, m: &mut Machine, a: Again) {
        let file = apk(&a.cmd).to_string();
        if self.over || file.is_empty() { return; }
        if let Some(x) = self.all.iter_mut().find(|x| x.apk == file) {
            m.mate().front = x.slot;
            // one that is about to end opens again after that
            if x.until.is_some() || x.closed || x.line.dead || x.again.is_some() { x.again = Some(a); return; }
            unsafe { w::may(GetProcessId(x.child)); }
            x.line.say(COME, a.cmd[file.len()..].trim_start().as_bytes());
            return;
        }
        let Some(slot) = (1..=MOST).find(|n| self.all.iter().all(|x| x.slot != *n)) else { toast(m, &format!("5000 {}", tr!("Too many apps are open. Close one of them first."))); return };
        let Some((mut line, ends)) = Line::pair() else { return };
        let from = w::ms();
        let since = self.since.map_or(1., |t| t.elapsed().as_secs_f64().max(1.)).to_string();
        w::lend(m.made());
        let c = std::env::current_exe().and_then(|p| {
            let mut c = std::process::Command::new(p);
            c.args(["--open", &a.cmd, "--age", &since, "--mate", &format!("{},{slot},{}", ends.hand(), self.logs as u32)]).args(&self.same);
            c.env("TINYDROID_LEFT", format!("{from} {from}")).env_remove(SAY);
            for (k, v) in [(SAY, &a.say), (w::PLACE, &a.place), (w::ROOM, &a.room), (w::BEFORE, &a.before)] { if !v.is_empty() { c.env(k, v); } }
            c.spawn()
        });
        drop(ends);
        for v in [w::ROOM, w::BEFORE] { std::env::remove_var(v); }
        let c = match c { Ok(c) => c, Err(e) => { toast(m, &format!("6000 {}", tr!("Tinydroid can't start itself again: {0}", e))); w::front(); return; } };
        w::may(c.id());
        line.hello("");
        // who is there, and at last this one: then it knows that these are all
        for x in self.all.iter().filter(|x| x.told) { line.word(THERE, x.slot, x.line.pkg.as_bytes()); }
        line.word(THERE, HUB, m.vm.ext.fw.pkg.as_bytes());
        line.flush(50);
        use std::os::windows::io::IntoRawHandle;
        self.all.push(One { slot, line, child: c.into_raw_handle() as H, apk: file, budget: m.mate().budget, told: false, until: None, again: None, said: None, closed: false, broke: None });
        // what somebody types over adb is for this one from now on
        m.mate().front = slot;
    }
    /// The process of this package has to end, because its files are about to change or somebody has stopped it. `but`: whoever says so does not mean himself.
    pub fn stop(&mut self, pkg: &str, but: u32) { for x in self.all.iter_mut().filter(|x| x.slot != but && x.line.pkg == pkg && x.until.is_none()) { x.line.say(END, &[0]); x.until = Some(Instant::now() + std::time::Duration::from_secs(3)); } }
    /// All of them save and end.
    pub fn end(&mut self, m: &mut Machine) {
        self.over = true;
        let e = Instant::now() + std::time::Duration::from_secs(6);
        for x in &mut self.all { x.line.say(END, &[1]); x.until = Some(e); }
        while self.any() { self.turn(m); unsafe { Sleep(5); } }
    }
    /// What they say. Some: the last one of them has ended; true if its user has closed it, or if it has told him why
    pub fn turn(&mut self, m: &mut Machine) -> (Option<bool>, u64) {
        let (words, d) = m.mate_turn();
        for x in words { for o in self.all.iter_mut().filter(|o| x.to == ALL || x.to == o.slot) { o.line.word(FROM, HUB, &[&[x.kind], &x.b[..]].concat()); } }
        // (nobody here would hear it yet)
        if m.vm.ext.fw.main_looper == 0 { return (None, d); }
        let mut said = vec![];
        for x in &mut self.all { for (k, b) in x.line.turn() { said.push((x.slot, k, b)); } }
        for (from, k, b) in said { self.hear(m, from, k, &b); }
        let mut last = None;
        for i in (0..self.all.len()).rev() {
            let x = &mut self.all[i];
            unsafe {
                let ended = WaitForSingleObject(x.child, 0) == 0;
                if !ended {
                    // its line is gone, or its time is over: it does not end by itself
                    if x.line.dead && x.until.is_none() { x.until = Some(Instant::now() + std::time::Duration::from_secs(3)); }
                    if x.until.is_some_and(|u| Instant::now() > u) { TerminateProcess(x.child, 0); }
                    continue;
                }
            }
            // (it may have said something between the last look and its end)
            let (slot, more) = (x.slot, x.line.turn());
            for (k, b) in more { self.hear(m, slot, k, &b); }
            let x = self.all.remove(i);
            let quiet = self.gone(m, x);
            if !self.any() { last = Some(quiet); }
        }
        (last, d)
    }
    fn hear(&mut self, m: &mut Machine, from: u32, k: u8, b: &[u8]) {
        let Some(i) = self.all.iter().position(|x| x.slot == from) else { return };
        match k {
            HELLO => {
                let pkg = self.all[i].line.pkg.clone();
                if pkg.is_empty() || std::mem::replace(&mut self.all[i].told, true) { return; }
                m.mate_there(from, &pkg);
                for (_, x) in self.all.iter_mut().enumerate().filter(|x| x.0 != i) { x.line.word(THERE, from, pkg.as_bytes()); }
            }
            TO => {
                let Some((to, w)) = number(b) else { return };
                let Some((kind, w)) = w.split_first() else { return };
                if to == HUB || to == ALL { m.mate_says(from, *kind, w); }
                for o in self.all.iter_mut().filter(|o| o.slot != from && (to == ALL || to == o.slot)) { o.line.word(FROM, from, &b[4..]); }
            }
            OPEN => self.open(m, &text(b)),
            SHOW => { m.mate().front = HUB; w::front(); }
            FRONT => m.mate().front = from,
            AGAIN => {
                // (maybe because somebody has switched the network there)
                if !self.same.iter().any(|a| a == "--offline") { w::net(crate::disk::text(format!("{}\\network", std::env::var("TINYDROID_DATA").unwrap_or_default())).map_or(true, |s| s.trim() != "0")); }
                let s = text(b); let mut f = s.split('\0').map(String::from); let mut n = || f.next().unwrap_or_default(); self.all[i].again = Some(Again { cmd: n(), say: n(), place: n(), room: n(), before: n() }); }
            SAID => if let Some((c, t)) = b.split_first() { self.all[i].said = Some((*c != 0, text(t))); },
            BYE => self.all[i].closed = true,
            BUDGET => if let Some((n, _)) = number(b) { self.all[i].budget = n; },
            BROKE => if b.len() == 28 { let mut n = [0; 7]; for (v, c) in n.iter_mut().zip(b.chunks(4)) { *v = u32::from_le_bytes(c.try_into().unwrap()); } self.all[i].broke = Some(n); },
            BACK => link::expect(&std::env::var("TINYDROID_DATA").unwrap_or_default(), &text(b)),
            STOP => self.stop(&text(b), from),
            _ => {}
        }
    }
    /// Its process has ended. True: its user knows why.
    fn gone(&mut self, m: &mut Machine, mut x: One) -> bool {
        let mut code = 0;
        unsafe { GetExitCodeProcess(x.child, &mut code); CloseHandle(x.child); }
        let fault = x.broke.map(|n| (n[0], n[1])).or((code != 0).then_some((code, 0)));
        m.mate_gone(x.slot, fault.is_some() || x.said.as_ref().is_some_and(|s| s.0));
        for o in &mut self.all { o.line.word(GONE, x.slot, &[]); }
        if self.over { return true; }
        if let Some((c, at)) = fault {
            eprintln!("{} ended with {c:x}", x.apk);
            tally::of(m, &x.apk, c, at);
            let (stuck, long) = (c == os::STUCK, x.broke.is_some_and(|n| n[6] != 0));
            let t = match (stuck, long) {
                (true, true) => tr!("The app got stuck and was opened again.").to_string(), (true, false) => tr!("The app got stuck.").into(),
                (false, true) => tr!("The app stopped because of an error and was opened again.").into(),
                // (it has not even said what it broke of)
                _ if x.broke.is_none() => tr!("The app stopped while opening (code {0}).", format!("{c:08x}")), _ => tr!("The app stopped because of an error.").into(),
            };
            let t = format!("8000 {t} {}", details());
            // one that has not even run for half a minute would come back for ever
            if let (true, Some(n), None) = (long, x.broke, &x.again) { x.again = Some(Again { cmd: x.apk.clone(), say: t, place: n[2..6].iter().map(|v| (*v as i32).to_string()).collect::<Vec<_>>().join(" "), ..Default::default() }); } else { x.said = Some((true, t)); }
        }
        let mut quiet = x.closed;
        if let Some((bad, t)) = x.said { if bad { w::front(); quiet = true; } if w::hidden() == w::Hid::No { toast(m, &t); } }
        if let Some(a) = x.again { self.start(m, a); }
        quiet
    }
}

/// The process of an app
pub struct App { line: Line, pub apk: String, told: bool, /* what has come before it could hear it */ early: Vec<(u8, Vec<u8>)>, /* it has crashed */ pub fell: bool }
/// What the home screen wants from it
pub enum Do { /* save first, or not */ End(bool), Come(String) }
impl App {
    pub fn new(line: Line, apk: &str, m: &mut Machine) -> App {
        let mut a = App { line, apk: apk.into(), told: false, early: vec![], fell: false };
        a.line.hello("");
        a.line.flush(500);
        // before anything of the app runs it is known who else is open: what it says then is heard, and their folders are closed to it. (It is there already: `Hub::start`)
        let t = Instant::now();
        while !m.mate().others.contains_key(&HUB) && !a.line.dead && t.elapsed().as_secs() < 3 {
            for (k, b) in a.line.turn() { if let (THERE, Some((n, p))) = (k, number(&b)) { m.mate_knows(n, &text(p)); } else { a.early.push((k, b)); } }
            unsafe { Sleep(1); }
        }
        a
    }
    pub fn turn(&mut self, m: &mut Machine) -> (Vec<Do>, u64) {
        let hears = m.vm.ext.fw.main_looper != 0 && !m.vm.ext.fw.pkg.is_empty();
        // (its name first: what comes after that is from this app)
        if hears && !std::mem::replace(&mut self.told, true) { let p = m.vm.ext.fw.pkg.clone(); self.line.hello(&p); self.line.word(BUDGET, m.mate().budget, &[]); m.mate_meets(); }
        let (words, d) = m.mate_turn();
        for x in words { self.line.word(TO, x.to, &[&[x.kind], &x.b[..]].concat()); }
        for c in link::asked(m) { self.line.say(BACK, c.as_bytes()); }
        // (nobody here would hear it yet)
        if !hears { return (if self.line.gone() { vec![Do::End(false)] } else { vec![] }, d); }
        let mut v = vec![];
        for (k, b) in std::mem::take(&mut self.early).into_iter().chain(self.line.turn()) {
            match (k, number(&b)) {
                (FROM, Some((from, b))) if !b.is_empty() => m.mate_says(from, b[0], &b[1..]),
                (THERE, Some((n, p))) => m.mate_there(n, &text(p)),
                (GONE, Some((n, _))) => m.mate_gone(n, false),
                (END, _) => v.push(Do::End(b == [1])),
                (COME, _) => v.push(Do::Come(text(&b))),
                _ => {}
            }
        }
        // nothing goes on without the home screen
        if self.line.dead { v.push(Do::End(true)); }
        (v, d)
    }
    fn tell(&mut self, k: u8, s: &str) { w::may(self.line.pid); self.line.say(k, s.as_bytes()); }
    pub fn open(&mut self, cmd: &str) { self.tell(OPEN, cmd); }
    /// The home screen comes to the front.
    pub fn home(&mut self) { self.tell(SHOW, ""); }
    pub fn front(&mut self) { self.line.say(FRONT, &[]); }
    pub fn stop(&mut self, pkg: &str) { self.tell(STOP, pkg); }
    /// The end of this process. `again`: it opens once more, with this; `closed`: its user has closed it
    pub fn end(&mut self, m: &mut Machine, again: Option<&str>, closed: bool) -> ! {
        w::leave(m.made());
        let r = w::lies().0;
        leave(m);
        let v = |k: &str| std::env::var(k).unwrap_or_default();
        if closed { self.line.say(BYE, &[]); }
        if let Some(c) = again { self.tell(AGAIN, &[c.to_string(), v(SAY), format!("{} {} {} {}", r.l, r.t, r.r, r.b), v(w::ROOM), v(w::BEFORE)].join("\0")); }
        else if !v(SAY).is_empty() { let s = v(SAY); w::may(self.line.pid); self.line.say(SAID, &[&[self.fell as u8], s.as_bytes()].concat()); }
        self.line.flush(2000);
        w::quit()
    }
    /// It has crashed: why. Nothing: it did not answer any more, and opens again
    pub fn fell(&mut self, m: &mut Machine, why: &str) { let a = self.apk.clone(); fell(m, Some((&a, why))); self.fell = !why.is_empty(); }
}
