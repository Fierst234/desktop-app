//! Вспомогательный слой над WinAPI: строки, цвета, шрифты, рисование, диалоги, таймеры.
//! Все прямые вызовы WinAPI собраны здесь, чтобы код виджетов оставался простым.

use std::cell::RefCell;
use std::collections::HashMap;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, FillRect, FrameRect, InvalidateRect,
    SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, DRAW_TEXT_FORMAT, FF_DONTCARE, HBRUSH, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS,
    TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Controls::Dialogs::{
    ChooseColorW, GetOpenFileNameW, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, OFN_FILEMUSTEXIST,
    OFN_HIDEREADONLY, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, GetCursorPos, GetSystemMetrics, GetWindowTextLengthW, GetWindowTextW, KillTimer,
    MB_ICONERROR, MF_CHECKED, MF_SEPARATOR, MF_STRING, MENU_ITEM_FLAGS, MessageBoxW,
    SetForegroundWindow, SetTimer, SetWindowTextW, SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNORMAL,
    TrackPopupMenu, TPM_RETURNCMD, TPM_RIGHTBUTTON, HMENU,
};

// ---------- строки ----------

/// UTF-16 с завершающим нулём.
pub fn to_wide(s: &str) -> Vec<u16> {
    let mut v: Vec<u16> = s.encode_utf16().collect();
    v.push(0);
    v
}

// ---------- палитра ----------

/// Акцентный цвет (выделение «сегодня», чекбоксы, кнопки).
pub const ACCENT: u32 = 0x7AA2F7;

/// Цвета плиток приложений.
pub const TILE_COLORS: [u32; 7] = [
    0x7AA2F7, 0x9ECE6A, 0xF7768E, 0xBB9AF7, 0x7DCFFF, 0xE0AF68, 0x73DACA,
];

pub const DARK_TEXT: u32 = 0x16161C;
pub const LIGHT_TEXT: u32 = 0xF2F2F7;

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

/// Цвет текста для заданного фона (по яркости).
pub fn text_of(bg: u32) -> u32 {
    if lum(bg) > 0.55 {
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

// ---------- рисование ----------

pub fn make_font(dpi: u32, pt: i32, bold: bool, strike: bool) -> HFONT {
    let height = -(pt * dpi as i32) / 72;
    let weight = if bold { 600 } else { 400 };
    unsafe {
        let face = to_wide("Segoe UI");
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

    pub fn text(&self, rc: &RECT, s: &str, pt: i32, bold: bool, rgb: u32, flags: DRAW_TEXT_FORMAT) {
        let f = make_font(self.dpi, pt, bold, false);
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
        let _ = SetForegroundWindow(hwnd);
        TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, 0, hwnd, None).0
    }
}
