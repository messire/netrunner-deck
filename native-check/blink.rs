// What Windows answers while a folder is made and removed by another thread, and for how long.
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};
#[link(name = "ntdll")]
extern "system" { fn RtlGetLastNtStatus() -> i32; }

fn main() {
    for burners in [0usize, 4, 16] {
        let root = std::env::temp_dir().join(format!("blink-{}-{burners}", std::process::id()));
        let (from, to) = (root.join("from"), root.join("to"));
        let trial = from.join("trial");
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let ends = Arc::new(AtomicBool::new(false));
        let (made, refused) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        let mut all = vec![];
        for _ in 0..burners { let e = ends.clone(); all.push(std::thread::spawn(move || { let mut x = 1u64; while !e.load(Relaxed) { x = std::hint::black_box(x.wrapping_mul(31)); } })); }
        { let (e, t, m, r) = (ends.clone(), trial.clone(), made.clone(), refused.clone());
          all.push(std::thread::spawn(move || while !e.load(Relaxed) {
            if std::fs::create_dir_all(&t).is_err() { r.fetch_add(1, Relaxed); }
            if std::fs::remove_dir_all(&t).is_ok() { m.fetch_add(1, Relaxed); } else { r.fetch_add(1, Relaxed); }
          })); }
        let start = Instant::now();
        let mut answers: BTreeMap<String, u64> = BTreeMap::new();
        let mut streaks: Vec<(u32, u128, u64, u64)> = vec![];
        let mut copies = 0u64;
        while start.elapsed() < Duration::from_secs(40) {
            copies += 1;
            for e in std::fs::read_dir(&from).unwrap().flatten() {
                if !e.path().is_dir() { continue; }
                let (mut n, at, m0, r0) = (0u32, Instant::now(), made.load(Relaxed), refused.load(Relaxed));
                loop {
                    let got = std::fs::read_dir(e.path());
                    let nt = unsafe { RtlGetLastNtStatus() };
                    match got {
                        Ok(d) => { let _ = d.flatten().count(); let _ = std::fs::create_dir_all(to.join("trial")); break; }
                        Err(x) => {
                            *answers.entry(format!("{:?} os {:?} nt {:#x} is_dir {}", x.kind(), x.raw_os_error(), nt, e.path().is_dir())).or_default() += 1;
                            if x.kind() != ErrorKind::PermissionDenied || at.elapsed() > Duration::from_secs(10) { break; }
                            n += 1;
                            std::thread::sleep(Duration::from_millis(1));
                        }
                    }
                }
                if n > 0 { streaks.push((n, at.elapsed().as_millis(), made.load(Relaxed) - m0, refused.load(Relaxed) - r0)); }
            }
        }
        ends.store(true, Relaxed);
        for t in all { t.join().unwrap(); }
        streaks.sort_by(|a, b| b.cmp(a));
        println!("== burners {burners}: {copies} copies, {} removed, {} refused to the other thread", made.load(Relaxed), refused.load(Relaxed));
        for (k, v) in &answers { println!("   {v:8} {k}"); }
        println!("   {} streaks of refusals; longest (tries, ms, removals meanwhile, refusals of the other): {:?}", streaks.len(), &streaks[..streaks.len().min(8)]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
