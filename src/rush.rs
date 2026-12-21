/// Note that an artboard is being published. On Windows, the Chrome that takes the pictures of the canvas then runs below
/// normal priority, with every process it started, so the publishes go ahead of the pictures; it is back at normal priority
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
    use windows_sys::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS};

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

    /// Set the limits of the job object `job`: its processes end when its last handle closes and, with `low`, all of them,
    /// the running ones too, get below normal priority (true) or normal priority (false). A null `job` is left alone.
    pub(crate) fn limit(job: HANDLE, low: Option<bool>) {
        if job.is_null() { return; }
        unsafe {
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if let Some(low) = low {
                info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_PRIORITY_CLASS;
                info.BasicLimitInformation.PriorityClass = if low { BELOW_NORMAL_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS };
            }
            SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const _, std::mem::size_of_val(&info) as u32);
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
        use std::io::BufRead;
        use std::process::{Command, Stdio};

        /// Return the priority class of the running process `pid`.
        fn class(pid: u32) -> u32 {
            use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::{GetPriorityClass, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION}};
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

        /// A publish lowers the browser for pictures and the processes it already started, and all are normal again afterwards.
        #[test]
        fn a_publish_lowers_the_running_browser_and_its_processes_and_then_raises_them() {
            let mut cmd = Command::new("powershell");
            cmd.args(["-NoProfile", "-Command", "Start-Sleep 1; $p = Start-Process ping -ArgumentList '-n','120','127.0.0.1' -PassThru -WindowStyle Hidden; $p.Id; Start-Sleep 120"])
                .stdin(Stdio::null()).stdout(Stdio::piped());
            let mut parent = crate::shot::spawn_tied(cmd, true).unwrap();
            let mut line = String::new();
            std::io::BufReader::new(parent.stdout.take().unwrap()).read_line(&mut line).unwrap();
            let child: u32 = line.trim().parse().unwrap();
            let pid = parent.id();
            let both = || (class(pid), class(child));
            let before = both();
            publishing();
            let during = both();
            let end = Instant::now() + Duration::from_secs(60);
            while both() != (NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS) && Instant::now() < end { std::thread::sleep(Duration::from_millis(100)); }
            let after = both();
            let _ = parent.kill();
            let _ = parent.wait();
            assert_eq!(before, (NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS));
            assert_eq!(during, (BELOW_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS));
            assert_eq!(after, before);
        }
    }
}
