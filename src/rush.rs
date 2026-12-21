/// Note that an artboard is being published. On Windows, the Chrome that takes the pictures of the canvas then runs below the
/// priority of this process, with every process it started, so the publishes go ahead of the pictures; it is back beside it
/// once QUIET passes without a publish, or after CEILING of publishes that never pause, so the pictures always come out. On
/// other systems nothing changes, since raising a priority again needs a permission there.
pub fn publishing() {
    #[cfg(windows)]
    windows::publishing();
}

#[cfg(windows)]
pub(crate) mod windows {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::JobObjects::*;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS};

    const QUIET: Duration = Duration::from_secs(2);
    const CEILING: Duration = Duration::from_secs(30);

    #[derive(Clone, Copy)]
    struct Rush { since: Instant, last: Instant }

    impl Rush {
        /// Return the rush after a publish at `now`: `old` going on, or a new one when `old` is None or over.
        fn next(old: Option<Rush>, now: Instant) -> Rush {
            match old { Some(r) if !r.over(now) => Rush { last: now, ..r }, _ => Rush { since: now, last: now } }
        }

        /// Return whether QUIET has passed at `now` since the last publish of the rush.
        fn over(&self, now: Instant) -> bool { now.duration_since(self.last) >= QUIET }

        /// Return whether the pictures give way at `now`: the rush is not over and has not lasted CEILING.
        fn gives_way(&self, now: Instant) -> bool { !self.over(now) && now.duration_since(self.since) < CEILING }
    }

    struct State { rush: Option<Rush>, followed: bool, job: usize, low: bool }
    static STATE: Mutex<State> = Mutex::new(State { rush: None, followed: false, job: 0, low: false });

    impl State {
        /// Give the browser for pictures the priority the rush asks for at `now`, when it has another.
        fn apply(&mut self, now: Instant) {
            let low = self.rush.is_some_and(|r| r.gives_way(now));
            if low != self.low { self.low = low; limit(self.job as HANDLE, Some(low)); }
        }
    }

    /// Return the priority classes of the browser for pictures beside a server of class `own`, (giving way, otherwise): one step
    /// below the server and the same as it, never above normal; both idle under an idle server.
    fn classes(own: u32) -> (u32, u32) {
        match own {
            BELOW_NORMAL_PRIORITY_CLASS | IDLE_PRIORITY_CLASS => (IDLE_PRIORITY_CLASS, own),
            _ => (BELOW_NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS),
        }
    }

    /// Set the limits of the job object `job`: its processes end when its last handle closes and, with `low`, all of them,
    /// the running ones too, get the class that gives way to this process (true) or the one beside it (false), see `classes`.
    /// A null `job` is left alone.
    pub(crate) fn limit(job: HANDLE, low: Option<bool>) {
        if job.is_null() { return; }
        unsafe {
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if let Some(low) = low {
                info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_PRIORITY_CLASS;
                let (under, beside) = classes(GetPriorityClass(GetCurrentProcess()));
                info.BasicLimitInformation.PriorityClass = if low { under } else { beside };
            }
            SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const _, std::mem::size_of_val(&info) as u32);
        }
    }

    /// Put `child` and every process it starts from here on in a new job object, whose processes end when this one ends, and
    /// return the job; null when Windows refuses to make one.
    pub(crate) fn tie(child: &std::process::Child) -> HANDLE {
        use std::os::windows::io::AsRawHandle;
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            limit(job, None);
            if !job.is_null() { AssignProcessToJobObject(job, child.as_raw_handle() as _); }
            job
        }
    }

    /// Make `job` the job object of the browser for pictures and give it the priority the rush asks for.
    pub(crate) fn adopt(job: HANDLE) {
        let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
        s.job = job as usize;
        s.low = false;
        s.apply(Instant::now());
    }

    /// Note a publish, lower the browser for pictures while the rush asks for it, and follow the rush until it is over.
    pub fn publishing() {
        let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        s.rush = Some(Rush::next(s.rush, now));
        s.apply(now);
        if !s.followed { s.followed = true; std::thread::spawn(follow); }
    }

    /// Every 200 ms give the browser for pictures the priority the rush asks for, and end with the rush.
    fn follow() {
        loop {
            std::thread::sleep(Duration::from_millis(200));
            let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            s.apply(now);
            if s.rush.is_none_or(|r| r.over(now)) { s.rush = None; s.followed = false; return; }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::io::{BufRead, Write};
        use std::process::{Command, Stdio};

        /// Return the priority class of the running process `pid`.
        fn class(pid: u32) -> u32 {
            use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION}};
            unsafe {
                let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                assert!(!h.is_null(), "{}", std::io::Error::last_os_error());
                let c = GetPriorityClass(h);
                CloseHandle(h);
                c
            }
        }

        /// Pictures give way from the first publish until 2 s after the last, for 30 s at most however many follow.
        #[test]
        fn a_rush_gives_way_until_it_pauses_or_lasts_too_long() {
            let t = Instant::now();
            let at = |ms: u64| t + Duration::from_millis(ms);
            let one = Rush::next(None, t);
            assert!(one.gives_way(at(0)) && one.gives_way(at(1999)) && !one.gives_way(at(2000)));
            let mut long = one;
            for s in 1..=40 { long = Rush::next(Some(long), at(s * 1000)); assert_eq!(long.gives_way(at(s * 1000)), s < 30, "{s} s"); }
            assert!(!long.over(at(41_999)) && long.over(at(42_000)));
            assert!(Rush::next(Some(long), at(42_000)).gives_way(at(42_000)));
        }

        /// The browser goes one step below the server and never above it.
        #[test]
        fn the_browser_goes_one_step_below_the_server_and_back_beside_it() {
            assert_eq!(classes(NORMAL_PRIORITY_CLASS), (BELOW_NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS));
            assert_eq!(classes(BELOW_NORMAL_PRIORITY_CLASS), (IDLE_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS));
        }

        /// A rush lowers the processes of the job that already run, the first one and the one it started, and its end raises them.
        #[test]
        fn a_rush_lowers_the_running_processes_of_the_job_and_its_end_raises_them() {
            let mut parent = Command::new("powershell")
                .args(["-NoProfile", "-Command", "[void][Console]::ReadLine(); $p = Start-Process ping -ArgumentList '-n','120','127.0.0.1' -PassThru -WindowStyle Hidden; $p.Id; Start-Sleep 120"])
                .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            let (own, alone) = (class(std::process::id()), class(parent.id()));
            let job = tie(&parent);
            let tied = class(parent.id());
            parent.stdin.take().unwrap().write_all(b"go\n").unwrap();
            let mut line = String::new();
            std::io::BufReader::new(parent.stdout.take().unwrap()).read_line(&mut line).unwrap();
            let child: u32 = line.trim().parse().unwrap();
            let pid = parent.id();
            let t = Instant::now();
            let mut s = State { rush: Some(Rush::next(None, t)), followed: true, job: job as usize, low: false };
            let started = (class(pid), class(child));
            let mut seen = Vec::new();
            for at in [t, t + QUIET, t] { s.apply(at); seen.push((class(pid), class(child))); }
            let _ = parent.kill();
            let _ = parent.wait();
            let (under, beside) = classes(own);
            let (low, normal) = ((under, under), (beside, beside));
            let told = format!("priority classes (32 normal, 16384 below, 64 idle): this test {own}; the process before the job {alone}, in it {tied}; it and its child {started:?}; lowered, raised, lowered {seen:?}");
            writeln!(std::io::stderr(), "{told}").unwrap();
            assert_eq!(seen, [low, normal, low], "{told}");
        }
    }
}
