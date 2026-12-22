//! How busy the processor is, for the video timing lines in the log: this
//! program's share and the whole computer's, as percentages of all cores (like
//! Task Manager). Windows only; elsewhere nothing is measured.

/// Processor time used so far, in Windows' 100 ns units.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct Times {
    /// Time on all cores together (busy and idle).
    all: u64,
    idle: u64,
    /// This program's part of the busy time.
    ours: u64,
}

/// Measures from one call of [`CpuMeter::take`] to the next.
#[derive(Default)]
pub struct CpuMeter {
    last: Option<Times>,
}

impl CpuMeter {
    /// "Cipher Desk N%, whole PC M%" since the previous call, or "?" the first
    /// time and where it cannot be measured.
    pub fn take(&mut self) -> String {
        let now = now();
        let text = match (self.last, now) {
            (Some(before), Some(now)) => describe(before, now),
            _ => None,
        };
        self.last = now;
        text.unwrap_or_else(|| "?".to_owned())
    }
}

fn describe(before: Times, now: Times) -> Option<String> {
    let all = now.all.checked_sub(before.all).filter(|a| *a > 0)?;
    let idle = now.idle.saturating_sub(before.idle).min(all);
    let ours = now.ours.saturating_sub(before.ours).min(all);
    Some(format!(
        "Cipher Desk {}%, whole PC {}%",
        (ours * 100 + all / 2) / all,
        ((all - idle) * 100 + all / 2) / all
    ))
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn now() -> Option<Times> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes, GetSystemTimes};

    fn units(t: FILETIME) -> u64 {
        (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
    }
    let (mut idle, mut kernel, mut user) = Default::default();
    // SAFETY: each pointer is to a FILETIME that lives through the call.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    let (mut created, mut ended, mut our_kernel, mut our_user) = Default::default();
    // SAFETY: the current-process handle is always valid; the pointers are to
    // FILETIMEs that live through the call.
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut ended,
            &mut our_kernel,
            &mut our_user,
        )
    }
    .ok()?;
    Some(Times {
        // Windows counts idle time as part of kernel time.
        all: units(kernel) + units(user),
        idle: units(idle),
        ours: units(our_kernel) + units(our_user),
    })
}

#[cfg(not(windows))]
fn now() -> Option<Times> {
    None
}

#[cfg(test)]
mod tests {
    use super::{describe, Times};

    #[test]
    fn shares_are_of_all_cores() {
        let before = Times {
            all: 1000,
            idle: 500,
            ours: 100,
        };
        let now = Times {
            all: 5000,
            idle: 1500,
            ours: 1100,
        };
        assert_eq!(
            describe(before, now).as_deref(),
            Some("Cipher Desk 25%, whole PC 75%")
        );
        assert_eq!(describe(now, now), None);
    }
}
