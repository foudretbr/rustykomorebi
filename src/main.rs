#![windows_subsystem = "windows"]

mod bar;
mod komorebi;
mod look;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, ReleaseMutex, ResetEvent, SetEvent,
    WaitForSingleObject,
};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::core::PCWSTR;

const MUTEX_NAME: &str = "Local\\rustykomorebi-instance";
const QUIT_EVENT_NAME: &str = "Local\\rustykomorebi-quit";

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn signal_existing_quit() {
    let w = wide_null(QUIT_EVENT_NAME);
    if let Ok(ev) = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(w.as_ptr())) } {
        unsafe {
            let _ = SetEvent(ev);
            let _ = CloseHandle(ev);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut theme_arg = None::<String>;
    let mut lang_arg = None::<String>;
    let mut uninstall = false;
    let mut quit = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--uninstall" => uninstall = true,
            "--quit" => quit = true,
            "--theme" if i + 1 < args.len() => {
                theme_arg = Some(args[i + 1].clone());
                i += 1;
            }
            "--lang" if i + 1 < args.len() => {
                lang_arg = Some(args[i + 1].clone());
                i += 1;
            }
            _ => {} // Quietly ignore unknown flags per rustyfiles add-on contract.
        }
        i += 1;
    }

    if uninstall || quit {
        signal_existing_quit();
        return;
    }

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    // Single instance: acquire mutex ownership, signaling any running instance and waiting for it to finish
    // unsubscribing its Komorebi pipe and release the mutex BEFORE we create/reset the quit event.
    let mname = wide_null(MUTEX_NAME);
    let mutex: HANDLE = match unsafe { CreateMutexW(None, false, PCWSTR(mname.as_ptr())) } {
        Ok(h) => h,
        Err(_) => return,
    };
    let acquired = unsafe { WaitForSingleObject(mutex, 0) };
    if acquired == WAIT_TIMEOUT {
        signal_existing_quit();
        let waited = unsafe { WaitForSingleObject(mutex, 5000) };
        if waited != WAIT_OBJECT_0 && waited != WAIT_ABANDONED {
            unsafe {
                let _ = CloseHandle(mutex);
            }
            return;
        }
    }

    let qname = wide_null(QUIT_EVENT_NAME);
    let quit_ev = unsafe { CreateEventW(None, true, false, PCWSTR(qname.as_ptr())) }.ok();
    if let Some(ev) = quit_ev {
        unsafe {
            let _ = ResetEvent(ev);
        }
    }

    let look_path = look::find_look_path();
    let initial_look = look::Look::load(look_path.as_deref(), theme_arg.as_deref(), lang_arg.as_deref());
    bar::set_initial_look(initial_look);

    let stop = Arc::new(AtomicBool::new(false));
    let pipe_name = komorebi::pipe_name_for_pid();

    // Watch the quit event so `--uninstall` / `--quit` closes the running instance immediately.
    if let Some(ev) = quit_ev {
        let raw_ev = ev.0 as isize;
        let stop_q = stop.clone();
        std::thread::spawn(move || {
            let h = HANDLE(raw_ev as *mut _);
            if unsafe { WaitForSingleObject(h, INFINITE) } == WAIT_OBJECT_0 {
                stop_q.store(true, Ordering::SeqCst);
                bar::request_quit();
            }
        });
    }

    // Watch `look.json` for live theme/accent/font/material updates while running.
    if let Some(lp) = look_path {
        let stop_l = stop.clone();
        std::thread::spawn(move || {
            let mut last_mod: Option<SystemTime> = std::fs::metadata(&lp).and_then(|m| m.modified()).ok();
            while !stop_l.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_secs(1));
                let cur = std::fs::metadata(&lp).and_then(|m| m.modified()).ok();
                if cur != last_mod {
                    last_mod = cur;
                    if let Ok(text) = std::fs::read_to_string(&lp)
                        && let Some(next) = look::Look::from_json(&text)
                    {
                        bar::push_look(next);
                    }
                }
            }
        });
    }

    // Start single shared event-driven Komorebi subscriber.
    komorebi::spawn_subscriber(pipe_name.clone(), stop.clone(), |monitors| {
        bar::push_monitors(monitors);
    });

    bar::run_message_loop();

    // Clean shutdown: stop threads and unsubscribe our Komorebi named pipe.
    stop.store(true, Ordering::SeqCst);
    komorebi::wake_and_unsubscribe(&pipe_name);
    if let Some(ev) = quit_ev {
        unsafe {
            let _ = SetEvent(ev);
            let _ = CloseHandle(ev);
        }
    }
    unsafe {
        let _ = ReleaseMutex(mutex);
        let _ = CloseHandle(mutex);
    }
}
