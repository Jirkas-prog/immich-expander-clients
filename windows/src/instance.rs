use std::{io, ptr};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0},
    System::Threading::*,
};
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
struct Owned(HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
pub struct InstanceGuard {
    _session_mutex: Owned,
    _machine_mutex: Owned,
}
pub struct Instance {
    events: Vec<Owned>,
}
#[derive(Clone, Copy, Debug)]
pub enum Signal {
    Open,
    Trial,
    End,
    Quit,
}
impl Instance {
    pub fn new(request: Option<Signal>) -> io::Result<Option<(InstanceGuard, Self)>> {
        let mut events = vec![];
        for name in [
            "VideoTunnelShowWindow",
            "VideoTunnelTestStart",
            "VideoTunnelTestStop",
            "ImmichExpanderDesktopExit",
        ] {
            let handle = unsafe {
                CreateEventW(
                    ptr::null(),
                    0,
                    0,
                    wide(&format!(r"Local\{}", name)).as_ptr(),
                )
            };
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            events.push(Owned(handle));
        }
        let handle =
            unsafe { CreateMutexW(ptr::null(), 0, wide(r"Local\VideoTunnelTray").as_ptr()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let existing = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let mutex = Owned(handle);
        if existing || matches!(request, Some(Signal::Quit | Signal::End)) {
            if existing {
                if let Some(action) = request {
                    unsafe {
                        SetEvent(events[action as usize].0);
                    }
                }
            }
            return Ok(None);
        }
        // Keep the legacy session name for in-place upgrades; reserve the encoder once per PC.
        let machine = unsafe {
            CreateMutexW(
                ptr::null(),
                0,
                wide(r"Global\ImmichExpanderDesktopOwner").as_ptr(),
            )
        };
        if machine.is_null() {
            return Err(io::Error::last_os_error());
        }
        let other_session = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let machine_mutex = Owned(machine);
        if other_session {
            return Err(io::Error::other(
                "Immich Expander is already running in another Windows session.",
            ));
        }
        if matches!(request, Some(Signal::Trial)) {
            unsafe {
                SetEvent(events[1].0);
            }
        }
        Ok(Some((
            InstanceGuard {
                _session_mutex: mutex,
                _machine_mutex: machine_mutex,
            },
            Self { events },
        )))
    }
    pub fn poll(&self) -> Option<Signal> {
        [Signal::Open, Signal::Trial, Signal::End, Signal::Quit]
            .into_iter()
            .find(|action| unsafe {
                WaitForSingleObject(self.events[*action as usize].0, 0) == WAIT_OBJECT_0
            })
    }
}
// Handles stay owned by this object and travel together to the IPC listener.
unsafe impl Send for Instance {}
