//! Desktop App — минималистичные виджеты для рабочего стола Windows.
//!
//! Архитектура:
//! - [`App`] — глобальное состояние: список виджетов, трей, диспетчер;
//! - каждый виджет — отдельное окно класса `DESKTOPAPP_WIDGET`,
//!   логика виджета — реализация трейта [`registry::WidgetHandler`];
//! - [`registry`] — список типов виджетов (точка расширения);
//! - [`manager`] — окно «Диспетчер виджетов»;
//! - [`config`] — сохранение в %APPDATA%\desktop-app\config.json.
//!
//! ВАЖНО для агентов: никогда не вызывай `DestroyWindow` внутри borrow `App`
//! (внутри `with_app`) — WM_DESTROY вызывает `with_app` повторно и это
//  приведёт к панике RefCell. Сначала собери HWND, отпусти borrow, потом разрушай.

mod config;
mod manager;
mod registry;
mod widgets;
mod win;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CreateBitmap, CreateCompatibleDC,
    CreateDIBSection, DeleteDC, DIB_RGB_COLORS, HDC, PAINTSTRUCT,
};
use windows::Win32::UI::Controls::DRAWITEMSTRUCT;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use registry::{Ctx, WidgetHandler, WidgetKind};

const WIDGET_CLASS: &str = "DESKTOPAPP_WIDGET";
const MANAGER_CLASS: &str = "DESKTOPAPP_MANAGER";
const TRAY_CLASS: &str = "DESKTOPAPP_TRAY";
const WM_APP_TRAY: u32 = 0x8000; // WM_APP
const TRAY_ID: u32 = 1;

// Идентификаторы стандартных пунктов меню виджета.
const MENU_COLOR: i32 = 1;
const MENU_TOPMOST: i32 = 2;
const MENU_CLOSE: i32 = 9;

// ---------------------------------------------------------------- App

pub struct WidgetInstance {
    pub hwnd: HWND,
    pub kind: &'static WidgetKind,
    pub cfg: config::WidgetConfig,
    pub handler: Box<dyn WidgetHandler>,
    pub dpi: u32,
    drag: DragState,
    rmenu_done: bool,
}

#[derive(Default)]
struct DragState {
    active: bool,
    moved: bool,
    sx: i32,
    sy: i32,
    winx: i32,
    winy: i32,
}

pub struct App {
    pub hinst: HINSTANCE,
    pub tray_hwnd: HWND,
    pub icon: HICON,
    pub manager: Option<HWND>,
    pub manager_state: manager::ManagerState,
    pub widgets: Vec<Rc<RefCell<WidgetInstance>>>,
    pub next_id: u64,
}

thread_local! {
    static APP: RefCell<Option<Rc<RefCell<App>>>> = RefCell::new(None);
}

/// Доступ к глобальному состоянию приложения.
pub fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> R {
    APP.with(|a| {
        let rc = a.borrow().as_ref().expect("App не инициализирован").clone();
        let mut app = rc.borrow_mut();
        f(&mut app)
    })
}

pub fn save_app() {
    with_app(|app| app.save());
}

impl App {
    pub fn save(&mut self) {
        let cfg = config::AppConfig {
            widgets: self.widgets.iter().map(|w| w.borrow().cfg.clone()).collect(),
            next_id: self.next_id,
        };
        config::save(&cfg);
    }

    /// Создать окно виджета с уже готовым конфигом.
    fn spawn_widget(
        &mut self,
        mut cfg: config::WidgetConfig,
        kind: &'static WidgetKind,
    ) -> Option<HWND> {
        // Не даём виджету уйти за экран.
        let (sw, sh) = win::screen_size();
        cfg.x = cfg.x.clamp(0, (sw - 40).max(0));
        cfg.y = cfg.y.clamp(0, (sh - 40).max(0));

        let inst = Rc::new(RefCell::new(WidgetInstance {
            hwnd: HWND(std::ptr::null_mut()),
            kind,
            cfg: cfg.clone(),
            handler: (kind.create)(),
            dpi: win::system_dpi(),
            drag: DragState::default(),
            rmenu_done: false,
        }));
        self.widgets.push(Rc::clone(&inst));

        // «Неявная» ссылка Rc, хранящаяся в GWLP_USERDATA окна.
        let raw = Rc::into_raw(inst);
        let exstyle = WS_EX_TOOLWINDOW
            | if cfg.topmost {
                WS_EX_TOPMOST
            } else {
                WINDOW_EX_STYLE(0)
            };
        let class = win::to_wide(WIDGET_CLASS);
        let title = win::to_wide("");
        let hwnd = unsafe {
            CreateWindowExW(
                exstyle,
                PCWSTR(class.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN,
                cfg.x,
                cfg.y,
                cfg.w,
                cfg.h,
                None,
                None,
                self.hinst,
                Some(raw as *const core::ffi::c_void),
            )
            .unwrap_or_default()
        };
        if hwnd.0.is_null() {
            self.widgets.pop();
            unsafe { Rc::decrement_strong_count(raw); }
            return None;
        }
        // Актуальный DPI окна (для мониторов с другим масштабированием).
        let dpi = win::dpi_of(hwnd);
        if let Some(last) = self.widgets.last() {
            last.borrow_mut().dpi = dpi;
        }
        Some(hwnd)
    }

    /// Добавить новый виджет с настройками по умолчанию.
    pub fn add_widget(&mut self, kind: &'static WidgetKind) {
        let id = self.next_id;
        self.next_id += 1;
        let dpi = win::system_dpi();
        let (w, h) = (win::sc(kind.size.0, dpi), win::sc(kind.size.1, dpi));
        let (sw, _) = win::screen_size();
        let n = self.widgets.len() as i32;
        let cfg = config::WidgetConfig {
            id,
            kind: kind.id.to_string(),
            x: sw - w - win::sc(16, dpi),
            y: win::sc(16, dpi) + (n % 10) * win::sc(28, dpi),
            w,
            h,
            color: kind.color,
            topmost: true,
            options: Default::default(),
        };
        if self.spawn_widget(cfg, kind).is_some() {
            self.save();
            if let Some(m) = self.manager {
                win::invalidate(m);
            }
        }
    }

    pub fn on_widget_destroyed(&mut self, hwnd: HWND) {
        self.widgets.retain(|w| w.borrow().hwnd != hwnd);
        self.save();
        if let Some(m) = self.manager {
            win::invalidate(m);
        }
    }

    pub fn widget_hwnd(&mut self, id: u64) -> Option<HWND> {
        self.widgets
            .iter()
            .find(|w| w.borrow().cfg.id == id)
            .map(|w| w.borrow().hwnd)
    }

    /// (цвет, поверх всех, окно) для меню диспетчера.
    pub fn widget_info(&mut self, id: u64) -> Option<(u32, bool, HWND)> {
        self.widgets
            .iter()
            .find(|w| w.borrow().cfg.id == id)
            .map(|w| {
                let i = w.borrow();
                (i.cfg.color, i.cfg.topmost, i.hwnd)
            })
    }

    pub fn set_widget_color(&mut self, id: u64, rgb: u32) {
        for w in &self.widgets {
            let mut i = w.borrow_mut();
            if i.cfg.id == id {
                i.cfg.color = rgb;
                let hwnd = i.hwnd;
                drop(i);
                win::invalidate(hwnd);
                break;
            }
        }
        self.save();
    }

    pub fn toggle_widget_topmost(&mut self, id: u64) {
        for w in &self.widgets {
            let mut i = w.borrow_mut();
            if i.cfg.id == id {
                i.cfg.topmost = !i.cfg.topmost;
                let top = i.cfg.topmost;
                let hwnd = i.hwnd;
                drop(i);
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        if top { HWND_TOPMOST } else { HWND_NOTOPMOST },
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
                break;
            }
        }
        self.save();
    }

    pub fn on_manager_destroyed(&mut self, hwnd: HWND) {
        if self.manager == Some(hwnd) {
            self.manager = None;
            self.manager_state = manager::ManagerState::default();
        }
    }

    pub fn open_manager(&mut self) {
        if let Some(h) = self.manager {
            unsafe {
                let _ = ShowWindow(h, SW_SHOWNORMAL);
                let _ = SetForegroundWindow(h);
            }
            return;
        }
        let (mw, mh) = manager::manager_size();
        let dpi = win::system_dpi();
        let (w, h) = (win::sc(mw, dpi), win::sc(mh, dpi));
        let (sw, sh) = win::screen_size();
        let class = win::to_wide(MANAGER_CLASS);
        let title = win::to_wide("");
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                PCWSTR(class.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP | WS_VISIBLE,
                sw - w - win::sc(24, dpi),
                sh - h - win::sc(80, dpi),
                w,
                h,
                None,
                None,
                self.hinst,
                None,
            )
            .unwrap_or_default()
        };
        if !hwnd.0.is_null() {
            self.manager = Some(hwnd);
            unsafe {
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }
}

// ------------------------------------------------------- хост виджетов

/// Rc-ссылка на состояние окна (GWLP_USERDATA).
unsafe fn instance_of(hwnd: HWND) -> Option<Rc<RefCell<WidgetInstance>>> {
    let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<WidgetInstance>;
    if p.is_null() {
        return None;
    }
    Rc::increment_strong_count(p);
    Some(Rc::from_raw(p))
}

/// Диспетчеризация сообщения в обработчик виджета с контекстом.
/// При `ctx.save()` конфиг сохраняется после обработки сообщения.
pub fn widget_dispatch<R>(
    hwnd: HWND,
    f: impl FnOnce(&mut Ctx, &mut dyn WidgetHandler) -> R,
) -> Option<R> {
    let inst = match unsafe { instance_of(hwnd) } {
        Some(i) => i,
        None => return None,
    };
    let (result, dirty) = {
        let mut i = inst.borrow_mut();
        let WidgetInstance {
            cfg, handler, dpi, ..
        } = &mut *i;
        let mut ctx = Ctx {
            hwnd,
            dpi: *dpi,
            cfg,
            dirty: Cell::new(false),
        };
        let r = f(&mut ctx, &mut **handler);
        (r, ctx.is_dirty())
    };
    if dirty {
        save_app();
    }
    Some(result)
}

unsafe extern "system" fn widget_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCCREATE => {
                let cs = &*(lp.0 as *const CREATESTRUCTW);
                let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
                LRESULT(1)
            }
            WM_CREATE => {
                if let Some(inst) = instance_of(hwnd) {
                    let mut i = inst.borrow_mut();
                    i.hwnd = hwnd;
                    let WidgetInstance {
                        cfg, handler, dpi, ..
                    } = &mut *i;
                    let mut ctx = Ctx {
                        hwnd,
                        dpi: *dpi,
                        cfg,
                        dirty: Cell::new(false),
                    };
                    handler.on_create(&mut ctx);
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = std::mem::zeroed::<PAINTSTRUCT>();
                let hdc = BeginPaint(hwnd, &mut ps);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let p = win::Painter {
                    hdc,
                    dpi: win::dpi_of(hwnd),
                };
                widget_dispatch(hwnd, |ctx, h| h.on_paint(ctx, &p, &rc));
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = win::lp_xy(lp);
                if let Some(inst) = instance_of(hwnd) {
                    let mut i = inst.borrow_mut();
                    i.drag = DragState {
                        active: true,
                        moved: false,
                        sx: x,
                        sy: y,
                        winx: i.cfg.x,
                        winy: i.cfg.y,
                    };
                }
                let _ = SetCapture(hwnd);
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let (x, y) = win::lp_xy(lp);
                let mut dragging = false;
                if let Some(inst) = instance_of(hwnd) {
                    let mut i = inst.borrow_mut();
                    if i.drag.active {
                        dragging = true;
                        let dx = x - i.drag.sx;
                        let dy = y - i.drag.sy;
                        if !i.drag.moved && dx * dx + dy * dy > 16 {
                            i.drag.moved = true;
                        }
                        if i.drag.moved {
                            let _ = SetWindowPos(
                                hwnd,
                                None,
                                i.drag.winx + dx,
                                i.drag.winy + dy,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                            );
                        }
                    }
                }
                if !dragging {
                    widget_dispatch(hwnd, |ctx, h| h.on_mousemove(ctx, x, y));
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let (x, y) = win::lp_xy(lp);
                let _ = ReleaseCapture();
                let mut clicked = false;
                let mut moved = false;
                if let Some(inst) = instance_of(hwnd) {
                    let mut i = inst.borrow_mut();
                    if i.drag.active {
                        if i.drag.moved {
                            let mut wr = RECT::default();
                            let _ = GetWindowRect(hwnd, &mut wr);
                            i.cfg.x = wr.left;
                            i.cfg.y = wr.top;
                            moved = true;
                        } else {
                            clicked = true;
                        }
                        i.drag.active = false;
                    }
                }
                if clicked {
                    widget_dispatch(hwnd, |ctx, h| h.on_click(ctx, x, y));
                } else if moved {
                    save_app();
                }
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                let raw = ((wp.0 >> 16) & 0xFFFF) as u16 as i16;
                widget_dispatch(hwnd, |ctx, h| h.on_wheel(ctx, raw > 0));
                LRESULT(0)
            }
            WM_RBUTTONDOWN => {
                let (x, y) = win::lp_xy(lp);
                let handled = widget_dispatch(hwnd, |ctx, h| h.on_rclick(ctx, x, y))
                    .unwrap_or(false);
                if let Some(inst) = instance_of(hwnd) {
                    inst.borrow_mut().rmenu_done = handled;
                }
                LRESULT(0)
            }
            WM_CONTEXTMENU => {
                // wp — окно, в котором произошёл клик (нас интересует только своё).
                if wp.0 != hwnd.0 as usize {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
                let suppressed = match instance_of(hwnd) {
                    Some(i) => i.borrow().rmenu_done,
                    None => false,
                };
                if let Some(inst) = instance_of(hwnd) {
                    inst.borrow_mut().rmenu_done = false;
                }
                if !suppressed {
                    let (sx, sy) = win::lp_xy(lp);
                    show_widget_menu(hwnd, sx, sy);
                }
                LRESULT(0)
            }
            WM_TIMER => {
                widget_dispatch(hwnd, |ctx, h| h.on_timer(ctx));
                LRESULT(0)
            }
            WM_COMMAND => {
                let id = (wp.0 & 0xFFFF) as usize;
                let code = ((wp.0 >> 16) & 0xFFFF) as usize;
                widget_dispatch(hwnd, |ctx, h| h.on_command(ctx, id, code));
                LRESULT(0)
            }
            WM_DRAWITEM => {
                let dis = lp.0 as *mut DRAWITEMSTRUCT;
                widget_dispatch(hwnd, |ctx, h| h.on_draw_item(ctx, &mut *dis));
                LRESULT(1)
            }
            WM_CTLCOLOREDIT => {
                let hdc = HDC(wp.0 as *mut core::ffi::c_void);
                let br = widget_dispatch(hwnd, |ctx, h| h.on_ctl_color(ctx, hdc));
                match br {
                    Some(Some(b)) => LRESULT(b.0 as isize),
                    _ => DefWindowProcW(hwnd, msg, wp, lp),
                }
            }
            WM_DESTROY => {
                widget_dispatch(hwnd, |ctx, h| h.on_destroy(ctx));
                with_app(|app| app.on_widget_destroyed(hwnd));
                // Освободить «неявную» ссылку Rc из GWLP_USERDATA.
                let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<WidgetInstance>;
                let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                if !p.is_null() {
                    Rc::decrement_strong_count(p);
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Стандартное меню виджета: цвет, поверх всех, пункты виджета, закрыть.
unsafe fn show_widget_menu(hwnd: HWND, sx: i32, sy: i32) {
    unsafe {
        let topmost = widget_dispatch(hwnd, |ctx, _| ctx.cfg.topmost).unwrap_or(true);
        let extras = widget_dispatch(hwnd, |ctx, h| h.menu_items(ctx)).unwrap_or_default();

        let menu = CreatePopupMenu().unwrap_or_default();
        win::append_menu(menu, MENU_COLOR as u32, "Цвет фона…", false);
        win::append_menu(menu, MENU_TOPMOST as u32, "Поверх всех окон", topmost);
        if !extras.is_empty() {
            win::append_sep(menu);
        }
        for (id, label, checked) in extras {
            win::append_menu(menu, id as u32, &label, checked);
        }
        win::append_sep(menu);
        win::append_menu(menu, MENU_CLOSE as u32, "Закрыть виджет", false);

        let cmd = win::track_menu(hwnd, menu, sx, sy);
        let _ = DestroyMenu(menu);

        match cmd {
            MENU_COLOR => {
                let cur = widget_dispatch(hwnd, |ctx, _| ctx.cfg.color).unwrap_or(0);
                if let Some(rgb) = win::pick_color(hwnd, cur) {
                    widget_dispatch(hwnd, |ctx, _| {
                        ctx.cfg.color = rgb;
                        ctx.save();
                    });
                    win::invalidate(hwnd);
                    if let Some(m) = with_app(|app| app.manager) {
                        win::invalidate(m);
                    }
                }
            }
            MENU_TOPMOST => {
                let top = widget_dispatch(hwnd, |ctx, _| {
                    ctx.cfg.topmost = !ctx.cfg.topmost;
                    ctx.save();
                    ctx.cfg.topmost
                })
                .unwrap_or(true);
                let _ = SetWindowPos(
                    hwnd,
                    if top { HWND_TOPMOST } else { HWND_NOTOPMOST },
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                if let Some(m) = with_app(|app| app.manager) {
                    win::invalidate(m);
                }
            }
            MENU_CLOSE => {
                let _ = DestroyWindow(hwnd);
            }
            id if id >= 100 => {
                widget_dispatch(hwnd, |ctx, h| h.on_menu(ctx, id as usize));
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------- трей

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_APP_TRAY => {
                let me = (lp.0 & 0xFFFF) as u32;
                if me == WM_RBUTTONUP || me == WM_CONTEXTMENU {
                    show_tray_menu(hwnd);
                } else if me == WM_LBUTTONUP || me == WM_LBUTTONDBLCLK {
                    with_app(|app| app.open_manager());
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                notify_icon(hwnd, HICON(std::ptr::null_mut()), false);
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

unsafe fn show_tray_menu(hwnd: HWND) {
    unsafe {
        let menu = CreatePopupMenu().unwrap_or_default();
        win::append_menu(menu, 1, "Диспетчер виджетов", false);
        win::append_sep(menu);
        for (i, kind) in registry::registry().iter().enumerate() {
            win::append_menu(menu, (10 + i) as u32, &format!("Добавить: {}", kind.title), false);
        }
        win::append_sep(menu);
        win::append_menu(menu, 99, "Выход", false);

        let (x, y) = win::cursor_pos();
        let cmd = win::track_menu(hwnd, menu, x, y);
        let _ = DestroyMenu(menu);

        match cmd {
            1 => with_app(|app| app.open_manager()),
            99 => exit_app(),
            _ => {}
        }
        if cmd >= 10 && cmd != 99 {
            let kinds = registry::registry();
            let idx = (cmd - 10) as usize;
            if let Some(kind) = kinds.get(idx) {
                with_app(|app| app.add_widget(kind));
            }
        }
    }
}

/// Полное завершение: разрушаем окна ВНЕ borrow App
/// (их WM_DESTROY вызывает with_app повторно).
pub fn exit_app() {
    let targets: Vec<HWND> = with_app(|app| {
        let mut v: Vec<HWND> = app.widgets.iter().map(|w| w.borrow().hwnd).collect();
        if let Some(m) = app.manager {
            v.push(m);
        }
        v.push(app.tray_hwnd);
        v
    });
    for t in targets {
        unsafe {
            let _ = DestroyWindow(t);
        }
    }
}

unsafe fn notify_icon(hwnd: HWND, icon: HICON, add: bool) {
    let tip = win::to_wide("Desktop App — виджеты");
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.hWnd = hwnd;
    nid.uID = TRAY_ID;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_APP_TRAY;
    nid.hIcon = icon;
    for (i, &c) in tip.iter().enumerate() {
        if i >= nid.szTip.len() - 1 {
            break;
        }
        nid.szTip[i] = c;
    }
    let _ = Shell_NotifyIconW(if add { NIM_ADD } else { NIM_DELETE }, &nid);
}

fn rr_contains(x: i32, y: i32, x0: i32, y0: i32, x1: i32, y1: i32, r: i32) -> bool {
    if x < x0 || x > x1 || y < y0 || y > y1 {
        return false;
    }
    let dx = (x - (x0 + r)).max((x1 - r) - x).max(0);
    let dy = (y - (y0 + r)).max((y1 - r) - y).max(0);
    dx * dx + dy * dy <= r * r
}

/// Иконка в трее: четыре сплошные плитки — миниатюра набора виджетов.
fn make_tray_icon() -> HICON {
    unsafe {
        const SZ: i32 = 32;
        let mut px = vec![0u32; (SZ * SZ) as usize];
        let tiles: [(i32, i32, u32); 4] = [
            (4, 4, win::ACCENT),
            (18, 4, 0x9ECE6A),
            (4, 18, 0xF7768E),
            (18, 18, 0xBB9AF7),
        ];
        for (tx, ty, color) in tiles {
            for y in 0..SZ {
                for x in 0..SZ {
                    if rr_contains(x, y, tx, ty, tx + 9, ty + 9, 3) {
                        let idx = (y * SZ + x) as usize;
                        px[idx] = 0xFF00_0000 | (color & 0x00FF_FFFF);
                    }
                }
            }
        }
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = SZ;
        bmi.bmiHeader.biHeight = -SZ; // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let hdc = CreateCompatibleDC(None);
        let hbmp =
            CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap_or_default();
        if !bits.is_null() {
            let dst = std::slice::from_raw_parts_mut(bits as *mut u32, (SZ * SZ) as usize);
            dst.copy_from_slice(&px);
        }
        let mask_bits = [0u8; 128];
        let hmask = CreateBitmap(SZ, SZ, 1, 1, Some(mask_bits.as_ptr() as *const core::ffi::c_void));
        let mut ii: ICONINFO = std::mem::zeroed();
        ii.fIcon = BOOL(1);
        ii.hbmColor = hbmp;
        ii.hbmMask = hmask;
        let icon = CreateIconIndirect(&ii).unwrap_or_default();
        let _ = DeleteDC(hdc);
        icon
    }
}

// ---------------------------------------------------------------- запуск

fn register_classes(hinst: HINSTANCE) {
    unsafe {
        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.style = CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = Some(widget_proc);
        wc.hInstance = hinst;
        wc.hCursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();

        let name = win::to_wide(WIDGET_CLASS);
        wc.lpszClassName = PCWSTR(name.as_ptr());
        let _ = RegisterClassExW(&wc);

        wc.lpfnWndProc = Some(manager::manager_proc);
        let name = win::to_wide(MANAGER_CLASS);
        wc.lpszClassName = PCWSTR(name.as_ptr());
        let _ = RegisterClassExW(&wc);

        wc.lpfnWndProc = Some(tray_proc);
        let name = win::to_wide(TRAY_CLASS);
        wc.lpszClassName = PCWSTR(name.as_ptr());
        let _ = RegisterClassExW(&wc);
    }
}

fn main() {
    win::init_dpi();
    let hinst = win::hinst();
    register_classes(hinst);

    // Скрытое окно для сообщений трея.
    let class = win::to_wide(TRAY_CLASS);
    let title = win::to_wide("");
    let tray_hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP, // без WS_VISIBLE — окно скрыто
            0,
            0,
            0,
            0,
            None,
            None,
            hinst,
            None,
        )
        .unwrap_or_default()
    };

    let icon = make_tray_icon();
    unsafe {
        notify_icon(tray_hwnd, icon, true);
    }

    // Восстановление виджетов из конфига.
    let saved = config::load();
    let app = App {
        hinst,
        tray_hwnd,
        icon,
        manager: None,
        manager_state: manager::ManagerState::default(),
        widgets: Vec::new(),
        next_id: saved.next_id.max(1),
    };
    APP.with(|a| a.borrow_mut().replace(Rc::new(RefCell::new(app))));

    for cfg in saved.widgets {
        if let Some(kind) = registry::find(&cfg.kind) {
            with_app(|app| {
                if app.next_id <= cfg.id {
                    app.next_id = cfg.id + 1;
                }
                app.spawn_widget(cfg, kind);
            });
        }
    }

    // Первый запуск (нет сохранённых виджетов) — показать диспетчер.
    if with_app(|app| app.widgets.is_empty()) {
        with_app(|app| app.open_manager());
    }

    // Цикл сообщений.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    loop {
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if r.0 <= 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            let _ = DispatchMessageW(&msg);
        }
    }
}
