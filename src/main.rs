#![windows_subsystem = "windows"]

mod engine;

use engine::{
    chromium_extra_backspaces, convert_string_language_smart, extract_embedded_data_to_dir,
    reconcile_replacement_queue, us_to_thai_char, vk_to_us_char_for_lang, CorrectionMode,
    DeferredKey, Language, NotificationBanner, NotificationKind, PendingOsReplacement,
    RightLangEngine, APP_AUTHOR, APP_BRAND_NAME, APP_VERSION,
};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use winapi::shared::minwindef::{DWORD, HKL, LPARAM, LRESULT, UINT, WPARAM};
use winapi::shared::windef::{HDC, HFONT, HGDIOBJ, HICON, HWND, POINT, RECT};
use winapi::um::libloaderapi::GetModuleHandleW;
use winapi::um::shellapi::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use winapi::um::wingdi::{
    CreateFontW, CreateSolidBrush, DeleteObject, SelectObject, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, DEFAULT_CHARSET, FW_BOLD, FW_NORMAL, OUT_DEFAULT_PRECIS, RGB, TRANSPARENT,
};
use winapi::um::winuser::*;

#[link(name = "shell32")]
extern "system" {
    fn SHChangeNotify(
        wEventId: i32,
        uFlags: u32,
        dwItem1: *const winapi::ctypes::c_void,
        dwItem2: *const winapi::ctypes::c_void,
    );
}

const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
const SHCNF_IDLIST: u32 = 0x0000;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const WM_TRAYICON: u32 = WM_APP + 42;
const WM_ENGINE_NOTIFY: u32 = WM_APP + 43;
const TIMER_TOAST_FADE: usize = 102;
const TIMER_TRAY_RETRY: usize = 103;
const TRAY_ICON_UID: u32 = 9901;

const ICON_16_BGRA: &[u8] = include_bytes!("../assets/icon_16.bgra");
const ICON_24_BGRA: &[u8] = include_bytes!("../assets/icon_24.bgra");
const ICON_32_BGRA: &[u8] = include_bytes!("../assets/icon_32.bgra");
const ICON_48_BGRA: &[u8] = include_bytes!("../assets/icon_48.bgra");
const ICON_64_BGRA: &[u8] = include_bytes!("../assets/icon_64.bgra");
const EMBEDDED_ICO: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/keyswitch.ico"));

static WM_TASKBARCREATED: AtomicU32 = AtomicU32::new(0);
static IS_INJECTING: AtomicBool = AtomicBool::new(false);
static DEFER_ACTIVE: AtomicBool = AtomicBool::new(false);
static DEFER_ABORTED: AtomicBool = AtomicBool::new(false);
static SMART_CAPS_ENABLED: AtomicBool = AtomicBool::new(true);
static ACTIVE_BUF_SC: AtomicU8 = AtomicU8::new(0);
static ACTIVE_SEL_SC: AtomicU8 = AtomicU8::new(0);
static MAIN_HWND_ATOM: AtomicUsize = AtomicUsize::new(0);
static TOAST_HWND_ATOM: AtomicUsize = AtomicUsize::new(0);
static LAST_CAPS_RELEASE_MS: AtomicU64 = AtomicU64::new(0);
static BOOT_INSTANT: OnceLock<Instant> = OnceLock::new();
static HOOK_TX: OnceLock<Sender<HookEvent>> = OnceLock::new();
static GLOBAL_APP_STATE: OnceLock<Arc<Mutex<AppUiState>>> = OnceLock::new();
static DEFERRED_KEYS: Mutex<Vec<(DeferredKey, usize)>> = Mutex::new(Vec::new());

struct InjectionGuard;

impl Drop for InjectionGuard {
    fn drop(&mut self) {
        DEFER_ACTIVE.store(false, Ordering::SeqCst);
        IS_INJECTING.store(false, Ordering::SeqCst);
    }
}

fn sync_engine_atomics(eng: &RightLangEngine) {
    let b = match eng.switch_buffer_shortcut.as_str() {
        "Ctrl + Backspace" => 1,
        "Pause" => 2,
        _ => 0,
    };
    let s = match eng.switch_select_shortcut.as_str() {
        "Scroll Lock" => 1,
        _ => 0,
    };
    ACTIVE_BUF_SC.store(b, Ordering::Relaxed);
    ACTIVE_SEL_SC.store(s, Ordering::Relaxed);
    SMART_CAPS_ENABLED.store(eng.smart_caps_lock, Ordering::Relaxed);
}

#[derive(Debug, Clone)]
enum HookEvent {
    PrintableKey { us_char: char, hwnd: usize },
    Boundary { ch: char, hwnd: usize },
    Backspace,
    ClearBuffer,
    CheckCapsOnSwitch { hwnd: usize },
    SwitchBufferShortcut { hwnd: usize },
    SwitchSelectedShortcut { hwnd: usize },
    ToggleMode,
}

struct AppUiState {
    engine: RightLangEngine,
    toast_undo_rect: RECT,
    toast_mute_rect: RECT,
}

const CMD_MODE_ONLINE: usize = 1001;
const CMD_MODE_OFFLINE: usize = 1002;
const CMD_MODE_DISABLED: usize = 1003;
const CMD_TOGGLE_AUTOSTART: usize = 1004;
const CMD_SHOW_STATUS: usize = 1005;
const CMD_TOGGLE_SMART_CAPS: usize = 1006;
const CMD_TOGGLE_UI_LANG: usize = 1007;
const CMD_EXIT: usize = 1008;
const CMD_TOGGLE_POPUP: usize = 1009;
const CMD_TOGGLE_LEARN: usize = 1010;

fn to_wstring(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn bottom_right_workarea_pos(win_w: i32, win_h: i32) -> (i32, i32) {
    unsafe {
        let mut rect: RECT = std::mem::zeroed();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut rect as *mut RECT as *mut _, 0) != 0 {
            let x = (rect.right - win_w - 10).max(0);
            let y = (rect.bottom - win_h - 10).max(0);
            return (x, y);
        }
    }
    (100, 100)
}

fn pt_in_rect(pt: (i32, i32), r: &RECT) -> bool {
    pt.0 >= r.left && pt.0 <= r.right && pt.1 >= r.top && pt.1 <= r.bottom
}

fn is_chromium_proc(proc_name: &str) -> bool {
    matches!(
        proc_name,
        "chrome" | "msedge" | "brave" | "opera" | "vivaldi"
    )
}

fn select_embedded_icon_bgra(target_size: usize) -> (usize, &'static [u8]) {
    if target_size <= 18 {
        (16, ICON_16_BGRA)
    } else if target_size <= 26 {
        (24, ICON_24_BGRA)
    } else if target_size <= 38 {
        (32, ICON_32_BGRA)
    } else if target_size <= 54 {
        (48, ICON_48_BGRA)
    } else {
        (64, ICON_64_BGRA)
    }
}

fn build_keyswitch_icon_dib(size: usize, mode: CorrectionMode) -> Vec<u8> {
    let (src_sz, raw) = select_embedded_icon_bgra(size);
    let row_mask_bytes = ((src_sz + 31) / 32) * 4;
    let image_size = (src_sz * src_sz * 4 + row_mask_bytes * src_sz) as u32;
    let mut dib = Vec::with_capacity(40 + image_size as usize);

    let width = src_sz as i32;
    let height = (src_sz * 2) as i32;
    dib.extend_from_slice(&40u32.to_le_bytes());
    dib.extend_from_slice(&width.to_le_bytes());
    dib.extend_from_slice(&height.to_le_bytes());
    dib.extend_from_slice(&1u16.to_le_bytes());
    dib.extend_from_slice(&32u16.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&image_size.to_le_bytes());
    dib.extend_from_slice(&0i32.to_le_bytes());
    dib.extend_from_slice(&0i32.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());

    let mut and_mask = vec![0u8; row_mask_bytes * src_sz];
    for y_inv in 0..src_sz {
        let src_y = src_sz - 1 - y_inv;
        for x in 0..src_sz {
            let i = (src_y * src_sz + x) * 4;
            let mut b = raw[i];
            let mut g = raw[i + 1];
            let mut r = raw[i + 2];
            let a = raw[i + 3];
            match mode {
                CorrectionMode::Online => {}
                CorrectionMode::Offline => {
                    if g > 170 && r < 170 {
                        r = 248;
                        g = 180;
                        b = 35;
                    }
                }
                CorrectionMode::Disabled => {
                    let gray = ((r as u32 * 30 + g as u32 * 59 + b as u32 * 11) / 100) as u8;
                    r = gray;
                    g = gray;
                    b = gray;
                }
            }
            dib.extend_from_slice(&[b, g, r, a]);
            if a < 16 {
                let byte_idx = y_inv * row_mask_bytes + (x / 8);
                let bit_idx = 7 - (x % 8);
                and_mask[byte_idx] |= 1 << bit_idx;
            }
        }
    }
    dib.extend_from_slice(&and_mask);
    dib
}

unsafe fn create_keyswitch_hicon(size: i32, mode: CorrectionMode) -> HICON {
    let (src_sz, _) = select_embedded_icon_bgra(size.max(16) as usize);
    let mut dib = build_keyswitch_icon_dib(src_sz, mode);
    CreateIconFromResourceEx(
        dib.as_mut_ptr(),
        dib.len() as u32,
        1,
        0x0003_0000,
        src_sz as i32,
        src_sz as i32,
        0,
    )
}

unsafe fn add_or_update_tray_icon(hwnd: HWND, mode: CorrectionMode, is_add: bool) -> bool {
    let icon_sz = GetSystemMetrics(SM_CXSMICON).max(16);
    let h_icon = create_keyswitch_hicon(icon_sz, mode);
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_UID;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAYICON;
    nid.hIcon = h_icon;

    let tip_str = format!("{}\0", APP_BRAND_NAME);
    let tip: Vec<u16> = tip_str.encode_utf16().collect();
    for (i, &ch) in tip.iter().take(nid.szTip.len() - 1).enumerate() {
        nid.szTip[i] = ch;
    }

    let ok = if is_add {
        Shell_NotifyIconW(NIM_DELETE, &mut nid);
        Shell_NotifyIconW(NIM_ADD, &mut nid) != 0
    } else {
        let m = Shell_NotifyIconW(NIM_MODIFY, &mut nid) != 0;
        if !m {
            Shell_NotifyIconW(NIM_ADD, &mut nid) != 0
        } else {
            true
        }
    };
    if !h_icon.is_null() {
        DestroyIcon(h_icon);
    }
    ok
}

unsafe fn remove_tray_icon(hwnd: HWND) {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_UID;
    Shell_NotifyIconW(NIM_DELETE, &mut nid);
}

#[derive(Clone, Copy)]
struct TrayMenuSnap {
    thai_ui: bool,
    mode: CorrectionMode,
    smart_caps_lock: bool,
    show_popup: bool,
    learn_new_word: bool,
    auto_start: bool,
}

unsafe fn show_native_tray_popup_menu(hwnd: HWND, snap: TrayMenuSnap) {
    let hmenu = CreatePopupMenu();
    if hmenu.is_null() {
        return;
    }
    let th = snap.thai_ui;
    let chk = |b: bool| MF_STRING | if b { MF_CHECKED } else { MF_UNCHECKED };

    AppendMenuW(
        hmenu,
        chk(snap.mode == CorrectionMode::Online),
        CMD_MODE_ONLINE,
        to_wstring(if th { "แก้ไขอัตโนมัติ (Online)" } else { "Auto Mode (Online)" }).as_ptr(),
    );
    AppendMenuW(
        hmenu,
        chk(snap.mode == CorrectionMode::Offline),
        CMD_MODE_OFFLINE,
        to_wstring(if th { "แก้ไขโดยผู้ใช้ (Offline)" } else { "Manual Mode (Offline)" }).as_ptr(),
    );
    AppendMenuW(
        hmenu,
        chk(snap.mode == CorrectionMode::Disabled),
        CMD_MODE_DISABLED,
        to_wstring(if th { "ไม่ใช้งาน" } else { "Disabled" }).as_ptr(),
    );

    AppendMenuW(hmenu, MF_SEPARATOR, 0, null_mut());

    AppendMenuW(
        hmenu,
        chk(snap.smart_caps_lock),
        CMD_TOGGLE_SMART_CAPS,
        to_wstring(if th {
            "Smart Caps Lock (ไทยไม่ติด Caps)"
        } else {
            "Smart Caps Lock (Auto-off in Thai)"
        })
        .as_ptr(),
    );
    AppendMenuW(
        hmenu,
        chk(snap.show_popup),
        CMD_TOGGLE_POPUP,
        to_wstring(if th { "แสดงแจ้งเตือนเมื่อสลับภาษา" } else { "Show Notifications" }).as_ptr(),
    );
    AppendMenuW(
        hmenu,
        chk(snap.learn_new_word),
        CMD_TOGGLE_LEARN,
        to_wstring(if th { "เรียนรู้คำใหม่อัตโนมัติ" } else { "Learn New Words" }).as_ptr(),
    );
    AppendMenuW(
        hmenu,
        chk(snap.auto_start),
        CMD_TOGGLE_AUTOSTART,
        to_wstring(if th { "เริ่มเมื่อเปิดเครื่อง" } else { "Auto Start" }).as_ptr(),
    );

    AppendMenuW(hmenu, MF_SEPARATOR, 0, null_mut());

    AppendMenuW(
        hmenu,
        MF_STRING,
        CMD_TOGGLE_UI_LANG,
        to_wstring(if th { "ภาษาเมนู: English" } else { "UI Language: ภาษาไทย" }).as_ptr(),
    );
    AppendMenuW(
        hmenu,
        MF_STRING,
        CMD_EXIT,
        to_wstring(if th { "จบการทำงาน" } else { "Exit" }).as_ptr(),
    );

    let mut pt: POINT = std::mem::zeroed();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        hmenu,
        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
        pt.x,
        pt.y,
        0,
        hwnd,
        null_mut(),
    );
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(hmenu);

    if cmd > 0 {
        PostMessageW(hwnd, WM_COMMAND, cmd as WPARAM, 0);
    }
}

unsafe fn create_ui_font(px_height: i32, bold: bool) -> HFONT {
    let face = to_wstring("Segoe UI");
    CreateFontW(
        -px_height,
        0,
        0,
        0,
        if bold { FW_BOLD } else { FW_NORMAL },
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        0,
        CLEARTYPE_QUALITY,
        0,
        face.as_ptr(),
    )
}

unsafe fn draw_border_rect(hdc: HDC, r: &RECT, fill_col: u32, border_col: u32) {
    let fb = CreateSolidBrush(fill_col);
    FillRect(hdc, r, fb);
    DeleteObject(fb as HGDIOBJ);
    let bb = CreateSolidBrush(border_col);
    FrameRect(hdc, r, bb);
    DeleteObject(bb as HGDIOBJ);
}

unsafe fn draw_text_left(hdc: HDC, x: i32, y: i32, w: i32, h: i32, text: &str, color: u32) {
    SetTextColor(hdc, color);
    let mut r = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    let ws = to_wstring(text);
    DrawTextW(
        hdc,
        ws.as_ptr(),
        (ws.len() as i32) - 1,
        &mut r,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
}

unsafe fn draw_text_center(hdc: HDC, r: &RECT, text: &str, color: u32) {
    SetTextColor(hdc, color);
    let mut rc = *r;
    let ws = to_wstring(text);
    DrawTextW(
        hdc,
        ws.as_ptr(),
        (ws.len() as i32) - 1,
        &mut rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
}

unsafe fn draw_keyswitch_badge(hdc: HDC, cx: i32, cy: i32, radius: i32, mode: CorrectionMode) {
    let dim = (radius * 2).max(16);
    let h_icon = create_keyswitch_hicon(dim, mode);
    if !h_icon.is_null() {
        DrawIconEx(
            hdc,
            cx - dim / 2,
            cy - dim / 2,
            h_icon,
            dim,
            dim,
            0,
            null_mut(),
            0x0003,
        );
        DestroyIcon(h_icon);
    }
}

unsafe fn show_toast_notification(toast_hwnd: HWND, opacity: f32) {
    if toast_hwnd.is_null() {
        return;
    }
    let (x, y) = bottom_right_workarea_pos(250, 90);
    SetLayeredWindowAttributes(toast_hwnd, 0, (opacity * 255.0) as u8, LWA_ALPHA);
    SetWindowPos(
        toast_hwnd,
        HWND_TOPMOST,
        x,
        y,
        250,
        90,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );
    InvalidateRect(toast_hwnd, null_mut(), 1);
    SetTimer(toast_hwnd, TIMER_TOAST_FADE, 80, None);
}

unsafe extern "system" fn toast_wnd_proc(
    hwnd: HWND,
    msg: UINT,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    match msg {
        WM_TIMER if w_param == TIMER_TOAST_FADE => {
            let (hide, new_alpha) = {
                let mut h_flag = true;
                let mut alpha_opt = None;
                if let Some(arc) = GLOBAL_APP_STATE.get() {
                    if let Ok(mut st) = arc.lock() {
                        if let Some(notif) = &mut st.engine.notification {
                            if notif.remaining_ms > 0.0 {
                                notif.remaining_ms -= 80.0;
                                h_flag = false;
                            } else {
                                notif.opacity -= 0.08;
                                if notif.opacity > 0.08 {
                                    alpha_opt = Some((notif.opacity * 255.0) as u8);
                                    h_flag = false;
                                }
                            }
                        }
                        if h_flag {
                            st.engine.notification = None;
                        }
                    }
                }
                (h_flag, alpha_opt)
            };
            if let Some(a) = new_alpha {
                SetLayeredWindowAttributes(hwnd, 0, a, LWA_ALPHA);
            }
            if hide {
                KillTimer(hwnd, TIMER_TOAST_FADE);
                ShowWindow(hwnd, SW_HIDE);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (l_param & 0xFFFF) as i16 as i32;
            let y = ((l_param >> 16) & 0xFFFF) as i16 as i32;
            let mut clicked_undo = false;
            if let Some(arc) = GLOBAL_APP_STATE.get() {
                if let Ok(mut st) = arc.lock() {
                    let is_status = st
                        .engine
                        .notification
                        .as_ref()
                        .map(|n| n.kind == NotificationKind::Status)
                        .unwrap_or(false);
                    if !is_status && pt_in_rect((x, y), &st.toast_undo_rect) {
                        clicked_undo = true;
                    } else if !is_status && pt_in_rect((x, y), &st.toast_mute_rect) {
                        st.engine.show_popup = false;
                        let _ = st.engine.save_config_only();
                    }
                }
            }
            if clicked_undo {
                if let Some(tx) = HOOK_TX.get() {
                    let fg = GetForegroundWindow() as usize;
                    let _ = tx.send(HookEvent::SwitchBufferShortcut { hwnd: fg });
                }
            }
            KillTimer(hwnd, TIMER_TOAST_FADE);
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let rc = RECT {
                left: 0,
                top: 0,
                right: 250,
                bottom: 90,
            };
            draw_border_rect(hdc, &rc, RGB(255, 255, 204), RGB(165, 155, 95));
            SetBkMode(hdc, TRANSPARENT as i32);

            let hf_bold = create_ui_font(14, true);
            let hf_reg = create_ui_font(15, false);
            let hf_sm = create_ui_font(12, false);
            let old = SelectObject(hdc, hf_bold as HGDIOBJ);

            let snapshot = GLOBAL_APP_STATE.get().and_then(|arc| {
                arc.lock().ok().and_then(|mut st| {
                    st.toast_undo_rect = RECT {
                        left: 14,
                        top: 60,
                        right: 116,
                        bottom: 82,
                    };
                    st.toast_mute_rect = RECT {
                        left: 124,
                        top: 60,
                        right: 238,
                        bottom: 82,
                    };
                    st.engine
                        .notification
                        .clone()
                        .map(|n| (st.engine.thai_ui, st.engine.mode, n))
                })
            });

            if let Some((th, mode, notif)) = snapshot {
                draw_keyswitch_badge(hdc, 20, 19, 10, mode);
                draw_text_left(hdc, 36, 8, 206, 22, notif.kind.title(th), RGB(14, 75, 90));
                SelectObject(hdc, hf_reg as HGDIOBJ);
                draw_text_left(hdc, 14, 32, 222, 24, &notif.message, RGB(15, 15, 15));

                SelectObject(hdc, hf_sm as HGDIOBJ);
                if notif.kind != NotificationKind::Status {
                    let undo_rc = RECT {
                        left: 14,
                        top: 60,
                        right: 116,
                        bottom: 82,
                    };
                    draw_border_rect(hdc, &undo_rc, RGB(246, 242, 180), RGB(175, 165, 110));
                    draw_text_center(
                        hdc,
                        &undo_rc,
                        if th { "ยกเลิก (Undo)" } else { "Undo" },
                        RGB(14, 90, 145),
                    );
                    let mute_rc = RECT {
                        left: 124,
                        top: 60,
                        right: 238,
                        bottom: 82,
                    };
                    draw_text_center(
                        hdc,
                        &mute_rc,
                        if th {
                            "ไม่ต้องแจ้งเตือนอีก"
                        } else {
                            "Don't show again"
                        },
                        RGB(110, 102, 70),
                    );
                } else {
                    let hint_rc = RECT {
                        left: 14,
                        top: 60,
                        right: 236,
                        bottom: 82,
                    };
                    draw_text_center(
                        hdc,
                        &hint_rc,
                        if th {
                            "คลิกขวาไอคอนที่ System Tray เพื่อตั้งค่า"
                        } else {
                            "Right-click Tray icon for settings"
                        },
                        RGB(110, 102, 70),
                    );
                }
            }

            SelectObject(hdc, old);
            DeleteObject(hf_bold as HGDIOBJ);
            DeleteObject(hf_reg as HGDIOBJ);
            DeleteObject(hf_sm as HGDIOBJ);
            EndPaint(hwnd, &ps);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w_param, l_param),
    }
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: UINT,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    match msg {
        WM_TRAYICON => {
            let ev = (l_param & 0xFFFF) as u32;
            if ev == WM_LBUTTONUP || ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
                let snap = GLOBAL_APP_STATE.get().and_then(|arc| {
                    arc.lock().ok().map(|st| TrayMenuSnap {
                        thai_ui: st.engine.thai_ui,
                        mode: st.engine.mode,
                        smart_caps_lock: st.engine.smart_caps_lock,
                        show_popup: st.engine.show_popup,
                        learn_new_word: st.engine.learn_new_word,
                        auto_start: st.engine.auto_start,
                    })
                });
                if let Some(s) = snap {
                    show_native_tray_popup_menu(hwnd, s);
                }
            }
            0
        }
        WM_COMMAND => {
            let cmd_id = w_param & 0xFFFF;
            match cmd_id {
                CMD_MODE_ONLINE | CMD_MODE_OFFLINE | CMD_MODE_DISABLED => {
                    let new_mode = match cmd_id {
                        CMD_MODE_ONLINE => CorrectionMode::Online,
                        CMD_MODE_OFFLINE => CorrectionMode::Offline,
                        _ => CorrectionMode::Disabled,
                    };
                    if let Some(arc) = GLOBAL_APP_STATE.get() {
                        if let Ok(mut st) = arc.lock() {
                            st.engine.mode = new_mode;
                            let _ = st.engine.save_config_only();
                        }
                    }
                    add_or_update_tray_icon(hwnd, new_mode, false);
                }
                CMD_TOGGLE_SMART_CAPS => {
                    if let Some(arc) = GLOBAL_APP_STATE.get() {
                        if let Ok(mut st) = arc.lock() {
                            st.engine.smart_caps_lock = !st.engine.smart_caps_lock;
                            sync_engine_atomics(&st.engine);
                            let _ = st.engine.save_config_only();
                        }
                    }
                }
                CMD_TOGGLE_POPUP => {
                    if let Some(arc) = GLOBAL_APP_STATE.get() {
                        if let Ok(mut st) = arc.lock() {
                            st.engine.show_popup = !st.engine.show_popup;
                            let _ = st.engine.save_config_only();
                        }
                    }
                }
                CMD_TOGGLE_LEARN => {
                    if let Some(arc) = GLOBAL_APP_STATE.get() {
                        if let Ok(mut st) = arc.lock() {
                            st.engine.learn_new_word = !st.engine.learn_new_word;
                            let _ = st.engine.save_config_only();
                        }
                    }
                }
                CMD_TOGGLE_AUTOSTART => {
                    let mut new_as = true;
                    if let Some(arc) = GLOBAL_APP_STATE.get() {
                        if let Ok(mut st) = arc.lock() {
                            st.engine.auto_start = !st.engine.auto_start;
                            new_as = st.engine.auto_start;
                        }
                    }
                    apply_windows_autostart_registry(new_as);
                }
                CMD_TOGGLE_UI_LANG => {
                    let mode_opt = GLOBAL_APP_STATE.get().and_then(|arc| {
                        arc.lock().ok().map(|mut st| {
                            st.engine.thai_ui = !st.engine.thai_ui;
                            let _ = st.engine.save_config_only();
                            st.engine.mode
                        })
                    });
                    if let Some(mode) = mode_opt {
                        add_or_update_tray_icon(hwnd, mode, false);
                    }
                }
                CMD_SHOW_STATUS => {
                    let snap = GLOBAL_APP_STATE.get().and_then(|arc| {
                        arc.lock().ok().map(|mut st| {
                            let mode_label = st.engine.mode.label(st.engine.thai_ui);
                            let msg_txt = if st.engine.thai_ui {
                                format!("กำลังทำงาน ({mode_label})")
                            } else {
                                format!("Running ({mode_label})")
                            };
                            st.engine.notification = Some(NotificationBanner {
                                kind: NotificationKind::Status,
                                message: msg_txt,
                                opacity: 0.94,
                                remaining_ms: 2200.0,
                            });
                            st.engine.mode
                        })
                    });
                    if let Some(mode) = snap {
                        add_or_update_tray_icon(hwnd, mode, false);
                        let t_hwnd = TOAST_HWND_ATOM.load(Ordering::Acquire);
                        if t_hwnd != 0 {
                            show_toast_notification(t_hwnd as HWND, 0.94);
                        }
                    }
                }
                CMD_EXIT => {
                    remove_tray_icon(hwnd);
                    PostQuitMessage(0);
                }
                _ => {}
            }
            0
        }
        WM_ENGINE_NOTIFY => {
            let snap = GLOBAL_APP_STATE.get().and_then(|arc| {
                arc.lock().ok().map(|st| {
                    (
                        st.engine.mode,
                        st.engine.notification.as_ref().map(|n| n.opacity),
                    )
                })
            });
            if let Some((mode, opacity_opt)) = snap {
                add_or_update_tray_icon(hwnd, mode, false);
                if let Some(op) = opacity_opt {
                    let t_hwnd = TOAST_HWND_ATOM.load(Ordering::Acquire);
                    if t_hwnd != 0 {
                        show_toast_notification(t_hwnd as HWND, op);
                    }
                }
            }
            0
        }
        WM_TIMER if w_param == TIMER_TRAY_RETRY => {
            let mode_opt = GLOBAL_APP_STATE
                .get()
                .and_then(|arc| arc.lock().ok().map(|st| st.engine.mode));
            if let Some(mode) = mode_opt {
                if add_or_update_tray_icon(hwnd, mode, true) {
                    KillTimer(hwnd, TIMER_TRAY_RETRY);
                }
            }
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_TRAY_RETRY);
            remove_tray_icon(hwnd);
            PostQuitMessage(0);
            0
        }
        _ => {
            let tbc = WM_TASKBARCREATED.load(Ordering::Relaxed);
            if tbc != 0 && msg == tbc {
                let mode_opt = GLOBAL_APP_STATE
                    .get()
                    .and_then(|arc| arc.lock().ok().map(|st| st.engine.mode));
                if let Some(mode) = mode_opt {
                    if !add_or_update_tray_icon(hwnd, mode, true) {
                        SetTimer(hwnd, TIMER_TRAY_RETRY, 1000, None);
                    }
                }
                return 0;
            }
            DefWindowProcW(hwnd, msg, w_param, l_param)
        }
    }
}

unsafe fn get_focused_hwnd(fg: HWND) -> HWND {
    let tid = if fg.is_null() {
        0
    } else {
        GetWindowThreadProcessId(fg, null_mut())
    };
    let mut gti: GUITHREADINFO = std::mem::zeroed();
    gti.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    if GetGUIThreadInfo(tid, &mut gti) != 0 && !gti.hwndFocus.is_null() {
        return gti.hwndFocus;
    }
    fg
}

unsafe fn query_foreground_process_name(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    let mut pid: DWORD = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == 0 {
        return String::new();
    }
    let h_proc = winapi::um::processthreadsapi::OpenProcess(
        winapi::um::winnt::PROCESS_QUERY_LIMITED_INFORMATION
            | winapi::um::winnt::PROCESS_VM_READ,
        0,
        pid,
    );
    if h_proc.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 260];
    let len = winapi::um::psapi::GetModuleBaseNameW(
        h_proc,
        null_mut(),
        buf.as_mut_ptr(),
        buf.len() as u32,
    );
    winapi::um::handleapi::CloseHandle(h_proc);
    if len > 0 {
        Path::new(&String::from_utf16_lossy(&buf[..len as usize]))
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    } else {
        String::new()
    }
}

unsafe fn detect_window_input_language(hwnd: HWND) -> Language {
    let focus = get_focused_hwnd(hwnd);
    let tid = if !focus.is_null() {
        GetWindowThreadProcessId(focus, null_mut())
    } else if !hwnd.is_null() {
        GetWindowThreadProcessId(hwnd, null_mut())
    } else {
        0
    };
    let hkl = GetKeyboardLayout(tid);
    let primary_lang = ((hkl as usize) & 0xFFFF) & 0x3FF;
    if primary_lang == 0x1E {
        Language::Thai
    } else {
        Language::English
    }
}

unsafe fn find_installed_hkl(target_lang: Language) -> LPARAM {
    let target_primary: usize = match target_lang {
        Language::Thai => 0x1E,
        Language::English => 0x09,
    };
    let mut list: [HKL; 16] = [null_mut(); 16];
    let count = GetKeyboardLayoutList(list.len() as i32, list.as_mut_ptr());
    if count > 0 {
        for &hkl in &list[..(count as usize).min(list.len())] {
            let primary = ((hkl as usize) & 0xFFFF) & 0x3FF;
            if primary == target_primary {
                return hkl as LPARAM;
            }
        }
    }
    match target_lang {
        Language::Thai => 0x041E_041E as LPARAM,
        Language::English => 0x0409_0409 as LPARAM,
    }
}

fn read_windows_lang_hotkey() -> u8 {
    static CACHED: OnceLock<u8> = OnceLock::new();
    *CACHED.get_or_init(|| {
        if let Ok(out) = std::process::Command::new("reg")
            .args(["query", r"HKCU\Keyboard Layout\Toggle", "/v", "Language Hotkey"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            let s = String::from_utf8_lossy(&out.stdout);
            for tok in s.split_whitespace().rev() {
                if let Ok(v) = tok.parse::<u8>() {
                    return v;
                }
            }
        }
        4
    })
}

unsafe fn release_caps_lock_if_on() {
    if !SMART_CAPS_ENABLED.load(Ordering::Relaxed) || (GetKeyState(VK_CAPITAL) & 1) == 0 {
        return;
    }
    let any_mod = (GetAsyncKeyState(VK_SHIFT) as u16 & 0x8000) != 0
        || (GetAsyncKeyState(VK_CONTROL) as u16 & 0x8000) != 0
        || (GetAsyncKeyState(VK_MENU) as u16 & 0x8000) != 0;
    if any_mod {
        return;
    }
    let now_ms = BOOT_INSTANT
        .get_or_init(Instant::now)
        .elapsed()
        .as_millis() as u64
        + 1;
    let prev_ms = LAST_CAPS_RELEASE_MS.load(Ordering::Acquire);
    if now_ms.saturating_sub(prev_ms) < 200 {
        return;
    }
    LAST_CAPS_RELEASE_MS.store(now_ms, Ordering::Release);
    let scan = MapVirtualKeyW(VK_CAPITAL as u32, 0) as u16;
    let mut inputs: [INPUT; 2] = std::mem::zeroed();
    inputs[0].type_ = INPUT_KEYBOARD;
    inputs[0].u.ki_mut().wVk = VK_CAPITAL as u16;
    inputs[0].u.ki_mut().wScan = scan;
    inputs[1].type_ = INPUT_KEYBOARD;
    inputs[1].u.ki_mut().wVk = VK_CAPITAL as u16;
    inputs[1].u.ki_mut().wScan = scan;
    inputs[1].u.ki_mut().dwFlags = KEYEVENTF_KEYUP;
    SendInput(2, inputs.as_mut_ptr(), std::mem::size_of::<INPUT>() as i32);
}

unsafe fn switch_windows_input_language(hwnd: HWND, target_lang: Language) {
    if detect_window_input_language(hwnd) == target_lang {
        if target_lang == Language::Thai {
            release_caps_lock_if_on();
        }
        return;
    }

    let target_hkl = find_installed_hkl(target_lang);
    let focus = get_focused_hwnd(hwnd);

    if !focus.is_null() {
        PostMessageW(focus, WM_INPUTLANGCHANGEREQUEST, 0, target_hkl);
    }
    if !hwnd.is_null() && hwnd != focus {
        PostMessageW(hwnd, WM_INPUTLANGCHANGEREQUEST, 0, target_hkl);
    }
    for _ in 0..10 {
        std::thread::sleep(std::time::Duration::from_millis(4));
        if detect_window_input_language(hwnd) == target_lang {
            if target_lang == Language::Thai {
                release_caps_lock_if_on();
            }
            return;
        }
    }

    let hotkey = read_windows_lang_hotkey();
    let seq: &[(i32, bool)] = match hotkey {
        4 => &[(VK_OEM_3, false), (VK_OEM_3, true)],
        1 => &[
            (VK_LMENU, false),
            (VK_LSHIFT, false),
            (VK_LSHIFT, true),
            (VK_LMENU, true),
        ],
        2 => &[
            (VK_LCONTROL, false),
            (VK_LSHIFT, false),
            (VK_LSHIFT, true),
            (VK_LCONTROL, true),
        ],
        _ => &[
            (VK_LWIN, false),
            (VK_SPACE, false),
            (VK_SPACE, true),
            (VK_LWIN, true),
        ],
    };
    let mut toggle_inputs: Vec<INPUT> = Vec::with_capacity(seq.len());
    for &(vk, up) in seq {
        let mut inp: INPUT = std::mem::zeroed();
        inp.type_ = INPUT_KEYBOARD;
        inp.u.ki_mut().wVk = vk as u16;
        if up {
            inp.u.ki_mut().dwFlags = KEYEVENTF_KEYUP;
        }
        toggle_inputs.push(inp);
    }
    SendInput(
        toggle_inputs.len() as u32,
        toggle_inputs.as_mut_ptr(),
        std::mem::size_of::<INPUT>() as i32,
    );
    for _ in 0..8 {
        std::thread::sleep(std::time::Duration::from_millis(4));
        if detect_window_input_language(hwnd) == target_lang {
            if target_lang == Language::Thai {
                release_caps_lock_if_on();
            }
            return;
        }
    }
}

unsafe fn send_vk_key(vk: u16, hold_ms: u64) {
    let scan = MapVirtualKeyW(vk as u32, 0) as u16;
    let mut down: INPUT = std::mem::zeroed();
    down.type_ = INPUT_KEYBOARD;
    down.u.ki_mut().wVk = vk;
    down.u.ki_mut().wScan = scan;
    SendInput(1, &mut down, std::mem::size_of::<INPUT>() as i32);
    if hold_ms > 0 {
        std::thread::sleep(std::time::Duration::from_millis(hold_ms));
    }
    let mut up: INPUT = std::mem::zeroed();
    up.type_ = INPUT_KEYBOARD;
    up.u.ki_mut().wVk = vk;
    up.u.ki_mut().wScan = scan;
    up.u.ki_mut().dwFlags = KEYEVENTF_KEYUP;
    SendInput(1, &mut up, std::mem::size_of::<INPUT>() as i32);
}

unsafe fn send_vk_backspaces_batched(count: usize) {
    if count == 0 {
        return;
    }
    let scan = MapVirtualKeyW(VK_BACK as u32, 0) as u16;
    let mut inputs: Vec<INPUT> = Vec::with_capacity(count * 2);
    for _ in 0..count {
        let mut down: INPUT = std::mem::zeroed();
        down.type_ = INPUT_KEYBOARD;
        down.u.ki_mut().wVk = VK_BACK as u16;
        down.u.ki_mut().wScan = scan;
        inputs.push(down);
        let mut up: INPUT = std::mem::zeroed();
        up.type_ = INPUT_KEYBOARD;
        up.u.ki_mut().wVk = VK_BACK as u16;
        up.u.ki_mut().wScan = scan;
        up.u.ki_mut().dwFlags = KEYEVENTF_KEYUP;
        inputs.push(up);
    }
    SendInput(
        inputs.len() as u32,
        inputs.as_mut_ptr(),
        std::mem::size_of::<INPUT>() as i32,
    );
}

unsafe fn send_unicode_text(text: &str) {
    if text.is_empty() {
        return;
    }
    let mut text_inputs: Vec<INPUT> = Vec::with_capacity(text.len() * 2);
    for u16_unit in text.encode_utf16() {
        let mut down: INPUT = std::mem::zeroed();
        down.type_ = INPUT_KEYBOARD;
        down.u.ki_mut().wScan = u16_unit;
        down.u.ki_mut().dwFlags = KEYEVENTF_UNICODE;
        text_inputs.push(down);

        let mut up: INPUT = std::mem::zeroed();
        up.type_ = INPUT_KEYBOARD;
        up.u.ki_mut().wScan = u16_unit;
        up.u.ki_mut().dwFlags = KEYEVENTF_UNICODE | KEYEVENTF_KEYUP;
        text_inputs.push(up);
    }
    SendInput(
        text_inputs.len() as u32,
        text_inputs.as_mut_ptr(),
        std::mem::size_of::<INPUT>() as i32,
    );
}

unsafe fn replay_deferred_items(
    items: &[(DeferredKey, usize)],
    target_lang: Language,
    expected_hwnd: usize,
    worker_state: &Arc<Mutex<AppUiState>>,
) -> bool {
    if items.is_empty() {
        return true;
    }
    let mut pending_text = String::with_capacity(items.len());
    let mut fed_count = 0usize;
    let mut all_same_window = true;

    for &(dk, ev_hwnd) in items {
        if ev_hwnd != expected_hwnd {
            all_same_window = false;
            break;
        }
        match dk {
            DeferredKey::Printable(ch) => {
                let mapped = if target_lang == Language::Thai {
                    us_to_thai_char(ch)
                } else {
                    ch
                };
                pending_text.push(mapped);
            }
            DeferredKey::Boundary(ch) => {
                if !pending_text.is_empty() {
                    send_unicode_text(&pending_text);
                    pending_text.clear();
                }
                let vk = match ch {
                    '\n' => VK_RETURN as u16,
                    '\t' => VK_TAB as u16,
                    _ => VK_SPACE as u16,
                };
                send_vk_key(vk, 1);
            }
            DeferredKey::Backspace => {
                if !pending_text.is_empty() {
                    send_unicode_text(&pending_text);
                    pending_text.clear();
                }
                send_vk_key(VK_BACK as u16, 1);
            }
        }
        fed_count += 1;
    }
    if !pending_text.is_empty() {
        send_unicode_text(&pending_text);
    }

    if fed_count > 0 {
        if let Ok(mut st) = worker_state.lock() {
            st.engine.active_language = target_lang;
            for &(dk, _) in &items[..fed_count] {
                match dk {
                    DeferredKey::Printable(ch) | DeferredKey::Boundary(ch) => {
                        let _ = st.engine.process_keystroke(ch);
                    }
                    DeferredKey::Backspace => {
                        st.engine.handle_backspace();
                    }
                }
            }
        }
    }
    all_same_window
}

unsafe fn drain_and_replay_aborted(worker_state: &Arc<Mutex<AppUiState>>) {
    let leftover = if let Ok(mut q) = DEFERRED_KEYS.lock() {
        let v = std::mem::take(&mut *q);
        IS_INJECTING.store(false, Ordering::SeqCst);
        DEFER_ACTIVE.store(false, Ordering::SeqCst);
        v
    } else {
        IS_INJECTING.store(false, Ordering::SeqCst);
        DEFER_ACTIVE.store(false, Ordering::SeqCst);
        Vec::new()
    };
    if !leftover.is_empty() {
        let curr_fg = GetForegroundWindow();
        let curr_lang = detect_window_input_language(curr_fg);
        replay_deferred_items(&leftover, curr_lang, curr_fg as usize, worker_state);
    }
}

unsafe fn execute_os_replacement(
    hwnd: HWND,
    rep: &PendingOsReplacement,
    rx: &mpsc::Receiver<HookEvent>,
    worker_state: &Arc<Mutex<AppUiState>>,
    expected_hwnd: usize,
    proc_name: &str,
    extra_backspaces: usize,
) -> Option<Language> {
    let chromium = is_chromium_proc(proc_name);
    DEFER_ABORTED.store(false, Ordering::SeqCst);
    if let Ok(mut q) = DEFERRED_KEYS.lock() {
        q.clear();
    }
    IS_INJECTING.store(true, Ordering::SeqCst);
    DEFER_ACTIVE.store(true, Ordering::SeqCst);
    let _guard = InjectionGuard;

    std::thread::sleep(std::time::Duration::from_millis(if chromium { 18 } else { 10 }));

    let mut leaked: Vec<DeferredKey> = Vec::new();
    let mut aborted = DEFER_ABORTED.load(Ordering::Acquire);
    while let Ok(ev) = rx.try_recv() {
        match ev {
            HookEvent::PrintableKey { us_char, hwnd: ev_h } => {
                if ev_h != expected_hwnd {
                    aborted = true;
                } else {
                    leaked.push(DeferredKey::Printable(us_char));
                }
            }
            HookEvent::Boundary { ch, hwnd: ev_h } => {
                if ev_h != expected_hwnd {
                    aborted = true;
                } else {
                    leaked.push(DeferredKey::Boundary(ch));
                }
            }
            HookEvent::Backspace => leaked.push(DeferredKey::Backspace),
            HookEvent::ClearBuffer
            | HookEvent::CheckCapsOnSwitch { .. }
            | HookEvent::SwitchBufferShortcut { .. }
            | HookEvent::SwitchSelectedShortcut { .. } => {
                aborted = true;
            }
            HookEvent::ToggleMode => {
                if let Ok(mut st) = worker_state.lock() {
                    st.engine.toggle_online_offline_mode();
                }
            }
        }
    }

    let plan = reconcile_replacement_queue(rep, &leaked);
    if aborted
        || plan.aborted
        || DEFER_ABORTED.load(Ordering::Acquire)
        || (GetForegroundWindow() as usize) != expected_hwnd
    {
        if let Ok(mut st) = worker_state.lock() {
            st.engine.reset_all_buffers();
        }
        drain_and_replay_aborted(worker_state);
        return None;
    }

    let mut mod_inputs: Vec<INPUT> = Vec::with_capacity(6);
    for vk_mod in [
        VK_LSHIFT,
        VK_RSHIFT,
        VK_SHIFT,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_CONTROL,
    ] {
        if (GetAsyncKeyState(vk_mod) as u16 & 0x8000) != 0 {
            let mut up: INPUT = std::mem::zeroed();
            up.type_ = INPUT_KEYBOARD;
            up.u.ki_mut().wVk = vk_mod as u16;
            up.u.ki_mut().wScan = MapVirtualKeyW(vk_mod as u32, 0) as u16;
            up.u.ki_mut().dwFlags = KEYEVENTF_KEYUP;
            mod_inputs.push(up);
        }
    }
    if !mod_inputs.is_empty() {
        SendInput(
            mod_inputs.len() as u32,
            mod_inputs.as_mut_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }

    let os_backspaces = plan.backspaces + extra_backspaces;
    if chromium {
        for i in 0..os_backspaces {
            send_vk_key(VK_BACK as u16, 1);
            if i + 1 < os_backspaces {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
        if os_backspaces > 0 {
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
    } else if os_backspaces > 0 {
        send_vk_backspaces_batched(os_backspaces);
        std::thread::sleep(std::time::Duration::from_millis(3));
    }

    switch_windows_input_language(hwnd, rep.target_lang);
    if chromium {
        std::thread::sleep(std::time::Duration::from_millis(6));
    }
    send_unicode_text(&plan.base_text);
    std::thread::sleep(std::time::Duration::from_millis(if chromium { 4 } else { 2 }));

    if !plan.replay_keys.is_empty() {
        let replay_pairs: Vec<(DeferredKey, usize)> = plan
            .replay_keys
            .iter()
            .map(|&k| (k, expected_hwnd))
            .collect();
        replay_deferred_items(&replay_pairs, rep.target_lang, expected_hwnd, worker_state);
    }

    for pass in 0..16 {
        if pass > 0 {
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        if DEFER_ABORTED.load(Ordering::Acquire) || (GetForegroundWindow() as usize) != expected_hwnd
        {
            drain_and_replay_aborted(worker_state);
            break;
        }
        let batch = if let Ok(mut q) = DEFERRED_KEYS.lock() {
            if q.is_empty() {
                IS_INJECTING.store(false, Ordering::SeqCst);
                DEFER_ACTIVE.store(false, Ordering::SeqCst);
                break;
            }
            let b = std::mem::take(&mut *q);
            if pass == 15 {
                IS_INJECTING.store(false, Ordering::SeqCst);
                DEFER_ACTIVE.store(false, Ordering::SeqCst);
            }
            b
        } else {
            break;
        };
        if !replay_deferred_items(&batch, rep.target_lang, expected_hwnd, worker_state) {
            break;
        }
    }

    Some(rep.target_lang)
}

unsafe fn set_clipboard_unicode_text(text: &str) -> bool {
    if OpenClipboard(null_mut()) == 0 {
        return false;
    }
    EmptyClipboard();
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = utf16.len() * 2;
    let h_mem = winapi::um::winbase::GlobalAlloc(0x0002, byte_len);
    if h_mem.is_null() {
        CloseClipboard();
        return false;
    }
    let ptr = winapi::um::winbase::GlobalLock(h_mem) as *mut u16;
    if !ptr.is_null() {
        std::ptr::copy_nonoverlapping(utf16.as_ptr(), ptr, utf16.len());
        winapi::um::winbase::GlobalUnlock(h_mem);
        SetClipboardData(CF_UNICODETEXT, h_mem);
        CloseClipboard();
        true
    } else {
        winapi::um::winbase::GlobalFree(h_mem);
        CloseClipboard();
        false
    }
}

unsafe fn read_clipboard_unicode_text() -> Option<String> {
    if OpenClipboard(null_mut()) == 0 {
        return None;
    }
    let mut out = None;
    let h_data = GetClipboardData(CF_UNICODETEXT);
    if !h_data.is_null() {
        let ptr = winapi::um::winbase::GlobalLock(h_data) as *const u16;
        if !ptr.is_null() {
            let mut len = 0usize;
            while *ptr.add(len) != 0 && len < 65536 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let orig = String::from_utf16_lossy(slice);
            winapi::um::winbase::GlobalUnlock(h_data);
            if !orig.is_empty() {
                out = Some(orig);
            }
        }
    }
    CloseClipboard();
    out
}

unsafe fn execute_switch_selected_text(hwnd: HWND, state_arc: &Arc<Mutex<AppUiState>>) {
    IS_INJECTING.store(true, Ordering::SeqCst);
    let _guard = InjectionGuard;

    let prev_clip = read_clipboard_unicode_text();
    let seq_before = GetClipboardSequenceNumber();

    let mut copy_inputs: [INPUT; 7] = std::mem::zeroed();
    let seq = [
        (VK_LSHIFT as u16, true),
        (VK_RSHIFT as u16, true),
        (VK_SHIFT as u16, true),
        (VK_CONTROL as u16, false),
        (0x43u16, false),
        (0x43u16, true),
        (VK_CONTROL as u16, true),
    ];
    for (i, &(vk, up)) in seq.iter().enumerate() {
        copy_inputs[i].type_ = INPUT_KEYBOARD;
        copy_inputs[i].u.ki_mut().wVk = vk;
        if up {
            copy_inputs[i].u.ki_mut().dwFlags = KEYEVENTF_KEYUP;
        }
    }
    SendInput(
        copy_inputs.len() as u32,
        copy_inputs.as_mut_ptr(),
        std::mem::size_of::<INPUT>() as i32,
    );

    let t0 = Instant::now();
    let mut copied_ok = false;
    while t0.elapsed().as_millis() < 450 {
        if GetClipboardSequenceNumber() != seq_before {
            copied_ok = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    if !copied_ok {
        return;
    }

    let smart_caps = SMART_CAPS_ENABLED.load(Ordering::Relaxed);
    let converted_opt = read_clipboard_unicode_text().map(|orig| {
        let conv = convert_string_language_smart(&orig, smart_caps);
        (orig, conv)
    });

    if let Some((orig, conv)) = converted_opt {
        if set_clipboard_unicode_text(&conv) {
            std::thread::sleep(std::time::Duration::from_millis(35));
            let mut paste_inputs: [INPUT; 4] = std::mem::zeroed();
            let pseq = [
                (VK_CONTROL as u16, false),
                (0x56u16, false),
                (0x56u16, true),
                (VK_CONTROL as u16, true),
            ];
            for (i, &(vk, up)) in pseq.iter().enumerate() {
                paste_inputs[i].type_ = INPUT_KEYBOARD;
                paste_inputs[i].u.ki_mut().wVk = vk;
                if up {
                    paste_inputs[i].u.ki_mut().dwFlags = KEYEVENTF_KEYUP;
                }
            }
            SendInput(
                paste_inputs.len() as u32,
                paste_inputs.as_mut_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );

            let target_lang = if conv.chars().any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c)) {
                Language::Thai
            } else {
                Language::English
            };
            switch_windows_input_language(hwnd, target_lang);

            if let Some(old_clip) = prev_clip {
                std::thread::sleep(std::time::Duration::from_millis(140));
                let _ = set_clipboard_unicode_text(&old_clip);
            }

            if let Ok(mut st) = state_arc.lock() {
                if st.engine.show_popup {
                    st.engine.notification = Some(NotificationBanner {
                        kind: NotificationKind::ManualCorrection,
                        message: format!("{} » {}", orig.trim(), conv.trim()),
                        opacity: 0.92,
                        remaining_ms: 2600.0,
                    });
                }
                st.engine.active_language = target_lang;
                st.engine.reset_all_buffers();
            }
            let m_hwnd = MAIN_HWND_ATOM.load(Ordering::Acquire);
            if m_hwnd != 0 {
                PostMessageW(m_hwnd as HWND, WM_ENGINE_NOTIFY, 0, 0);
            }
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(20));
}

unsafe fn dispatch_replacement(
    fg: HWND,
    rep: &PendingOsReplacement,
    rx: &mpsc::Receiver<HookEvent>,
    worker_state: &Arc<Mutex<AppUiState>>,
    hwnd: usize,
    proc_name: &str,
    is_first_word: bool,
    last_switch_at: &mut Option<(Instant, Language)>,
) {
    let extra_bs = chromium_extra_backspaces(proc_name, is_first_word, rep.backspaces);
    if let Some(target) =
        execute_os_replacement(fg, rep, rx, worker_state, hwnd, proc_name, extra_bs)
    {
        *last_switch_at = Some((Instant::now(), target));
        let m_hwnd = MAIN_HWND_ATOM.load(Ordering::Acquire);
        if m_hwnd != 0 {
            PostMessageW(m_hwnd as HWND, WM_ENGINE_NOTIFY, 0, 0);
        }
    }
}

fn start_keyboard_worker_and_hook(state_arc: Arc<Mutex<AppUiState>>) {
    let (tx, rx) = mpsc::channel::<HookEvent>();
    let _ = HOOK_TX.set(tx);

    let worker_state = Arc::clone(&state_arc);
    std::thread::spawn(move || unsafe {
        let mut last_fg: usize = 0;
        let mut last_proc_name = String::new();
        let mut last_switch_at: Option<(Instant, Language)> = None;
        let mut is_first_word_in_field = true;

        while let Ok(ev) = rx.recv() {
            match ev {
                HookEvent::PrintableKey { us_char, hwnd } => {
                    let fg = hwnd as HWND;
                    if hwnd != last_fg {
                        last_proc_name = query_foreground_process_name(fg);
                        is_first_word_in_field = true;
                    }
                    let os_lang = match last_switch_at {
                        Some((t, lang)) if hwnd == last_fg && t.elapsed().as_millis() < 60 => lang,
                        _ => detect_window_input_language(fg),
                    };
                    let (rep_opt, allow_smart_caps) = if let Ok(mut st) = worker_state.lock() {
                        if hwnd != last_fg {
                            st.engine.reset_all_buffers();
                            last_fg = hwnd;
                            st.engine.set_active_process(&last_proc_name);
                        }
                        if !st.engine.eng_filter.buffer.is_empty()
                            && st.engine.active_language != os_lang
                        {
                            st.engine.clear_current_word();
                        }
                        st.engine.active_language = os_lang;
                        let allow_caps = st.engine.effective_mode() != CorrectionMode::Disabled;
                        (st.engine.process_keystroke(us_char), allow_caps)
                    } else {
                        (None, false)
                    };
                    if allow_smart_caps
                        && os_lang == Language::Thai
                        && SMART_CAPS_ENABLED.load(Ordering::Relaxed)
                        && (GetKeyState(VK_CAPITAL) & 1) != 0
                    {
                        release_caps_lock_if_on();
                    }
                    if let Some(rep) = rep_opt {
                        dispatch_replacement(
                            fg,
                            &rep,
                            &rx,
                            &worker_state,
                            hwnd,
                            &last_proc_name,
                            is_first_word_in_field,
                            &mut last_switch_at,
                        );
                    }
                }
                HookEvent::Boundary { ch, hwnd } => {
                    let fg = hwnd as HWND;
                    last_switch_at = None;
                    if hwnd != last_fg {
                        is_first_word_in_field = true;
                    }
                    let rep_opt = if let Ok(mut st) = worker_state.lock() {
                        if hwnd != last_fg {
                            st.engine.reset_all_buffers();
                            last_fg = hwnd;
                            last_proc_name = query_foreground_process_name(fg);
                            st.engine.set_active_process(&last_proc_name);
                            None
                        } else {
                            st.engine.process_keystroke(ch)
                        }
                    } else {
                        None
                    };
                    if let Some(rep) = rep_opt {
                        dispatch_replacement(
                            fg,
                            &rep,
                            &rx,
                            &worker_state,
                            hwnd,
                            &last_proc_name,
                            is_first_word_in_field,
                            &mut last_switch_at,
                        );
                    }
                    is_first_word_in_field = ch == '\n';
                }
                HookEvent::Backspace => {
                    if let Ok(mut st) = worker_state.lock() {
                        st.engine.handle_backspace();
                        if st.engine.eng_filter.buffer.is_empty()
                            && st.engine.last_space_eng.is_empty()
                        {
                            is_first_word_in_field = true;
                        }
                    }
                }
                HookEvent::ClearBuffer => {
                    last_switch_at = None;
                    is_first_word_in_field = true;
                    if let Ok(mut st) = worker_state.lock() {
                        st.engine.reset_all_buffers();
                    }
                }
                HookEvent::CheckCapsOnSwitch { hwnd } => {
                    last_switch_at = None;
                    is_first_word_in_field = true;
                    let allow_caps = if let Ok(mut st) = worker_state.lock() {
                        if hwnd != last_fg {
                            last_fg = hwnd;
                            last_proc_name = query_foreground_process_name(hwnd as HWND);
                            st.engine.set_active_process(&last_proc_name);
                        }
                        st.engine.reset_all_buffers();
                        st.engine.effective_mode() != CorrectionMode::Disabled
                    } else {
                        false
                    };
                    if allow_caps
                        && SMART_CAPS_ENABLED.load(Ordering::Relaxed)
                        && (GetKeyState(VK_CAPITAL) & 1) != 0
                    {
                        for _ in 0..4 {
                            std::thread::sleep(std::time::Duration::from_millis(20));
                            if detect_window_input_language(hwnd as HWND) == Language::Thai {
                                release_caps_lock_if_on();
                                break;
                            }
                        }
                    }
                }
                HookEvent::SwitchBufferShortcut { hwnd } => {
                    let fg = hwnd as HWND;
                    if hwnd != last_fg {
                        is_first_word_in_field = true;
                    }
                    let rep_opt = if let Ok(mut st) = worker_state.lock() {
                        if hwnd != last_fg {
                            st.engine.reset_all_buffers();
                            last_fg = hwnd;
                            last_proc_name = query_foreground_process_name(fg);
                            st.engine.set_active_process(&last_proc_name);
                            None
                        } else {
                            st.engine.trigger_shift_backspace()
                        }
                    } else {
                        None
                    };
                    if let Some(rep) = rep_opt {
                        dispatch_replacement(
                            fg,
                            &rep,
                            &rx,
                            &worker_state,
                            hwnd,
                            &last_proc_name,
                            is_first_word_in_field,
                            &mut last_switch_at,
                        );
                    }
                }
                HookEvent::SwitchSelectedShortcut { hwnd } => {
                    execute_switch_selected_text(hwnd as HWND, &worker_state);
                }
                HookEvent::ToggleMode => {
                    if let Ok(mut st) = worker_state.lock() {
                        st.engine.toggle_online_offline_mode();
                        let _ = st.engine.save_config_only();
                    }
                    let m_hwnd = MAIN_HWND_ATOM.load(Ordering::Acquire);
                    if m_hwnd != 0 {
                        PostMessageW(m_hwnd as HWND, WM_ENGINE_NOTIFY, 0, 0);
                    }
                }
            }
        }
    });

    std::thread::spawn(|| unsafe {
        let kbd_hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_kbd_proc), null_mut(), 0);
        let mouse_hook = SetWindowsHookExW(WH_MOUSE_LL, Some(low_level_mouse_proc), null_mut(), 0);
        if !kbd_hook.is_null() || !mouse_hook.is_null() {
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if !kbd_hook.is_null() {
                UnhookWindowsHookEx(kbd_hook);
            }
            if !mouse_hook.is_null() {
                UnhookWindowsHookEx(mouse_hook);
            }
        }
    });
}

fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk as i32,
        VK_SHIFT
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_CONTROL
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_MENU
            | VK_LMENU
            | VK_RMENU
            | VK_LWIN
            | VK_RWIN
    )
}

unsafe extern "system" fn low_level_mouse_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code >= 0
        && (w_param == WM_LBUTTONDOWN as usize || w_param == WM_RBUTTONDOWN as usize)
    {
        if DEFER_ACTIVE.load(Ordering::Acquire) {
            DEFER_ABORTED.store(true, Ordering::Release);
        }
        if let Some(tx) = HOOK_TX.get() {
            let _ = tx.send(HookEvent::ClearBuffer);
        }
    }
    CallNextHookEx(null_mut(), n_code, w_param, l_param)
}

unsafe extern "system" fn low_level_kbd_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code >= 0 && (w_param == WM_KEYDOWN as usize || w_param == WM_SYSKEYDOWN as usize) {
        let kb = &*(l_param as *const KBDLLHOOKSTRUCT);
        if (kb.flags & 0x10) == 0 {
            let vk = kb.vkCode;
            let shift_down = (GetAsyncKeyState(VK_SHIFT) as u16 & 0x8000) != 0;
            let ctrl_down = (GetAsyncKeyState(VK_CONTROL) as u16 & 0x8000) != 0;
            let alt_down = (GetAsyncKeyState(VK_MENU) as u16 & 0x8000) != 0;
            let win_down = (GetAsyncKeyState(VK_LWIN) as u16 & 0x8000) != 0
                || (GetAsyncKeyState(VK_RWIN) as u16 & 0x8000) != 0;
            let caps_on = (GetKeyState(VK_CAPITAL) & 1) != 0;
            let smart_caps = SMART_CAPS_ENABLED.load(Ordering::Relaxed);
            let fg_hwnd = GetForegroundWindow() as usize;

            if is_modifier_vk(vk) {
                return CallNextHookEx(null_mut(), n_code, w_param, l_param);
            }

            let map_key = |v: u32| -> Option<char> {
                let lang = if caps_on && smart_caps {
                    detect_window_input_language(fg_hwnd as HWND)
                } else {
                    Language::English
                };
                vk_to_us_char_for_lang(v, shift_down, caps_on, lang, smart_caps)
            };

            if DEFER_ACTIVE.load(Ordering::Acquire) {
                let m_hwnd = MAIN_HWND_ATOM.load(Ordering::Relaxed);
                if m_hwnd != 0 && fg_hwnd == m_hwnd {
                    return CallNextHookEx(null_mut(), n_code, w_param, l_param);
                }
                if win_down
                    || ctrl_down
                    || alt_down
                    || (vk == VK_OEM_3 as u32 && !shift_down && read_windows_lang_hotkey() == 4)
                {
                    DEFER_ABORTED.store(true, Ordering::Release);
                    return CallNextHookEx(null_mut(), n_code, w_param, l_param);
                }

                let mapped_dk = if vk == VK_BACK as u32 && !shift_down {
                    Some(DeferredKey::Backspace)
                } else if vk == VK_SPACE as u32 {
                    Some(DeferredKey::Boundary(' '))
                } else if vk == VK_RETURN as u32 {
                    Some(DeferredKey::Boundary('\n'))
                } else if vk == VK_TAB as u32 {
                    Some(DeferredKey::Boundary('\t'))
                } else {
                    map_key(vk).map(DeferredKey::Printable)
                };

                if let Some(dk) = mapped_dk {
                    let pushed = if let Ok(mut q) = DEFERRED_KEYS.lock() {
                        if DEFER_ACTIVE.load(Ordering::Acquire) && q.len() < 64 {
                            q.push((dk, fg_hwnd));
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    if pushed {
                        return 1;
                    }
                } else {
                    DEFER_ABORTED.store(true, Ordering::Release);
                    return CallNextHookEx(null_mut(), n_code, w_param, l_param);
                }
            }

            if !IS_INJECTING.load(Ordering::Acquire) {
                if let Some(tx) = HOOK_TX.get() {
                    if ctrl_down && !shift_down && !alt_down && vk == VK_CAPITAL as u32 {
                        let _ = tx.send(HookEvent::ToggleMode);
                        return 1;
                    }
                    let buf_sc = ACTIVE_BUF_SC.load(Ordering::Relaxed);
                    let sel_sc = ACTIVE_SEL_SC.load(Ordering::Relaxed);
                    let hit_buf = match buf_sc {
                        1 => ctrl_down && !shift_down && vk == VK_BACK as u32,
                        2 => vk == VK_PAUSE as u32,
                        _ => shift_down && !ctrl_down && vk == VK_BACK as u32,
                    };
                    if hit_buf {
                        let _ = tx.send(HookEvent::SwitchBufferShortcut { hwnd: fg_hwnd });
                        return 1;
                    }
                    let hit_sel = match sel_sc {
                        1 => vk == VK_SCROLL as u32,
                        _ => shift_down && !ctrl_down && vk == VK_CAPITAL as u32,
                    };
                    if hit_sel {
                        let _ = tx.send(HookEvent::SwitchSelectedShortcut { hwnd: fg_hwnd });
                        return 1;
                    }

                    let m_hwnd = MAIN_HWND_ATOM.load(Ordering::Relaxed);
                    if m_hwnd != 0 && fg_hwnd == m_hwnd {
                        return CallNextHookEx(null_mut(), n_code, w_param, l_param);
                    }

                    let is_win_space = win_down && vk == VK_SPACE as u32;
                    let is_tilde_switch = !ctrl_down
                        && !alt_down
                        && !win_down
                        && !shift_down
                        && vk == VK_OEM_3 as u32
                        && read_windows_lang_hotkey() == 4;

                    if is_win_space || is_tilde_switch {
                        let _ = tx.send(HookEvent::CheckCapsOnSwitch { hwnd: fg_hwnd });
                    } else if win_down || ctrl_down || alt_down {
                        let _ = tx.send(HookEvent::ClearBuffer);
                    } else if vk == VK_BACK as u32 {
                        let _ = tx.send(HookEvent::Backspace);
                    } else if vk == VK_SPACE as u32 {
                        let _ = tx.send(HookEvent::Boundary {
                            ch: ' ',
                            hwnd: fg_hwnd,
                        });
                    } else if vk == VK_RETURN as u32 {
                        let _ = tx.send(HookEvent::Boundary {
                            ch: '\n',
                            hwnd: fg_hwnd,
                        });
                    } else if vk == VK_TAB as u32 {
                        let _ = tx.send(HookEvent::Boundary {
                            ch: '\t',
                            hwnd: fg_hwnd,
                        });
                    } else if matches!(
                        vk as i32,
                        VK_LEFT
                            | VK_RIGHT
                            | VK_UP
                            | VK_DOWN
                            | VK_HOME
                            | VK_END
                            | VK_PRIOR
                            | VK_NEXT
                            | VK_DELETE
                            | VK_ESCAPE
                    ) {
                        let _ = tx.send(HookEvent::ClearBuffer);
                    } else if let Some(us_char) = map_key(vk) {
                        let _ = tx.send(HookEvent::PrintableKey {
                            us_char,
                            hwnd: fg_hwnd,
                        });
                    }
                }
            }
        }
    }
    CallNextHookEx(null_mut(), n_code, w_param, l_param)
}

fn startup_shortcut_path() -> Option<PathBuf> {
    std::env::var("APPDATA").ok().map(|ad| {
        PathBuf::from(ad)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Startup")
            .join("KeySwitch.lnk")
    })
}

fn is_windows_autostart_enabled() -> bool {
    if let Some(p) = startup_shortcut_path() {
        if p.exists() {
            return true;
        }
    }
    if let Ok(out) = std::process::Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "KeySwitch",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        return out.status.success();
    }
    false
}

fn ps_single_quote_escape(s: &str) -> String {
    s.replace('\'', "''")
}

fn apply_windows_autostart_for_exe(exe_path: &Path, enable: bool) {
    let exe_str = exe_path.to_string_lossy().to_string();
    let work_dir = exe_path
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let ico_path = exe_path
        .parent()
        .map(|p| p.join("keyswitch_v2.ico").to_string_lossy().to_string())
        .unwrap_or_else(|| exe_str.clone());

    if enable {
        let _ = std::process::Command::new("reg")
            .args([
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "KeySwitch",
                "/t",
                "REG_SZ",
                "/d",
                &format!("\"{exe_str}\" --autostart"),
                "/f",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let _ = std::process::Command::new("reg")
            .args([
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
                "/v",
                "KeySwitch",
                "/t",
                "REG_BINARY",
                "/d",
                "020000000000000000000000",
                "/f",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        if let Some(lnk) = startup_shortcut_path() {
            let lnk_esc = ps_single_quote_escape(&lnk.to_string_lossy());
            let exe_esc = ps_single_quote_escape(&exe_str);
            let ico_esc = ps_single_quote_escape(&ico_path);
            let wd_esc = ps_single_quote_escape(&work_dir);
            let ps = format!(
                "$ws = New-Object -ComObject WScript.Shell; \
                 $s = $ws.CreateShortcut('{lnk_esc}'); \
                 $s.TargetPath = '{exe_esc}'; \
                 $s.Arguments = '--autostart'; \
                 $s.IconLocation = '{ico_esc},0'; \
                 $s.WorkingDirectory = '{wd_esc}'; \
                 $s.Description = 'KeySwitch — Thai/English Keyboard Auto-Switcher'; \
                 $s.Save()"
            );
            let _ = std::process::Command::new("powershell")
                .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
        }
    } else {
        let _ = std::process::Command::new("reg")
            .args([
                "delete",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "KeySwitch",
                "/f",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        if let Some(lnk) = startup_shortcut_path() {
            let _ = std::fs::remove_file(lnk);
        }
    }
}

fn apply_windows_autostart_registry(enable: bool) {
    if let Ok(exe_path) = std::env::current_exe() {
        apply_windows_autostart_for_exe(&exe_path, enable);
    }
}

fn dir_size_kb(dir: &Path) -> u32 {
    let mut total: u64 = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        if let Ok(entries) = std::fs::read_dir(&cur) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Ok(meta) = entry.metadata() {
                    if meta.is_dir() {
                        stack.push(p);
                    } else {
                        total = total.saturating_add(meta.len());
                    }
                }
            }
        }
    }
    ((total + 1023) / 1024).min(u32::MAX as u64) as u32
}

fn run_reg_add(args: &[&str]) -> Result<(), String> {
    let status = std::process::Command::new("reg")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("reg add failed with status {status}"))
    }
}

fn perform_self_install_custom(
    create_desktop_shortcut: bool,
    enable_autostart: bool,
    launch_after: bool,
) -> Result<PathBuf, String> {
    let current_exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let local_app_data =
        std::env::var("LOCALAPPDATA").unwrap_or_else(|_| r"C:\Users\Public".to_string());
    let install_dir = PathBuf::from(&local_app_data)
        .join("Programs")
        .join("KeySwitch");
    std::fs::create_dir_all(&install_dir).map_err(|e| e.to_string())?;

    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/IM", "KeySwitch.exe"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    std::thread::sleep(std::time::Duration::from_millis(120));

    extract_embedded_data_to_dir(&install_dir)?;

    let target_exe = install_dir.join("KeySwitch.exe");
    if current_exe != target_exe {
        std::fs::copy(&current_exe, &target_exe).map_err(|e| e.to_string())?;
    }

    let _ = std::fs::remove_file(install_dir.join("keyswitch.ico"));
    let ico_file = install_dir.join("keyswitch_v2.ico");
    std::fs::write(&ico_file, EMBEDDED_ICO).map_err(|e| e.to_string())?;

    let target_str = target_exe.to_string_lossy().to_string();
    let ico_str = ico_file.to_string_lossy().to_string();
    let install_dir_str = install_dir.to_string_lossy().to_string();
    let size_kb_str = dir_size_kb(&install_dir).to_string();

    apply_windows_autostart_for_exe(&target_exe, enable_autostart);

    let uninst_key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\KeySwitch";
    run_reg_add(&["add", uninst_key, "/v", "DisplayName", "/t", "REG_SZ", "/d", APP_BRAND_NAME, "/f"])?;
    run_reg_add(&["add", uninst_key, "/v", "Publisher", "/t", "REG_SZ", "/d", APP_AUTHOR, "/f"])?;
    run_reg_add(&["add", uninst_key, "/v", "DisplayVersion", "/t", "REG_SZ", "/d", APP_VERSION, "/f"])?;
    run_reg_add(&["add", uninst_key, "/v", "DisplayIcon", "/t", "REG_SZ", "/d", &ico_str, "/f"])?;
    run_reg_add(&["add", uninst_key, "/v", "InstallLocation", "/t", "REG_SZ", "/d", &install_dir_str, "/f"])?;
    run_reg_add(&[
        "add",
        uninst_key,
        "/v",
        "UninstallString",
        "/t",
        "REG_SZ",
        "/d",
        &format!("\"{target_str}\" --uninstall"),
        "/f",
    ])?;
    run_reg_add(&["add", uninst_key, "/v", "EstimatedSize", "/t", "REG_DWORD", "/d", &size_kb_str, "/f"])?;
    run_reg_add(&["add", uninst_key, "/v", "NoModify", "/t", "REG_DWORD", "/d", "1", "/f"])?;
    run_reg_add(&["add", uninst_key, "/v", "NoRepair", "/t", "REG_DWORD", "/d", "1", "/f"])?;

    let target_esc = ps_single_quote_escape(&target_str);
    let ico_esc = ps_single_quote_escape(&ico_str);
    let wd_esc = ps_single_quote_escape(&install_dir_str);

    let dt_part = if create_desktop_shortcut {
        format!(
            "$dt = [Environment]::GetFolderPath('Desktop'); \
             $lnk1 = Join-Path $dt 'KeySwitch.lnk'; \
             Remove-Item $lnk1 -Force -ErrorAction SilentlyContinue; \
             $s1 = $ws.CreateShortcut($lnk1); \
             $s1.TargetPath = '{target_esc}'; \
             $s1.IconLocation = '{ico_esc},0'; \
             $s1.WorkingDirectory = '{wd_esc}'; \
             $s1.Description = 'KeySwitch — Thai/English Keyboard Auto-Switcher'; \
             $s1.Save(); "
        )
    } else {
        String::new()
    };

    let ps_cmd = format!(
        "$ws = New-Object -ComObject WScript.Shell; \
         {dt_part}\
         $sm = [Environment]::GetFolderPath('Programs'); \
         $lnk2 = Join-Path $sm 'KeySwitch.lnk'; \
         Remove-Item $lnk2 -Force -ErrorAction SilentlyContinue; \
         $s2 = $ws.CreateShortcut($lnk2); \
         $s2.TargetPath = '{target_esc}'; \
         $s2.IconLocation = '{ico_esc},0'; \
         $s2.WorkingDirectory = '{wd_esc}'; \
         $s2.Description = 'KeySwitch — Thai/English Keyboard Auto-Switcher'; \
         $s2.Save()"
    );
    let _ = std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps_cmd])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, null_mut(), null_mut());
    }

    if launch_after {
        let _ = std::process::Command::new(&target_exe).spawn();
    }
    Ok(target_exe)
}

fn parse_args() -> (bool, bool, bool) {
    let args: Vec<String> = std::env::args().collect();
    let mut silent_install = false;
    let mut uninstall_mode = false;
    let mut autostart_launch = false;
    for arg in args.iter().skip(1) {
        if arg == "--install" || arg == "/install" || arg == "/S" {
            silent_install = true;
        } else if arg == "--uninstall" {
            uninstall_mode = true;
        } else if arg == "--autostart" {
            autostart_launch = true;
        }
    }
    (silent_install, uninstall_mode, autostart_launch)
}

fn main() {
    unsafe {
        SetProcessDPIAware();
    }

    let (silent_install, uninstall_mode, autostart_launch) = parse_args();

    if uninstall_mode {
        apply_windows_autostart_registry(false);
        let _ = std::process::Command::new("reg")
            .args([
                "delete",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\KeySwitch",
                "/f",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        return;
    }

    if silent_install {
        let _ = perform_self_install_custom(true, true, true);
        return;
    }

    let _single_instance_mutex = unsafe {
        let mutex_name = to_wstring("Local\\KeySwitch_SingleInstance_Mutex_v2");
        let h_mutex = winapi::um::synchapi::CreateMutexW(null_mut(), 0, mutex_name.as_ptr());
        if winapi::um::errhandlingapi::GetLastError() == 183 {
            if !autostart_launch {
                let cls = to_wstring("KeySwitchNativeMainWnd");
                let existing = FindWindowW(cls.as_ptr(), null_mut());
                if !existing.is_null() {
                    PostMessageW(existing, WM_COMMAND, CMD_SHOW_STATUS, 0);
                }
            }
            if !h_mutex.is_null() {
                winapi::um::handleapi::CloseHandle(h_mutex);
            }
            return;
        }
        h_mutex
    };

    let mut engine = RightLangEngine::new();
    engine.auto_start = is_windows_autostart_enabled();
    sync_engine_atomics(&engine);
    let initial_mode = engine.mode;

    let app_state = Arc::new(Mutex::new(AppUiState {
        engine,
        toast_undo_rect: RECT {
            left: 14,
            top: 60,
            right: 116,
            bottom: 82,
        },
        toast_mute_rect: RECT {
            left: 124,
            top: 60,
            right: 238,
            bottom: 82,
        },
    }));
    let _ = GLOBAL_APP_STATE.set(Arc::clone(&app_state));

    unsafe {
        let h_instance = GetModuleHandleW(null_mut());
        let main_cls = to_wstring("KeySwitchNativeMainWnd");
        let toast_cls = to_wstring("KeySwitchNativeToastWnd");
        let h_icon_big = create_keyswitch_hicon(32, initial_mode);

        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(main_wnd_proc);
        wc.hInstance = h_instance;
        wc.hIcon = h_icon_big;
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.lpszClassName = main_cls.as_ptr();
        RegisterClassW(&wc);

        let mut twc: WNDCLASSW = std::mem::zeroed();
        twc.lpfnWndProc = Some(toast_wnd_proc);
        twc.hInstance = h_instance;
        twc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        twc.lpszClassName = toast_cls.as_ptr();
        RegisterClassW(&twc);

        let hwnd = CreateWindowExW(
            0,
            main_cls.as_ptr(),
            to_wstring(APP_BRAND_NAME).as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            h_instance,
            null_mut(),
        );
        if hwnd.is_null() {
            return;
        }
        MAIN_HWND_ATOM.store(hwnd as usize, Ordering::Release);

        let (tx_pos, ty_pos) = bottom_right_workarea_pos(250, 90);
        let toast_hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            toast_cls.as_ptr(),
            to_wstring("KeySwitchToast").as_ptr(),
            WS_POPUP,
            tx_pos,
            ty_pos,
            250,
            90,
            null_mut(),
            null_mut(),
            h_instance,
            null_mut(),
        );
        TOAST_HWND_ATOM.store(toast_hwnd as usize, Ordering::Release);

        let _ = read_windows_lang_hotkey();
        let tbc = RegisterWindowMessageW(to_wstring("TaskbarCreated").as_ptr());
        WM_TASKBARCREATED.store(tbc, Ordering::Relaxed);
        if !add_or_update_tray_icon(hwnd, initial_mode, true) {
            SetTimer(hwnd, TIMER_TRAY_RETRY, 1000, None);
        }
        start_keyboard_worker_and_hook(Arc::clone(&app_state));

        let h_cur = winapi::um::processthreadsapi::GetCurrentProcess();
        let _ = winapi::um::winbase::SetProcessWorkingSetSize(h_cur, usize::MAX, usize::MAX);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
