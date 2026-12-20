//! Native Windows system tray icon (`--tray`) using Win32 Shell_NotifyIconW.
//! Menu:
//! - 啟動 (start/resume background collector thread)
//! - 停止 (pause background collector thread)
//! - 作者介紹 (open AUTHOR_URL in default browser)
//! - 結束 (cleanly remove tray icon and exit)

pub const AUTHOR_URL: &str = "https://morrislu-ai.tigerai.workers.dev/";

#[cfg(windows)]
pub fn run_tray(
    cfg: crate::Config,
    run_fn: fn(&crate::Config, &mut crate::sender::RateLimiter, bool) -> Result<std::path::PathBuf, String>,
    ui_url: Option<String>,
) -> std::process::ExitCode {
    use std::process::ExitCode;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::{
        ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
        NIM_MODIFY, NOTIFYICONDATAW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
        DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
        LoadIconW, PostQuitMessage, RegisterClassW, SetForegroundWindow, TrackPopupMenu,
        TranslateMessage, HICON, IDI_APPLICATION, LR_DEFAULTCOLOR, MF_GRAYED, MF_SEPARATOR,
        MF_STRING, MSG, SW_SHOWNORMAL, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, WM_APP,
        WM_COMMAND, WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    const LOGO_PNG: &[u8] = include_bytes!("../assets/tigerai-64.png");

    fn load_logo_icon() -> HICON {
        unsafe {
            CreateIconFromResourceEx(LOGO_PNG, true, 0x0003_0000, 0, 0, LR_DEFAULTCOLOR)
                .or_else(|_| LoadIconW(None, IDI_APPLICATION))
                .unwrap_or_default()
        }
    }

    const WM_TRAYICON: u32 = WM_APP + 1;
    const ID_TRAY_ICON: u32 = 1;
    const ID_START: usize = 1001;
    const ID_STOP: usize = 1002;
    const ID_AUTHOR: usize = 1003;
    const ID_EXIT: usize = 1004;
    const ID_OPEN_UI: usize = 1005;
    const ID_SEND_PAUSE: usize = 1006;

    struct TrayState {
        running: Arc<AtomicBool>,
        send_paused: Arc<AtomicBool>,
        quit: Arc<AtomicBool>,
        hicon_raw: isize,
        ui_url: Option<String>,
    }

    fn set_tip(
        hwnd: HWND,
        hicon: HICON,
        tip: &str,
        msg: windows::Win32::UI::Shell::NOTIFY_ICON_MESSAGE,
    ) {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: ID_TRAY_ICON,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAYICON,
            hIcon: hicon,
            ..Default::default()
        };
        let utf16: Vec<u16> = tip.encode_utf16().take(nid.szTip.len() - 1).collect();
        for (i, ch) in utf16.iter().enumerate() {
            nid.szTip[i] = *ch;
        }
        unsafe {
            let _ = Shell_NotifyIconW(msg, &nid);
        }
    }

    fn open_url(url: &str) {
        let wide_url: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let _ = ShellExecuteW(
                HWND::default(),
                w!("open"),
                PCWSTR(wide_url.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
    }

    static TRAY_STATE: std::sync::Mutex<Option<TrayState>> = std::sync::Mutex::new(None);

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_TRAYICON => {
                let event = (lparam.0 & 0xffff) as u32;
                if event == WM_RBUTTONUP || event == WM_LBUTTONUP {
                    let (is_running, is_send_paused) = TRAY_STATE
                        .lock()
                        .ok()
                        .and_then(|g| {
                            g.as_ref().map(|s| {
                                (
                                    s.running.load(Ordering::SeqCst),
                                    s.send_paused.load(Ordering::SeqCst),
                                )
                            })
                        })
                        .unwrap_or((false, false));
                    if let Ok(menu) = CreatePopupMenu() {
                        let start_flags = if is_running {
                            MF_STRING | MF_GRAYED
                        } else {
                            MF_STRING
                        };
                        let stop_flags = if is_running {
                            MF_STRING
                        } else {
                            MF_STRING | MF_GRAYED
                        };
                        let _ = AppendMenuW(menu, MF_STRING, ID_OPEN_UI, w!("打開 SNS 專區"));
                        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                        let _ = AppendMenuW(menu, start_flags, ID_START, w!("啟動"));
                        let _ = AppendMenuW(menu, stop_flags, ID_STOP, w!("停止"));
                        let pause_label = if is_send_paused {
                            w!("恢復代發")
                        } else {
                            w!("暫停代發")
                        };
                        let _ = AppendMenuW(menu, MF_STRING, ID_SEND_PAUSE, pause_label);
                        let _ = AppendMenuW(menu, MF_STRING, ID_AUTHOR, w!("作者介紹"));
                        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                        let _ = AppendMenuW(menu, MF_STRING, ID_EXIT, w!("結束"));
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        let _ = SetForegroundWindow(hwnd);
                        let _ = TrackPopupMenu(
                            menu,
                            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
                            pt.x,
                            pt.y,
                            0,
                            hwnd,
                            None,
                        );
                        let _ = DestroyMenu(menu);
                    }
                }
                LRESULT(0)
            }
            WM_COMMAND => {
                let id = wparam.0 & 0xffff;
                match id {
                    ID_START => {
                        if let Ok(g) = TRAY_STATE.lock() {
                            if let Some(s) = g.as_ref() {
                                s.running.store(true, Ordering::SeqCst);
                                set_tip(
                                    hwnd,
                                    HICON(s.hicon_raw as *mut core::ffi::c_void),
                                    "Muse.AI SNS Daemon（執行中）",
                                    NIM_MODIFY,
                                );
                            }
                        }
                    }
                    ID_STOP => {
                        if let Ok(g) = TRAY_STATE.lock() {
                            if let Some(s) = g.as_ref() {
                                s.running.store(false, Ordering::SeqCst);
                                set_tip(
                                    hwnd,
                                    HICON(s.hicon_raw as *mut core::ffi::c_void),
                                    "Muse.AI SNS Daemon（已停止）",
                                    NIM_MODIFY,
                                );
                            }
                        }
                    }
                    ID_OPEN_UI => {
                        if let Ok(g) = TRAY_STATE.lock() {
                            if let Some(url) = g.as_ref().and_then(|s| s.ui_url.as_deref()) {
                                open_url(url);
                            }
                        }
                    }
                    ID_SEND_PAUSE => {
                        if let Ok(g) = TRAY_STATE.lock() {
                            if let Some(s) = g.as_ref() {
                                let next = !s.send_paused.load(Ordering::SeqCst);
                                s.send_paused.store(next, Ordering::SeqCst);
                                let tip = if next {
                                    "Muse.AI SNS Daemon（已暫停代發）"
                                } else {
                                    "Muse.AI SNS Daemon（執行中）"
                                };
                                set_tip(
                                    hwnd,
                                    HICON(s.hicon_raw as *mut core::ffi::c_void),
                                    tip,
                                    NIM_MODIFY,
                                );
                            }
                        }
                    }
                    ID_AUTHOR => {
                        open_url(AUTHOR_URL);
                    }
                    ID_EXIT => {
                        if let Ok(g) = TRAY_STATE.lock() {
                            if let Some(s) = g.as_ref() {
                                s.quit.store(true, Ordering::SeqCst);
                                s.running.store(false, Ordering::SeqCst);
                            }
                        }
                        let _ = DestroyWindow(hwnd);
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                let nid = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: hwnd,
                    uID: ID_TRAY_ICON,
                    ..Default::default()
                };
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                if let Ok(g) = TRAY_STATE.lock() {
                    if let Some(s) = g.as_ref() {
                        let h = HICON(s.hicon_raw as *mut core::ffi::c_void);
                        if !h.is_invalid() {
                            let _ = DestroyIcon(h);
                        }
                    }
                }
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    let running = Arc::new(AtomicBool::new(true));
    let send_paused = Arc::new(AtomicBool::new(false));
    let quit = Arc::new(AtomicBool::new(false));
    let worker_running = Arc::clone(&running);
    let worker_send_paused = Arc::clone(&send_paused);
    let worker_quit = Arc::clone(&quit);
    let interval = cfg.read_interval_secs.max(10);

    let worker = std::thread::spawn(move || {
        let mut backoff = 30u64;
        let mut limiter = crate::sender::RateLimiter::default();
        while !worker_quit.load(Ordering::SeqCst) {
            if worker_running.load(Ordering::SeqCst) {
                let paused = worker_send_paused.load(Ordering::SeqCst);
                match run_fn(&cfg, &mut limiter, paused) {
                    Ok(_) => backoff = 30,
                    Err(e) => {
                        eprintln!("警告: 本輪失敗（{e}），{backoff} 秒後重試");
                        sleep_interruptible(&worker_quit, &worker_running, backoff);
                        backoff = (backoff * 2).min(300);
                        continue;
                    }
                }
                sleep_interruptible(&worker_quit, &worker_running, interval);
            } else {
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    });

    fn sleep_interruptible(quit: &AtomicBool, running: &AtomicBool, secs: u64) {
        let ticks = secs * 2;
        for _ in 0..ticks {
            if quit.load(Ordering::SeqCst) || !running.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    let hicon = load_logo_icon();

    if let Ok(mut g) = TRAY_STATE.lock() {
        *g = Some(TrayState {
            running,
            send_paused,
            quit,
            hicon_raw: hicon.0 as isize,
            ui_url,
        });
    }
    unsafe {
        let hinstance = GetModuleHandleW(None).unwrap_or_default();
        let class_name = w!("MuseAISnsTrayWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            hIcon: hicon,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
        let hwnd = match CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class_name,
            w!("Muse.AI SNS Daemon"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            hinstance,
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("無法建立工作列視窗: {e}");
                return ExitCode::FAILURE;
            }
        };

        set_tip(hwnd, hicon, "Muse.AI SNS Daemon（執行中）", NIM_ADD);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    if let Ok(mut g) = TRAY_STATE.lock() {
        *g = None;
    }

    let _ = worker.join();
    ExitCode::SUCCESS
}

#[cfg(not(windows))]
pub fn run_tray(
    _cfg: crate::Config,
    _run_fn: fn(&crate::Config, &mut crate::sender::RateLimiter, bool) -> Result<std::path::PathBuf, String>,
    _ui_url: Option<String>,
) -> std::process::ExitCode {
    eprintln!("--tray 僅支援 Windows");
    std::process::ExitCode::FAILURE
}
