use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How many hours of work are kept.
const HOURS: usize = 72;

/// How many names of work an hour holds; the work of any other name goes to `other`.
const NAMES: usize = 128;

/// Name of the file of the state directory that keeps the counts between two runs of the server.
const FILE: &str = "usage.json";

/// Work done under one name in one hour: how many times, the processor time of its threads in microseconds and the bytes answered.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Work {
    times: u64,
    cpu: u64,
    bytes: u64,
}

/// The work of one hour by name, and the processor time in microseconds and the bytes read of the whole process in that hour.
#[derive(Default)]
struct Hour {
    work: HashMap<String, Work>,
    cpu: u64,
    read: u64,
}

/// The work of the last `HOURS` hours, by the number of the hour since 1970, and the last totals read of the process.
#[derive(Default)]
struct Meter {
    hours: BTreeMap<u64, Hour>,
    seen: Option<(u64, u64)>,
}

static METER: LazyLock<Mutex<Meter>> = LazyLock::new(Default::default);

impl Meter {
    /// Return the counts of the hour `hour`, dropping the oldest hours past `HOURS`.
    fn at(&mut self, hour: u64) -> &mut Hour {
        if !self.hours.contains_key(&hour) {
            self.hours.insert(hour, Hour::default());
            while self.hours.len() > HOURS { self.hours.pop_first(); }
        }
        self.hours.entry(hour).or_default()
    }

    /// Add one piece of work `name` of `cpu` microseconds that answered `bytes` to the hour `hour`.
    fn add(&mut self, hour: u64, name: &str, cpu: u64, bytes: u64) {
        let work = &mut self.at(hour).work;
        let name = if work.contains_key(name) || work.len() < NAMES { name } else { "other" };
        let w = match work.get_mut(name) { Some(w) => w, None => work.entry(name.to_string()).or_default() };
        *w = Work { times: w.times + 1, cpu: w.cpu + cpu, bytes: w.bytes + bytes };
    }

    /// Add to the hour `hour` what the process used since the last call, given its totals `now` (microseconds of processor, bytes
    /// read). The first call only takes the totals down.
    fn total(&mut self, hour: u64, now: (u64, u64)) {
        if let Some((cpu, read)) = self.seen.replace(now) {
            let h = self.at(hour);
            h.cpu += now.0.saturating_sub(cpu);
            h.read += now.1.saturating_sub(read);
        }
    }

    /// Return the counts as {hours: [{hour: when it began in seconds since 1970, cpu_ms, read_bytes, work: {<name>: {times, cpu_ms,
    /// bytes}}}]}, oldest first, with the work that took most processor first.
    fn json(&self) -> Value {
        let ms = |us: u64| us as f64 / 1000.0;
        let hours: Vec<Value> = self.hours.iter().map(|(at, h)| {
            let mut work: Vec<_> = h.work.iter().collect();
            work.sort_by(|a, b| b.1.cpu.cmp(&a.1.cpu).then(a.0.cmp(b.0)));
            let work: serde_json::Map<String, Value> = work.into_iter().map(|(n, w)| (n.clone(), json!({"times": w.times, "cpu_ms": ms(w.cpu), "bytes": w.bytes}))).collect();
            json!({"hour": at * 3600, "cpu_ms": ms(h.cpu), "read_bytes": h.read, "work": work})
        }).collect();
        json!({"hours": hours})
    }

    /// Take in the hours of `kept`, in the shape of `json`, that are not counted here yet, ignoring what has another shape.
    fn take(&mut self, kept: &Value) {
        let us = |v: &Value| (v.as_f64().unwrap_or(0.0) * 1000.0) as u64;
        for h in kept["hours"].as_array().into_iter().flatten() {
            let Some(at) = h["hour"].as_u64().map(|s| s / 3600).filter(|at| !self.hours.contains_key(at)) else { continue };
            let work = h["work"].as_object().into_iter().flatten().take(NAMES + 1)
                .map(|(n, w)| (n.clone(), Work { times: w["times"].as_u64().unwrap_or(0), cpu: us(&w["cpu_ms"]), bytes: w["bytes"].as_u64().unwrap_or(0) })).collect();
            *self.at(at) = Hour { work, cpu: us(&h["cpu_ms"]), read: h["read_bytes"].as_u64().unwrap_or(0) };
        }
    }
}

/// Return the number of the current hour since 1970.
fn hour() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() / 3600)
}

/// Return the processor time this thread used, in the units of `per_us`.
#[cfg(windows)]
fn thread() -> u64 {
    use windows_sys::Win32::System::{Threading::GetCurrentThread, WindowsProgramming::QueryThreadCycleTime};
    let mut n = 0;
    unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut n) };
    n
}

/// Return the processor time this thread used, in the units of `per_us`.
#[cfg(unix)]
fn thread() -> u64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

/// Return how many units of `thread` make one microsecond, measured once by keeping a thread busy for three milliseconds.
fn per_us() -> f64 {
    static RATE: LazyLock<f64> = LazyLock::new(|| (0..3).map(|_| {
        let (at, from) = (Instant::now(), thread());
        while at.elapsed() < Duration::from_millis(1) { std::hint::spin_loop(); }
        (thread() - from) as f64 / at.elapsed().as_micros().max(1) as f64
    }).fold(1.0, f64::max));
    *RATE
}

/// Return the microseconds of processor and the bytes read of this process since it started.
#[cfg(windows)]
fn process() -> (u64, u64) {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessIoCounters, GetProcessTimes, IO_COUNTERS};
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut born, mut gone, mut kernel, mut user) = (zero, zero, zero, zero);
    let mut io: IO_COUNTERS = unsafe { std::mem::zeroed() };
    unsafe {
        GetProcessTimes(GetCurrentProcess(), &mut born, &mut gone, &mut kernel, &mut user);
        GetProcessIoCounters(GetCurrentProcess(), &mut io);
    }
    let us = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) / 10;
    (us(kernel) + us(user), io.ReadTransferCount)
}

/// Return the microseconds of processor this process used since it started, and 0 for the bytes read, which are not counted here.
#[cfg(unix)]
fn process() -> (u64, u64) {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t) };
    (t.tv_sec as u64 * 1_000_000 + t.tv_nsec as u64 / 1000, 0)
}

/// Run `f` on this thread, count it as work `name` with the processor time it took and the bytes `size` finds in its result, and
/// return the result. `name` says only the kind of work: it never holds an id, a file name, a text or a parameter.
pub fn run<T>(name: &str, size: impl FnOnce(&T) -> u64, f: impl FnOnce() -> T) -> T {
    let from = thread();
    let out = f();
    let cpu = (thread() - from) as f64 / per_us();
    let bytes = size(&out);
    METER.lock().unwrap_or_else(|e| e.into_inner()).add(hour(), name, cpu as u64, bytes);
    out
}

/// Return the counts of the last hours (see `Meter::json`), with the totals of the process up to now.
pub fn report() -> Value {
    let mut m = METER.lock().unwrap_or_else(|e| e.into_inner());
    m.total(hour(), process());
    m.json()
}

/// Take in the counts kept in the state directory `home` by an earlier run and start counting the whole process.
pub fn load(home: &Path) {
    let kept = std::fs::read(home.join(FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    let mut m = METER.lock().unwrap_or_else(|e| e.into_inner());
    m.take(&kept);
    m.total(hour(), process());
}

/// Keep the counts in the state directory `home`, ignoring a failure to write them.
pub fn save(home: &Path) {
    let (tmp, text) = (home.join(format!("{FILE}.tmp")), report().to_string());
    if std::fs::write(&tmp, text).is_ok() { let _ = std::fs::rename(&tmp, home.join(FILE)); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_adds_up_by_hour_and_name_within_a_fixed_size_and_survives_a_restart() {
        let mut m = Meter::default();
        m.add(1, "GET /api/files", 1500, 10);
        m.add(1, "GET /api/files", 500, 5);
        m.total(1, (1_000, 50));
        m.total(1, (4_000, 90));
        assert_eq!(m.json()["hours"][0], json!({"hour": 3600, "cpu_ms": 3.0, "read_bytes": 40, "work": {"GET /api/files": {"times": 2, "cpu_ms": 2.0, "bytes": 15}}}));
        for i in 0..NAMES * 2 { m.add(2, &format!("n{i}"), 1, 0); }
        assert_eq!(m.hours[&2].work.len(), NAMES + 1);
        assert_eq!(m.hours[&2].work["other"].times, NAMES as u64);
        let mut again = Meter::default();
        again.take(&m.json());
        again.take(&json!({"hours": "?"}));
        assert_eq!(again.json(), m.json());
        for h in 3..HOURS as u64 * 2 { m.add(h, "x", 1, 0); }
        assert_eq!((m.hours.len(), m.hours.contains_key(&1)), (HOURS, false));
    }

    #[test]
    fn busy_work_costs_about_its_time_and_a_pause_costs_nothing() {
        let cost = |f: &dyn Fn()| { let from = thread(); f(); (thread() - from) as f64 / per_us() / 1000.0 };
        let busy = cost(&|| { let at = Instant::now(); while at.elapsed() < Duration::from_millis(40) { std::hint::spin_loop(); } });
        assert!(busy > 4.0 && busy < 60.0, "{busy}");
        assert!(cost(&|| std::thread::sleep(Duration::from_millis(40))) < 4.0);
    }
}
