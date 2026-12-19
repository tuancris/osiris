//! `Win32::System::SystemInformation`: wall-clock time.

use crate::w::foundation::*;

fn now(local: bool) -> SYSTEMTIME {
    let mut tv = libc::timeval { tv_sec: 0, tv_usec: 0 };
    unsafe { libc::gettimeofday(&mut tv, std::ptr::null_mut()) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let t = tv.tv_sec;
    unsafe {
        if local {
            libc::localtime_r(&t, &mut tm);
        } else {
            libc::gmtime_r(&t, &mut tm);
        }
    }
    SYSTEMTIME {
        wYear: (tm.tm_year + 1900) as u16,
        wMonth: (tm.tm_mon + 1) as u16,
        wDayOfWeek: tm.tm_wday as u16,
        wDay: tm.tm_mday as u16,
        wHour: tm.tm_hour as u16,
        wMinute: tm.tm_min as u16,
        wSecond: tm.tm_sec as u16,
        wMilliseconds: (tv.tv_usec / 1000) as u16,
    }
}

pub unsafe fn GetLocalTime() -> SYSTEMTIME {
    now(true)
}

pub unsafe fn GetSystemTime() -> SYSTEMTIME {
    now(false)
}

pub unsafe fn GetTickCount64() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    ts.tv_sec as u64 * 1000 + ts.tv_nsec as u64 / 1_000_000
}

pub unsafe fn GetTickCount() -> u32 {
    unsafe { GetTickCount64() as u32 }
}
