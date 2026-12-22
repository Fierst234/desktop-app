//! Вспомогательный слой над WinAPI: строки, цвета, шрифты, рисование, диалоги, таймеры.
//! Все прямые вызовы WinAPI собраны здесь, чтобы код виджетов оставался простым.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use windows::core::{PCSTR, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DWMSBT_TRANSIENTWINDOW,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateRoundRectRgn, CreateSolidBrush, DeleteObject,
    DrawTextW, EndPaint, FillRect, FrameRect, InvalidateRect, RoundRect, ScreenToClient,
    SelectClipRgn, SelectObject, SetBkColor, SetBkMode, SetTextColor, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DRAW_TEXT_FORMAT, DT_CENTER,
    DT_SINGLELINE, DT_VCENTER, FF_DONTCARE, HBRUSH, HDC, HFONT, HGDIOBJ, HRGN,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_NULL, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Controls::Dialogs::{
    ChooseColorW, GetOpenFileNameW, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, OFN_FILEMUSTEXIST,
    OFN_HIDEREADONLY, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_SELECTED};
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_RETURN,
};
use windows::Win32::UI::Shell::{
    DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateWindowExW, DefWindowProcW, GetClientRect, GetCursorPos, GetDlgCtrlID,
    GetForegroundWindow, GetParent, GetSystemMetrics, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
    KillTimer, PostMessageW, RegisterClassExW, SetForegroundWindow, SetTimer, SetWindowLongPtrW,
    SetWindowPos, SetWindowTextW, ShowWindow, CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW,
    GWLP_USERDATA, HMENU, MB_ICONERROR, MF_CHECKED, MF_SEPARATOR, MF_STRING, MENU_ITEM_FLAGS,
    MessageBoxW, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE,
    SW_SHOWNORMAL, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_CHAR, WM_COMMAND,
    WM_CTLCOLOREDIT, WM_DRAWITEM, WM_ERASEBKGND, WM_KEYDOWN, WM_NCCREATE, WM_NCDESTROY, WM_PAINT,
    WINDOWPOS, WNDCLASSEXW, WS_CHILD, WS_VISIBLE, WINDOW_EX_STYLE, HWND_BOTTOM, SWP_NOMOVE,
    SWP_NOSIZE,
};

// ---------- строки ----------

/// UTF-16 с завершающим нулём.
pub fn to_wide(s: &str) -> Vec<u16> {
    let mut v: Vec<u16> = s.encode_utf16().collect();
    v.push(0);
    v
}

// ---------- палитра ----------

/// Акцентный цвет (iOS systemBlue, тёмная тема).
pub const ACCENT: u32 = 0x0A84FF;

/// Цвета плиток приложений (палитра iOS).
pub const TILE_COLORS: [u32; 7] = [
    0x0A84FF, 0x30D158, 0xFF9F0A, 0xFF375F, 0xBF5AF2, 0x40C8E0, 0xFFD60A,
];

/// Основной текст (iOS label, тёмная тема).
pub const LIGHT_TEXT: u32 = 0xF5F5F7;
pub const DARK_TEXT: u32 = 0x16161C;

/// Фон панели-фолбэка, когда акрил недоступен.
pub const PANEL_BG: u32 = 0x1C1C22;
/// Цвет карточек по умолчанию (единый, как в Control Center).
pub const CARD_BG: u32 = 0x232329;
/// Акцент закрытия («×»).
pub const DANGER: u32 = 0xFF453A;

/// Радиус скругления карточек в логических единицах 96 DPI.
pub const CARD_RADIUS: i32 = 12;

/// Простая luma без гаммы (не для выбора цвета текста — см. `wcag_lum`).
#[allow(dead_code)]
pub fn lum(rgb: u32) -> f32 {
    let ch = |shift: u32| ((rgb >> shift) & 0xFF) as f32 / 255.0;
    0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
}

/// Смешивание цветов: t — доля цвета b.
pub fn blend(a: u32, b: u32, t: f32) -> u32 {
    let ch = |shift: u32| -> u32 {
        let av = ((a >> shift) & 0xFF) as f32;
        let bv = ((b >> shift) & 0xFF) as f32;
        (av + (bv - av) * t).round().clamp(0.0, 255.0) as u32
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// Относительная яркость по WCAG 2.x: sRGB с гамма-коррекцией, диапазон 0..1.
pub fn wcag_lum(rgb: u32) -> f32 {
    let ch = |shift: u32| -> f32 {
        let c = ((rgb >> shift) & 0xFF) as f32 / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
}

/// Контраст двух цветов по WCAG 2.x: от 1 до 21.
fn contrast(a: u32, b: u32) -> f32 {
    let la = wcag_lum(a);
    let lb = wcag_lum(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Цвет текста для заданного фона: из `LIGHT_TEXT` и `DARK_TEXT` выбирается
/// тот, у которого контраст WCAG с фоном выше. Порога яркости нет.
pub fn text_of(bg: u32) -> u32 {
    if contrast(DARK_TEXT, bg) > contrast(LIGHT_TEXT, bg) {
        DARK_TEXT
    } else {
        LIGHT_TEXT
    }
}

/// Приглушённый цвет (подсказки, выполненные задачи).
pub fn dim_of(bg: u32) -> u32 {
    blend(text_of(bg), bg, 0.45)
}

/// Фон строки при наведении.
pub fn hover_of(bg: u32) -> u32 {
    blend(bg, text_of(bg), 0.10)
}

/// Фон поля ввода.
pub fn input_of(bg: u32) -> u32 {
    blend(bg, text_of(bg), 0.14)
}

/// Цвет плитки приложения по имени.
pub fn tile_color(seed: &str) -> u32 {
    let mut h: u32 = 5381;
    for b in seed.bytes() {
        h = h.wrapping_mul(33) ^ b as u32;
    }
    TILE_COLORS[(h as usize) % TILE_COLORS.len()]
}

/// 0xRRGGBB -> COLORREF (0x00BBGGRR).
pub fn colorref(rgb: u32) -> COLORREF {
    COLORREF(((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF))
}

/// COLORREF -> 0xRRGGBB.
pub fn rgb_of(c: COLORREF) -> u32 {
    ((c.0 & 0xFF) << 16) | (c.0 & 0xFF00) | ((c.0 & 0xFF0000) >> 16)
}

// ---------- масштабирование ----------

/// Перевод логических единиц (96 DPI) в пиксели.
pub fn sc(v: i32, dpi: u32) -> i32 {
    v.saturating_mul(dpi as i32) / 96
}

pub fn dpi_of(hwnd: HWND) -> u32 {
    unsafe { GetDpiForWindow(hwnd).max(96) }
}

pub fn system_dpi() -> u32 {
    unsafe { GetDpiForSystem().max(96) }
}

pub fn init_dpi() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn hinst() -> HINSTANCE {
    unsafe { GetModuleHandleW(None).unwrap_or_default().into() }
}

// ---------- геометрия ----------

/// Сдвинуть окно в самый низ z-порядка, не активируя и не меняя размеры.
pub fn send_to_bottom(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_BOTTOM,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// Принудительно опустить окно вниз в ответ на WM_WINDOWPOSCHANGING.
pub fn force_bottom_pos(lp: LPARAM) {
    let pos = lp.0 as *mut WINDOWPOS;
    if pos.is_null() {
        return;
    }
    unsafe {
        (*pos).hwndInsertAfter = HWND_BOTTOM;
        (*pos).flags |= SWP_NOACTIVATE;
    }
}

/// Сделать окно активным (нужно для ввода текста в дочерние EDIT).
pub fn foreground(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Плавный выход кривой ease-out cubic: 1 - (1 - t)^3 (без перелёта).
pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

pub fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

pub fn contains(rc: &RECT, x: i32, y: i32) -> bool {
    x >= rc.left && x < rc.right && y >= rc.top && y < rc.bottom
}

/// Клиентские координаты из LPARAM.
pub fn lp_xy(lp: LPARAM) -> (i32, i32) {
    let x = (lp.0 & 0xFFFF) as u16 as i32;
    let y = ((lp.0 >> 16) & 0xFFFF) as u16 as i32;
    (x, y)
}

/// Знаковые координаты из LPARAM (экранные координаты WM_CONTEXTMENU и т. п.).
pub fn lp_xy_signed(lp: LPARAM) -> (i32, i32) {
    let x = (lp.0 & 0xFFFF) as u16 as i16 as i32;
    let y = ((lp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
    (x, y)
}

pub fn cursor_pos() -> (i32, i32) {
    unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        (p.x, p.y)
    }
}

pub fn screen_size() -> (i32, i32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

/// Размер клиентской области окна.
pub fn client_rect(hwnd: HWND) -> RECT {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    rc
}

/// Экранные координаты → клиентские координаты окна.
pub fn screen_to_client(hwnd: HWND, x: i32, y: i32) -> (i32, i32) {
    unsafe {
        let mut p = POINT { x, y };
        let _ = ScreenToClient(hwnd, &mut p);
        (p.x, p.y)
    }
}

// ---------- рисование ----------

pub fn make_font(dpi: u32, pt: i32, bold: bool, strike: bool) -> HFONT {
    make_font_face(dpi, pt, bold, strike, "Segoe UI")
}

/// Шрифт с произвольным семейством (например, «Segoe UI Symbol» для глифов).
pub fn make_font_face(dpi: u32, pt: i32, bold: bool, strike: bool, face: &str) -> HFONT {
    let height = -(pt * dpi as i32) / 72;
    let weight = if bold { 600 } else { 400 };
    unsafe {
        let face = to_wide(face);
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            if strike { 1 } else { 0 },
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            PCWSTR(face.as_ptr()),
        )
    }
}

pub fn delete_font(f: HFONT) {
    unsafe {
        let _ = DeleteObject(HGDIOBJ(f.0));
    }
}

pub fn fill(hdc: HDC, rc: &RECT, rgb: u32) {
    unsafe {
        let br = CreateSolidBrush(colorref(rgb));
        let _ = FillRect(hdc, rc, br);
        let _ = DeleteObject(HGDIOBJ(br.0));
    }
}

pub fn frame(hdc: HDC, rc: &RECT, rgb: u32) {
    unsafe {
        let br = CreateSolidBrush(colorref(rgb));
        let _ = FrameRect(hdc, rc, br);
        let _ = DeleteObject(HGDIOBJ(br.0));
    }
}

/// Залить скруглённый прямоугольник (радиус в физических пикселях).
pub fn fill_rounded(hdc: HDC, rc: &RECT, rgb: u32, radius: i32) {
    unsafe {
        let br = CreateSolidBrush(colorref(rgb));
        let pen = CreatePen(PS_NULL, 0, COLORREF(0));
        let old_br = SelectObject(hdc, HGDIOBJ(br.0));
        let old_pen = SelectObject(hdc, HGDIOBJ(pen.0));
        let _ = RoundRect(
            hdc,
            rc.left,
            rc.top,
            rc.right,
            rc.bottom,
            radius * 2,
            radius * 2,
        );
        SelectObject(hdc, old_br);
        SelectObject(hdc, old_pen);
        let _ = DeleteObject(HGDIOBJ(br.0));
        let _ = DeleteObject(HGDIOBJ(pen.0));
    }
}

/// Установить скруглённую область отсечения для рисования карточки.
pub fn clip_round(hdc: HDC, rc: &RECT, radius: i32) {
    unsafe {
        let rgn = CreateRoundRectRgn(
            rc.left,
            rc.top,
            rc.right + 1,
            rc.bottom + 1,
            radius * 2,
            radius * 2,
        );
        if !rgn.0.is_null() {
            let _ = SelectClipRgn(hdc, rgn);
            let _ = DeleteObject(HGDIOBJ(rgn.0));
        }
    }
}

/// Сбросить область отсечения (вся клиентская область).
pub fn clip_reset(hdc: HDC) {
    unsafe {
        let _ = SelectClipRgn(hdc, HRGN(std::ptr::null_mut()));
    }
}

pub fn draw_text(hdc: HDC, rc: &RECT, s: &str, font: HFONT, rgb: u32, flags: DRAW_TEXT_FORMAT) -> i32 {
    unsafe {
        let old = SelectObject(hdc, HGDIOBJ(font.0));
        let _ = SetBkMode(hdc, TRANSPARENT);
        let _ = SetTextColor(hdc, colorref(rgb));
        let mut w = to_wide(s);
        let mut r = *rc;
        let h = DrawTextW(hdc, w.as_mut_slice(), &mut r, flags);
        SelectObject(hdc, old);
        h
    }
}

/// Простой рисовальщик: рисует текст с авто-созданием шрифта.
pub struct Painter {
    pub hdc: HDC,
    pub dpi: u32,
}

impl Painter {
    pub fn sc(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }

    pub fn fill(&self, rc: &RECT, rgb: u32) {
        fill(self.hdc, rc, rgb)
    }

    pub fn frame(&self, rc: &RECT, rgb: u32) {
        frame(self.hdc, rc, rgb)
    }

    /// Скруглённый прямоугольник; `radius` — в логических единицах 96 DPI.
    pub fn fill_rounded(&self, rc: &RECT, rgb: u32, radius: i32) {
        fill_rounded(self.hdc, rc, rgb, self.sc(radius))
    }

    pub fn text(&self, rc: &RECT, s: &str, pt: i32, bold: bool, rgb: u32, flags: DRAW_TEXT_FORMAT) {
        let f = make_font(self.dpi, pt, bold, false);
        draw_text(self.hdc, rc, s, f, rgb, flags);
        delete_font(f);
    }

    /// Текст заданным семейством (для символьных глифов).
    pub fn text_face(
        &self,
        rc: &RECT,
        s: &str,
        pt: i32,
        bold: bool,
        rgb: u32,
        flags: DRAW_TEXT_FORMAT,
        face: &str,
    ) {
        let f = make_font_face(self.dpi, pt, bold, false, face);
        draw_text(self.hdc, rc, s, f, rgb, flags);
        delete_font(f);
    }

    pub fn text_strike(&self, rc: &RECT, s: &str, pt: i32, rgb: u32, flags: DRAW_TEXT_FORMAT) {
        let f = make_font(self.dpi, pt, false, true);
        draw_text(self.hdc, rc, s, f, rgb, flags);
        delete_font(f);
    }
}

thread_local! {
    static BRUSH_CACHE: RefCell<HashMap<u32, HBRUSH>> = RefCell::new(HashMap::new());
}

/// Кэшированная кисть (для WM_CTLCOLOREDIT). Живёт до конца процесса.
pub fn cached_brush(rgb: u32) -> HBRUSH {
    BRUSH_CACHE.with(|c| {
        let mut m = c.borrow_mut();
        *m.entry(rgb).or_insert_with(|| unsafe { CreateSolidBrush(colorref(rgb)) })
    })
}

pub fn invalidate(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(hwnd, None, true);
    }
}

/// Переместить и изменить размер окна/контрола без активации.
pub fn move_window(hwnd: HWND, rc: &RECT) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            None,
            rc.left,
            rc.top,
            rc.right - rc.left,
            rc.bottom - rc.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Показать или скрыть окно.
pub fn show_window(hwnd: HWND, show: bool) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let _ = ShowWindow(hwnd, if show { SW_SHOWNORMAL } else { SW_HIDE });
    }
}

/// Идентификатор дочернего контрола.
pub fn ctrl_id_of(hwnd: HWND) -> usize {
    unsafe { GetDlgCtrlID(hwnd).max(0) as usize }
}

// ---------- Enter в поле ввода ----------

const SUBCLASS_ENTER_ID: usize = 1;

/// Сабкласс-процедура поля ввода: Enter публикует родителю `WM_COMMAND`
/// с id кнопки (`ref_data`) — тот же путь, что клик по «+». Borrow `App` не трогает.
unsafe extern "system" fn enter_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _uid: usize,
    ref_data: usize,
) -> LRESULT {
    if (msg == WM_KEYDOWN && wp.0 == VK_RETURN.0 as usize) || (msg == WM_CHAR && wp.0 == 13) {
        if let Ok(parent) = GetParent(hwnd) {
            if !parent.0.is_null() {
                let _ = PostMessageW(
                    parent,
                    WM_COMMAND,
                    WPARAM(ref_data & 0xFFFF),
                    LPARAM(0),
                );
            }
        }
        return LRESULT(0);
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

/// Ловить Enter в поле ввода и имитировать нажатие кнопки с id `cmd_id`.
pub fn subclass_enter(edit: HWND, cmd_id: usize) {
    if edit.0.is_null() {
        return;
    }
    unsafe {
        let _ = SetWindowSubclass(edit, Some(enter_subclass_proc), SUBCLASS_ENTER_ID, cmd_id);
    }
}

/// Снять сабкласс Enter (перед уничтожением поля).
pub fn unsubclass_enter(edit: HWND) {
    if edit.0.is_null() {
        return;
    }
    unsafe {
        let _ = RemoveWindowSubclass(edit, Some(enter_subclass_proc), SUBCLASS_ENTER_ID);
    }
}

/// Запросить WM_MOUSELEAVE при уходе курсора с окна.
pub fn track_leave(hwnd: HWND) {
    unsafe {
        let mut t = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        let _ = TrackMouseEvent(&mut t);
    }
}

// ---------- акрил / стекло ----------

/// Тинт акрилового стекла панели в формате градиента AABBGGRR:
/// альфа 0x7D (~49%), цвет #2A2A32 (чуть синее, чем нейтральный серый).
pub const PANEL_TINT: u32 = 0x7D_32_2A_2A;

const WCA_ACCENT_POLICY: u32 = 19;
const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;

#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttribData {
    attribute: u32,
    data: *mut core::ffi::c_void,
    size: u32,
}

/// Включить полупрозрачное стекло на окне.
///
/// Основной путь — `SetWindowCompositionAttribute` (акрил, Win10 1803+),
/// дополнительно — системный backdrop и скругление углов DWM (Win11 22H2+).
/// Возвращает `true`, если хотя бы один путь включился.
pub fn enable_acrylic(hwnd: HWND) -> bool {
    unsafe {
        // Win11 22H2+: системный акриловый backdrop и скругление углов окна.
        let backdrop = DWMSBT_TRANSIENTWINDOW;
        let backdrop_ok = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &backdrop as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        )
        .is_ok();
        let corner = DWMWCP_ROUND;
        let corner_ok = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        )
        .is_ok();

        // Win10 1803+: акрил через недокументированный SetWindowCompositionAttribute.
        let mut accent_ok = false;
        if let Ok(hmod) = GetModuleHandleW(PCWSTR(to_wide("user32.dll").as_ptr())) {
            let name = b"SetWindowCompositionAttribute\0";
            if let Some(proc) = GetProcAddress(hmod, PCSTR(name.as_ptr())) {
                let f: unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32 =
                    std::mem::transmute(proc);
                let mut policy = AccentPolicy {
                    accent_state: ACCENT_ENABLE_ACRYLICBLURBEHIND,
                    accent_flags: 2,
                    gradient_color: PANEL_TINT,
                    animation_id: 0,
                };
                let mut data = WindowCompositionAttribData {
                    attribute: WCA_ACCENT_POLICY,
                    data: &mut policy as *mut _ as *mut core::ffi::c_void,
                    size: std::mem::size_of::<AccentPolicy>() as u32,
                };
                accent_ok = f(hwnd, &mut data) != 0;
            }
        }
        let _ = corner_ok;
        accent_ok || backdrop_ok
    }
}

// ---------- прокси-родитель для дочерних контролов ----------

const CHILD_HOST_CLASS: &str = "DESKTOPAPP_CHILD_HOST";

thread_local! {
    static CHILD_HOST_REGISTERED: Cell<bool> = Cell::new(false);
}

struct HostInfo {
    owner: HWND,
    bg: u32,
}

/// Уведомления (WM_COMMAND) от дочерних контролов пересылаются виджету
/// отложенно через PostMessage: так SetFocus/DestroyWindow внутри
/// обработчика виджета не приводят к повторному borrow его состояния.
unsafe extern "system" fn child_host_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_NCCREATE => {
                let cs = &*(lp.0 as *const CREATESTRUCTW);
                let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
                LRESULT(1)
            }
            WM_NCDESTROY => {
                let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut HostInfo;
                if !p.is_null() {
                    let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(p));
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_COMMAND => {
                let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const HostInfo;
                if !p.is_null() {
                    let owner = (*p).owner;
                    let _ = PostMessageW(owner, WM_COMMAND, wp, lp);
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = std::mem::zeroed::<PAINTSTRUCT>();
                let hdc = BeginPaint(hwnd, &mut ps);
                let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const HostInfo;
                if !p.is_null() {
                    let mut rc = RECT::default();
                    let _ = GetClientRect(hwnd, &mut rc);
                    fill(hdc, &rc, (*p).bg);
                }
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_CTLCOLOREDIT => {
                let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const HostInfo;
                if !p.is_null() {
                    let input = input_of((*p).bg);
                    let hdc = HDC(wp.0 as *mut core::ffi::c_void);
                    let _ = SetBkColor(hdc, colorref(input));
                    let _ = SetTextColor(hdc, colorref(text_of(input)));
                    return LRESULT(cached_brush(input).0 as isize);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_DRAWITEM => {
                let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const HostInfo;
                if !p.is_null() {
                    let dis = &mut *(lp.0 as *mut DRAWITEMSTRUCT);
                    let bg = (*p).bg;
                    let fg = text_of(bg);
                    let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
                    let color = if pressed {
                        ACCENT
                    } else {
                        blend(bg, fg, 0.22)
                    };
                    let painter = Painter {
                        hdc: dis.hDC,
                        dpi: dpi_of(hwnd),
                    };
                    painter.fill(&dis.rcItem, color);
                    painter.text(
                        &dis.rcItem,
                        "✓",
                        11,
                        true,
                        if pressed { DARK_TEXT } else { fg },
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                    return LRESULT(1);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

fn register_child_host_class() {
    CHILD_HOST_REGISTERED.with(|c| {
        if c.get() {
            return;
        }
        unsafe {
            let mut wc: WNDCLASSEXW = std::mem::zeroed();
            wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
            wc.style = CS_HREDRAW | CS_VREDRAW;
            wc.lpfnWndProc = Some(child_host_proc);
            wc.hInstance = hinst();
            let name = to_wide(CHILD_HOST_CLASS);
            wc.lpszClassName = PCWSTR(name.as_ptr());
            let _ = RegisterClassExW(&wc);
        }
        c.set(true);
    });
}

/// Создать дочернее окно-посредник (в координатах родителя `rc`), на котором
/// размещают EDIT/кнопки. Рисует фон `bg` и пересылает WM_COMMAND владельцу
/// `owner` отложенно, не создавая вложенных вызовов обработчика виджета.
pub fn create_child_host(owner: HWND, rc: &RECT, bg: u32) -> HWND {
    register_child_host_class();
    let info = Box::into_raw(Box::new(HostInfo { owner, bg }));
    let class = to_wide(CHILD_HOST_CLASS);
    let title = to_wide("");
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_CHILD | WS_VISIBLE,
            rc.left,
            rc.top,
            rc.right - rc.left,
            rc.bottom - rc.top,
            owner,
            HMENU(std::ptr::null_mut()),
            hinst(),
            Some(info as *const core::ffi::c_void),
        )
        .unwrap_or_default()
    }
}

// ---------- таймеры ----------

pub fn start_timer(hwnd: HWND, id: usize, ms: u32) {
    unsafe {
        let _ = SetTimer(hwnd, id, ms, None);
    }
}

pub fn stop_timer(hwnd: HWND, id: usize) {
    unsafe {
        let _ = KillTimer(hwnd, id);
    }
}

// ---------- время ----------

pub struct Now {
    pub y: i32,
    pub mo: u32,
    pub d: u32,
    /// 0 = понедельник ... 6 = воскресенье
    pub wd: u32,
    pub h: u32,
    pub mi: u32,
    pub s: u32,
}

pub fn now() -> Now {
    unsafe {
        let st = GetLocalTime();
        Now {
            y: st.wYear as i32,
            mo: st.wMonth as u32,
            d: st.wDay as u32,
            wd: ((st.wDayOfWeek as u32) + 6) % 7,
            h: st.wHour as u32,
            mi: st.wMinute as u32,
            s: st.wSecond as u32,
        }
    }
}

// ---------- текст дочерних контролов ----------

pub fn child_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let got = GetWindowTextW(hwnd, buf.as_mut_slice());
        let n = got.max(0) as usize;
        String::from_utf16_lossy(&buf[..n.min(buf.len() - 1)])
    }
}

pub fn set_child_text(hwnd: HWND, s: &str) {
    let w = to_wide(s);
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(w.as_ptr()));
    }
}

// ---------- диалоги ----------

/// Диалог выбора файла (.exe / .lnk / .bat / .cmd). Возвращает полный путь.
pub fn pick_file(owner: HWND) -> Option<String> {
    unsafe {
        let mut buf = [0u16; 1024];
        let filter = to_wide("Программы\0*.exe;*.lnk;*.bat;*.cmd\0Все файлы\0*.*\0");
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = owner;
        ofn.lpstrFilter = PCWSTR(filter.as_ptr());
        ofn.lpstrFile = PWSTR(buf.as_mut_ptr());
        ofn.nMaxFile = buf.len() as u32;
        ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY;
        if GetOpenFileNameW(&mut ofn).as_bool() {
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Some(String::from_utf16_lossy(&buf[..len]))
        } else {
            None
        }
    }
}

/// Диалог выбора цвета. Принимает и возвращает 0xRRGGBB.
pub fn pick_color(owner: HWND, current: u32) -> Option<u32> {
    unsafe {
        let mut custom_colors = [COLORREF(0); 16];
        let mut cc: CHOOSECOLORW = std::mem::zeroed();
        cc.lStructSize = std::mem::size_of::<CHOOSECOLORW>() as u32;
        cc.hwndOwner = owner;
        cc.rgbResult = colorref(current);
        cc.lpCustColors = custom_colors.as_mut_ptr();
        cc.Flags = CC_FULLOPEN | CC_RGBINIT;
        if ChooseColorW(&mut cc).as_bool() {
            Some(rgb_of(cc.rgbResult))
        } else {
            None
        }
    }
}

/// Запуск файла/приложения через ShellExecute.
pub fn launch(path: &str) -> bool {
    let verb = to_wide("open");
    let file = to_wide(path);
    unsafe {
        let r = ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
        r.0 as isize > 32
    }
}

/// Сообщение об ошибке.
pub fn alert(owner: HWND, text: &str) {
    let t = to_wide(text);
    let c = to_wide("Desktop App");
    unsafe {
        let _ = MessageBoxW(owner, PCWSTR(t.as_ptr()), PCWSTR(c.as_ptr()), MB_ICONERROR);
    }
}

// ---------- меню ----------

/// Добавить пункт меню.
pub fn append_menu(menu: HMENU, id: u32, text: &str, checked: bool) {
    let mut flags: MENU_ITEM_FLAGS = MF_STRING;
    if checked {
        flags |= MF_CHECKED;
    }
    let w = to_wide(text);
    unsafe {
        let _ = AppendMenuW(menu, flags, id as usize, PCWSTR(w.as_ptr()));
    }
}

/// Добавить разделитель.
pub fn append_sep(menu: HMENU) {
    unsafe {
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    }
}

/// Показать контекстное меню в экранных координатах и вернуть выбранный id (0 — отмена).
pub fn track_menu(hwnd: HWND, menu: HMENU, x: i32, y: i32) -> i32 {
    unsafe {
        // Запоминаем активное окно, чтобы вернуть ему фокус после закрытия меню:
        // панель живёт на слое рабочего стола и не должна оставлять фокус себе.
        let prev = GetForegroundWindow();
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, 0, hwnd, None).0;
        if !prev.0.is_null() && prev != hwnd && GetForegroundWindow() == hwnd {
            let _ = SetForegroundWindow(prev);
        }
        cmd
    }
}
