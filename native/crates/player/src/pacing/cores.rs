//! Give Windows a set of interchangeable high-performance CPUs for the
//! presentation thread on hybrid machines. Do not use hard affinity, change
//! other threads, override application CPU sets, or assume any core order.
use std::ptr::{null, null_mut};
use windows_sys::Win32::System::{SystemInformation::*, Threading::*};

fn preferred() -> Option<Vec<u32>> {
    // SAFETY: both calls use byte counts and the allocation is aligned
    // for CPU_SET_INFORMATION. Each variable length record is checked.
    unsafe {
        let mut bytes = 0;
        let process = GetCurrentProcess();
        GetSystemCpuSetInformation(null_mut(), 0, &mut bytes, process, 0);
        if bytes == 0 || bytes > 1024 * 1024 {
            return None;
        }
        let record = size_of::<SYSTEM_CPU_SET_INFORMATION>();
        let capacity = bytes as usize;
        let mut data = vec![SYSTEM_CPU_SET_INFORMATION::default(); capacity.div_ceil(record)];
        if GetSystemCpuSetInformation(data.as_mut_ptr(), bytes, &mut bytes, process, 0) == 0
            || bytes as usize > capacity
        {
            return None;
        }
        let mut pos = 0;
        let mut options = Vec::new();
        while pos + record <= bytes as usize {
            let rec = data
                .as_ptr()
                .cast::<u8>()
                .add(pos)
                .cast::<SYSTEM_CPU_SET_INFORMATION>()
                .read_unaligned();
            if rec.Size as usize > bytes as usize - pos || (rec.Size as usize) < record {
                return None;
            }
            if rec.Type == CpuSetInformation {
                let info = rec.Anonymous.CpuSet;
                if info.Anonymous1.AllFlags & 2 == 0 {
                    options.push((info.EfficiencyClass, info.Id));
                }
            }
            pos += rec.Size as usize;
        }
        let class = options.iter().map(|v| v.0).max()?;
        if options.iter().all(|v| v.0 == class) {
            return None;
        }
        let ids: Vec<_> = options
            .into_iter()
            .filter_map(|(c, id)| (c == class).then_some(id))
            .collect();
        (ids.len() >= 2).then_some(ids)
    }
}

fn selected() -> Option<Vec<u32>> {
    let mut n = 0;
    let mut ids = vec![0; 256];
    unsafe {
        if GetThreadSelectedCpuSets(
            GetCurrentThread(),
            ids.as_mut_ptr(),
            ids.len() as u32,
            &mut n,
        ) == 0
            || n as usize > ids.len()
        {
            return None;
        }
    }
    ids.truncate(n as usize);
    ids.sort_unstable();
    Some(ids)
}
pub(super) fn choose() -> Option<Vec<u32>> {
    unsafe {
        let mut n = 0;
        if GetProcessDefaultCpuSets(GetCurrentProcess(), null_mut(), 0, &mut n) == 0
            || n != 0
            || !selected()?.is_empty()
        {
            return None;
        }
        let mut ids = preferred()?;
        ids.sort_unstable();
        (SetThreadSelectedCpuSets(GetCurrentThread(), ids.as_ptr(), ids.len() as u32) != 0)
            .then_some(ids)
    }
}
pub(super) fn restore(ids: &[u32]) {
    if selected().as_deref() == Some(ids) {
        unsafe {
            SetThreadSelectedCpuSets(GetCurrentThread(), null(), 0);
        }
    }
}
#[cfg(test)]
#[test]
fn nested_preview_scope_restores_cpu_sets() {
    let before = selected();
    let outer = super::PreviewThread::enter();
    let expected = selected();
    println!("preferred {:?}, selected {:?}", preferred(), expected);
    drop(super::PreviewThread::enter());
    assert_eq!(expected, selected());
    drop(outer);
    assert_eq!(before, selected());
}

// Keep the dedicated preview thread latency sensitive even during window
// occlusion. Respect explicit caller policies. No process or global changes.
fn speed() -> Option<THREAD_POWER_THROTTLING_STATE> {
    let mut state = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: 0,
        StateMask: 0,
    };
    let ok = unsafe {
        GetThreadInformation(
            GetCurrentThread(),
            ThreadPowerThrottling,
            (&raw mut state).cast(),
            size_of_val(&state) as u32,
        )
    };
    (ok != 0).then_some(state)
}
fn set_speed(state: &THREAD_POWER_THROTTLING_STATE) -> bool {
    unsafe {
        SetThreadInformation(
            GetCurrentThread(),
            ThreadPowerThrottling,
            (state as *const THREAD_POWER_THROTTLING_STATE).cast(),
            size_of_val(state) as u32,
        ) != 0
    }
}
pub(super) fn playback_speed() -> Option<THREAD_POWER_THROTTLING_STATE> {
    let previous = speed()?;
    let flag = THREAD_POWER_THROTTLING_EXECUTION_SPEED;
    if previous.ControlMask & flag != 0 {
        return None;
    }
    let mut next = previous;
    next.ControlMask |= flag;
    next.StateMask &= !flag;
    set_speed(&next).then_some(previous)
}
pub(super) fn restore_speed(previous: &THREAD_POWER_THROTTLING_STATE) {
    let flag = THREAD_POWER_THROTTLING_EXECUTION_SPEED;
    if speed().is_some_and(|v| {
        v.ControlMask == previous.ControlMask | flag && v.StateMask == previous.StateMask & !flag
    }) {
        set_speed(previous);
    }
}
#[cfg(test)]
#[test]
fn playback_speed_is_scoped() {
    let state = || speed().map(|s| (s.ControlMask, s.StateMask));
    let before = state();
    let active = super::PreviewThread::enter();
    println!("speed {before:?} -> {:?}", state());
    drop(active);
    assert_eq!(before, state());
}
