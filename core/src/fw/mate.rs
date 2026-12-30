//! Several apps that are open at the same time, each in a window and a process of its own (host/src/win/mate.rs). All of them are parts of this one device: the home screen has started them, has a
//! line to each, and they end with it. They know nothing of each other but what goes through here: what one app may tell another one on a phone (broadcasts, a notification that is tapped, who
//! is to be heard; java/tinydroid/Mate.java), the effects on the sound, servers on the ports and local sockets of the device (adb/kin.rs), and for adb, which the home screen answers, the log and
//! the commands that only the process of an app can do (adb/far.rs). How that gets to another process is up to the host.
use crate::machine::Machine;
use crate::vm::*;
use std::collections::{BTreeMap, VecDeque};

/// Something for Mate.java on the other side; all effects; a line of the log; a piece of adb::kin; of adb::far
pub const WORD: u8 = 1;
pub const SOUND: u8 = 2;
pub const LOG: u8 = 3;
pub const KIN: u8 = 4;
pub const FAR: u8 = 5;
/// The number of the home screen; the others have one of 1 to `MOST`, and nobody has that of one that is open
pub const HUB: u32 = 0;
pub const MOST: u32 = 31;
/// For everybody else
pub const ALL: u32 = u32::MAX;
/// More than that is no message between apps (a phone says so at 1 MB)
const LONG: usize = 1 << 20;

pub struct Word { pub to: u32, pub kind: u8, pub b: Vec<u8> }
#[derive(Default)]
pub struct Mate {
    /// does this device have a process for each app, and which one is this
    pub on: bool, pub slot: u32,
    /// what the others are to be told
    pub out: Vec<Word>,
    /// does the home screen have adb? Then it wants to know what is logged here
    pub logs: bool,
    /// who is there besides, by number and package
    pub others: BTreeMap<u32, String>,
    /// which of them somebody has touched last, or the home screen: commands are for that one
    pub front: u32,
    /// for the home screen: how much memory the apps that are open have for themselves, in KiB, how many they are, and the sum of their budgets
    pub holds: (u64, u32, u32),
    /// above so many MiB this process packs what it does not use (Config::budget_mb; there without other processes, too)
    pub budget: u32,
    heard: VecDeque<Vec<u8>>, /* which turn of the effects they know */ told: Option<u32>,
    kin: BTreeMap<u32, crate::adb::kin::Kin>, pub far: crate::adb::far::Far,
}
impl Mate { pub fn say(&mut self, to: u32, kind: u8, b: Vec<u8>) { self.out.push(Word { to, kind, b }); } }
impl Machine {
    pub fn mate(&mut self) -> &mut Mate { &mut self.vm.ext.fw.mate }
    /// This process is one of several from the start, with this number.
    pub fn mate_begin(&mut self, slot: u32, logs: bool) {
        let m = &mut self.vm.ext.fw;
        (m.mate.on, m.mate.slot, m.mate.logs, m.audio.side) = (true, slot, logs, slot);
    }
    /// Another app is there now. What it keeps in its folders is closed to this one.
    pub fn mate_there(&mut self, slot: u32, pkg: &str) { if self.mate_knows(slot, pkg) { self.tell("Ltinydroid/Mate;", "host(Ljava/lang/String;)V", &format!("there {slot} {pkg}")); } }
    /// The same before anything of an app runs: what it says first is for these, too. They are greeted later (`mate_meets`). False: that was known
    pub fn mate_knows(&mut self, slot: u32, pkg: &str) -> bool {
        let f = &mut self.vm.ext.fw;
        if f.mate.others.insert(slot, pkg.into()).as_deref() == Some(pkg) { return false; }
        f.mate.told = None;
        if slot == HUB || f.mate.slot == HUB { f.mate.kin.entry(slot).or_default(); }
        self.near();
        true
    }
    pub fn mate_meets(&mut self) { for (n, p) in self.mate().others.clone() { self.tell("Ltinydroid/Mate;", "host(Ljava/lang/String;)V", &format!("there {n} {p}")); } }
    fn near(&mut self) { *self.vm.ext.files.watch.near.borrow_mut() = self.vm.ext.fw.mate.others.values().filter(|p| !p.is_empty()).cloned().collect(); }
    /// It has gone. `fell`: not by itself
    pub fn mate_gone(&mut self, slot: u32, fell: bool) {
        let f = &mut self.vm.ext.fw;
        f.mate.kin.remove(&slot);
        f.mate.far.gone(slot, fell);
        if f.mate.front == slot { f.mate.front = HUB; }
        if f.mate.others.remove(&slot).is_none() { return; }
        f.audio.effects.far(slot, &[]);
        self.near();
        self.vm.ext.files.stirred = true;
        self.tell("Ltinydroid/Mate;", "host(Ljava/lang/String;)V", &format!("gone {slot}"));
    }
    /// One of the others has said this.
    pub fn mate_says(&mut self, from: u32, kind: u8, b: &[u8]) {
        match kind {
            WORD => { self.vm.ext.fw.mate.heard.push_back([&from.to_le_bytes(), b].concat()); self.tell("Ltinydroid/Mate;", "host(Ljava/lang/String;)V", "word"); }
            SOUND => self.vm.ext.fw.audio.effects.far(from, b),
            LOG => if let (Some(a), Some((h, t))) = (self.vm.ext.adb.as_mut(), b.split_at_checked(16)) {
                let n = |i: usize| i32::from_le_bytes(h[i..i + 4].try_into().unwrap());
                let t = String::from_utf8_lossy(t);
                let (tag, m) = t.split_once('\0').unwrap_or((&t, ""));
                a.log.add(i64::from_le_bytes(h[..8].try_into().unwrap()), n(8) as u32, n(12), tag, m);
            },
            KIN => { let e = &mut self.vm.ext; if let Some(k) = e.fw.mate.kin.get_mut(&from) { k.hear(&mut e.files, b); } crate::natives::io::wake_io(&mut self.vm); }
            FAR => crate::adb::far::heard(self, from, b),
            _ => {}
        }
    }
    /// In every turn: what there is to tell. And when to come back at the latest, in ns
    pub fn mate_turn(&mut self) -> (Vec<Word>, u64) {
        if !self.vm.ext.fw.mate.on { return (vec![], u64::MAX); }
        let d = crate::adb::far::turn(self);
        let e = &mut self.vm.ext;
        let (f, m) = (&mut e.fw.audio, &mut e.fw.mate);
        let turn = f.effects.turn();
        if m.told.replace(turn) != Some(turn) && !m.others.is_empty() { let b = f.effects.own(); m.out.push(Word { to: ALL, kind: SOUND, b }); }
        for (slot, k) in &mut m.kin { while let Some(b) = k.say(&mut e.files, false) { m.out.push(Word { to: *slot, kind: KIN, b }); } }
        (std::mem::take(&mut m.out), d)
    }
}
impl Mate {
    /// Whoever develops an app reads its log over adb.
    pub fn log(&mut self, ms: i64, tid: u32, prio: i32, tag: &str, m: &str) {
        if self.out.len() > 4000 { return; }
        let mut b = [&ms.to_le_bytes()[..], &tid.to_le_bytes(), &prio.to_le_bytes(), tag.as_bytes(), &[0]].concat();
        b.extend(m.bytes().take(8000));
        self.say(HUB, LOG, b);
    }
}
pub fn register(n: &mut Nats) {
    n.class("Ltinydroid/Mate;");
    // (number of whom it is for, or -1 for all of them)
    n.n("tell", |vm, a| {
        let b = vm.heap.bytes(a.r(1)).to_vec();
        let m = &mut vm.ext.fw.mate;
        let ok = m.on && b.len() <= LONG;
        if ok { m.say(a.i(0) as u32, WORD, b); }
        Ok(ok as u64)
    });
    n.n("on", |vm, _| Ok(vm.ext.fw.mate.on as u64));
    n.n("slot", |vm, _| Ok(vm.ext.fw.mate.slot as u64));
    n.n("next", |vm, _| match vm.ext.fw.mate.heard.pop_front() { Some(b) => Ok(vm.arr_bytes(&b) as u64), None => Ok(0) });
    n.n("there", |vm, a| { let p = vm.str_get(a.r(0)); Ok((!p.is_empty() && vm.ext.fw.mate.others.values().any(|x| *x == p)) as u64) });
    n.n("who", |vm, _| { let s: String = vm.ext.fw.mate.others.iter().map(|(n, p)| format!("{n} {p}\n")).collect(); Ok(vm.str_new(&s) as u64) });
    // the lock of what all of them write (Fs::claim)
    n.n("claim", |vm, a| Ok(vm.ext.files.fs.claim("/data/system/.lock", a.z(0), 0) as u64));
}
