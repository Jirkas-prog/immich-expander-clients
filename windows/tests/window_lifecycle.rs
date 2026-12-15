//! Interactive regression test for the installed client's Windows notification-area lifecycle.
//! Set EXPANDER_INTERACTIVE_EXE to the installed executable. This test ends with its window open.
use std::{
    env, io,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    UI::WindowsAndMessaging::*,
};

#[derive(Debug)]
struct Window {
    hwnd: HWND,
    pid: u32,
    title: String,
    class: String,
    visible: bool,
}

unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> i32 {
    let list = &mut *(data as *mut Vec<Window>);
    let (mut title, mut class) = ([0u16; 256], [0u16; 128]);
    let n = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
    let m = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    list.push(Window {
        hwnd,
        pid,
        title: String::from_utf16_lossy(&title[..n as usize]),
        class: String::from_utf16_lossy(&class[..m as usize]),
        visible: IsWindowVisible(hwnd) != 0,
    });
    1
}
fn windows() -> Vec<Window> {
    let mut v = Vec::new();
    assert_ne!(
        unsafe { EnumWindows(Some(collect), &mut v as *mut _ as LPARAM) },
        0
    );
    v
}
fn until<T>(mut check: impl FnMut() -> Option<T>) -> Option<T> {
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(value) = check() {
            return Some(value);
        }
        if Instant::now() >= end {
            return None;
        }
        thread::sleep(Duration::from_millis(100));
    }
}
fn start(exe: &Path) -> io::Result<std::process::Child> {
    Command::new(exe).spawn()
}
fn pid_for(exe: &Path, pid: u32) -> bool {
    use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        ok != 0
            && exe
                .to_string_lossy()
                .eq_ignore_ascii_case(&String::from_utf16_lossy(&path[..len as usize]))
    }
}
fn owned(exe: &Path) -> Vec<Window> {
    windows()
        .into_iter()
        .filter(|w| pid_for(exe, w.pid))
        .collect()
}
fn visible_main(exe: &Path) -> Option<Window> {
    owned(exe)
        .into_iter()
        .find(|w| w.title == "Immich Expander" && w.visible && unsafe { IsIconic(w.hwnd) } == 0)
}
#[track_caller]
fn close_to_tray(win: &Window) {
    assert_ne!(unsafe { PostMessageW(win.hwnd, WM_CLOSE, 0, 0) }, 0);
    until(|| (unsafe { IsWindowVisible(win.hwnd) } == 0).then_some(()))
        .expect("Window did not close to tray");
}
#[test]
#[ignore = "uses the interactive desktop and the installed Immich Expander client"]
fn reopen_from_start_and_tray() {
    let exe =
        PathBuf::from(env::var_os("EXPANDER_INTERACTIVE_EXE").expect("EXPANDER_INTERACTIVE_EXE"));
    if visible_main(&exe).is_none() {
        start(&exe).unwrap();
    }
    let main = until(|| visible_main(&exe))
        .unwrap_or_else(|| panic!("Opening failed; client windows: {:?}", owned(&exe)));
    close_to_tray(&main);
    let mut launchers: Vec<_> = (0..6).map(|_| start(&exe).unwrap()).collect();
    for child in &mut launchers {
        until(|| child.try_wait().unwrap().map(|s| assert!(s.success())))
            .expect("A second GUI process stayed running");
    }
    assert_eq!(
        until(|| visible_main(&exe))
            .expect("Second launch failed to restore the window")
            .pid,
        main.pid
    );
    close_to_tray(&main);
    let tray = owned(&exe)
        .into_iter()
        .find(|w| w.pid == main.pid && w.class == "tray_icon_app")
        .expect("No tray window");
    // The pinned tray-icon Windows backend receives Explorer click notifications on this message.
    for event in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
        assert_ne!(
            unsafe { PostMessageW(tray.hwnd, 6002, 1, event as LPARAM) },
            0
        );
    }
    assert_eq!(
        until(|| visible_main(&exe))
            .expect("Tray click did not restore the window")
            .pid,
        main.pid
    );
    let mut owners: Vec<_> = owned(&exe).into_iter().map(|w| w.pid).collect();
    owners.sort_unstable();
    owners.dedup();
    assert_eq!(owners, [main.pid]);
    println!(
        "Start and tray both restored the same window, PID {}",
        main.pid
    );
}
