//! Виджет «Задачи»: добавление, отметка выполнения, удаление.
//! Клик по задаче — отметить/снять отметку, ПКМ по задаче — удалить.
//! Колесо мыши — прокрутка списка.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    SetBkColor, SetTextColor, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT,
    DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, HDC,
};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_SELECTED};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, SendMessageW, BS_OWNERDRAW, ES_AUTOHSCROLL, HMENU, WM_SETFONT, WS_CHILD,
    WS_VISIBLE, WINDOW_EX_STYLE, WINDOW_STYLE,
};

use crate::config::TaskItem;
use crate::registry::{Ctx, WidgetHandler};
use crate::win::{self, Painter, contains};

const ID_EDIT: usize = 1;
const ID_ADD: usize = 2;
const MENU_CLEAR: usize = 100;

const EM_SETCUEBANNER: u32 = 0x1501;

const ROW: i32 = 30;
const HDR: i32 = 36;
const INPUT_H: i32 = 34;

pub struct Tasks {
    edit: HWND,
    btn: HWND,
    rows: Vec<(RECT, usize)>,
    scroll: i32,
    max_scroll: i32,
}

impl Tasks {
    pub fn new() -> Box<dyn WidgetHandler> {
        Box::new(Tasks {
            edit: HWND(std::ptr::null_mut()),
            btn: HWND(std::ptr::null_mut()),
            rows: Vec::new(),
            scroll: 0,
            max_scroll: 0,
        })
    }

    /// Прямоугольники поля ввода и кнопки в координатах панели.
    fn control_rects(ctx: &Ctx) -> (RECT, RECT) {
        let dpi = ctx.dpi;
        let c = &ctx.card;
        let w = c.right - c.left;
        let eh = win::sc(26, dpi);
        let y = c.bottom - win::sc(10, dpi) - eh;
        let bw = win::sc(32, dpi);
        let edit = win::rect(
            c.left + win::sc(10, dpi),
            y,
            (w - win::sc(22, dpi) - bw).max(win::sc(20, dpi)),
            eh,
        );
        let btn = win::rect(c.right - win::sc(10, dpi) - bw, y, bw, eh);
        (edit, btn)
    }
}

impl WidgetHandler for Tasks {
    fn on_create(&mut self, ctx: &mut Ctx) {
        let hinst = win::hinst();
        let dpi = ctx.dpi;
        let parent = ctx.hwnd;
        let (edit_rc, btn_rc) = Self::control_rects(ctx);
        let edit_id = ctx.ctrl_id(ID_EDIT);
        let add_id = ctx.ctrl_id(ID_ADD);

        let class_edit = win::to_wide("EDIT");
        let title = win::to_wide("");
        self.edit = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_edit.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                edit_rc.left,
                edit_rc.top,
                edit_rc.right - edit_rc.left,
                edit_rc.bottom - edit_rc.top,
                parent,
                HMENU(edit_id as usize as *mut core::ffi::c_void),
                hinst,
                None,
            )
            .unwrap_or_default()
        };

        let class_btn = win::to_wide("BUTTON");
        self.btn = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_btn.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_OWNERDRAW as u32),
                btn_rc.left,
                btn_rc.top,
                btn_rc.right - btn_rc.left,
                btn_rc.bottom - btn_rc.top,
                parent,
                HMENU(add_id as usize as *mut core::ffi::c_void),
                hinst,
                None,
            )
            .unwrap_or_default()
        };

        // Enter в поле ввода добавляет задачу (как клик по «+»).
        win::subclass_enter(self.edit, add_id);

        // Шрифт и подсказка в поле ввода.
        let font = win::make_font(dpi, 10, false, false);
        unsafe {
            let _ = SendMessageW(
                self.edit,
                WM_SETFONT,
                windows::Win32::Foundation::WPARAM(font.0 as usize),
                windows::Win32::Foundation::LPARAM(1),
            );
            let _ = SendMessageW(
                self.btn,
                WM_SETFONT,
                windows::Win32::Foundation::WPARAM(font.0 as usize),
                windows::Win32::Foundation::LPARAM(1),
            );
            let cue = win::to_wide("Новая задача…");
            let _ = SendMessageW(
                self.edit,
                EM_SETCUEBANNER,
                windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(cue.as_ptr() as isize),
            );
        }
        win::delete_font(font);
    }

    fn on_layout(&mut self, ctx: &mut Ctx) {
        let (edit_rc, btn_rc) = Self::control_rects(ctx);
        win::move_window(self.edit, &edit_rc);
        win::move_window(self.btn, &btn_rc);
    }

    fn on_destroy(&mut self, _ctx: &mut Ctx) {
        unsafe {
            if !self.btn.0.is_null() {
                let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(self.btn);
            }
            if !self.edit.0.is_null() {
                win::unsubclass_enter(self.edit);
                let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(self.edit);
            }
        }
        self.edit = HWND(std::ptr::null_mut());
        self.btn = HWND(std::ptr::null_mut());
    }

    fn on_paint(&mut self, ctx: &mut Ctx, p: &Painter, rc: &RECT) {
        let bg = ctx.cfg.color;
        let fg = win::text_of(bg);
        let dim = win::dim_of(bg);
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        let left = rc.left;
        let top_rc = rc.top;

        let items: Vec<TaskItem> = ctx.cfg.opt_items("items");

        p.fill(rc, bg);

        // заголовок + счётчик (с отступом справа под «×» панели)
        p.text(
            &win::rect(left + p.sc(12), top_rc + p.sc(10), w - p.sc(104), p.sc(20)),
            "Задачи",
            12,
            true,
            fg,
            DT_LEFT | DT_SINGLELINE,
        );
        let done = items.iter().filter(|t| t.done).count();
        let counter = format!("{}/{}", done, items.len());
        p.text(
            &win::rect(left + w - p.sc(96), top_rc + p.sc(10), p.sc(56), p.sc(20)),
            &counter,
            10,
            false,
            dim,
            DT_RIGHT | DT_SINGLELINE,
        );

        // скруглённая плашка под поле ввода и кнопку (инсет 8 к скруглённому краю)
        let input_y = top_rc + h - p.sc(INPUT_H) - p.sc(8);
        p.fill_rounded(
            &win::rect(left + p.sc(8), input_y, w - p.sc(16), p.sc(38)),
            win::input_of(bg),
            9,
        );

        // список задач
        let top = top_rc + p.sc(HDR);
        let bottom = (input_y - p.sc(4)).max(top);
        self.rows.clear();
        let row_h = p.sc(ROW);
        let total = row_h * items.len() as i32;
        self.max_scroll = (total - (bottom - top)).max(0);
        self.scroll = self.scroll.clamp(0, self.max_scroll);

        if items.is_empty() {
            // пустое состояние: подсказка по центру области списка
            let empty_h = p.sc(20);
            let empty_y = top + (bottom - top - empty_h) / 2;
            p.text(
                &win::rect(left + p.sc(10), empty_y, w - p.sc(20), empty_h),
                "Нет задач — добавьте первую",
                10,
                false,
                dim,
                DT_CENTER | DT_VCENTER | DT_WORDBREAK | DT_NOPREFIX,
            );
        }

        for (i, t) in items.iter().enumerate() {
            let y = top + row_h * i as i32 - self.scroll;
            if y + row_h < top || y > bottom {
                continue; // вне видимой области
            }
            let rc_row = win::rect(left + p.sc(10), y, w - p.sc(20), row_h);
            // чекбокс 16×16 r5, «✓» 11 pt/600 тёмным на ACCENT
            let boxsz = p.sc(16);
            let boxy = y + (row_h - boxsz) / 2;
            let rc_box = win::rect(left + p.sc(12), boxy, boxsz, boxsz);
            p.fill_rounded(&rc_box, win::blend(bg, fg, 0.18), 5);
            if t.done {
                p.fill_rounded(&rc_box, win::ACCENT, 5);
                p.text(
                    &rc_box,
                    "✓",
                    11,
                    true,
                    win::DARK_TEXT,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
            // текст
            let rc_text = win::rect(left + p.sc(34), y, w - p.sc(48), row_h);
            if t.done {
                p.text_strike(
                    &rc_text,
                    &t.text,
                    10,
                    dim,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            } else {
                p.text(
                    &rc_text,
                    &t.text,
                    10,
                    false,
                    fg,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
            self.rows.push((rc_row, i));
        }

        if self.max_scroll > 0 {
            // индикатор прокрутки (как в apps::paint_grid: при любом max_scroll > 0)
            let vis = (bottom - top).max(1);
            let thumb_h = ((bottom - top) * (bottom - top) / total)
                .max(row_h / 2)
                .min(vis);
            let thumb_y = top + self.scroll * (vis - thumb_h) / self.max_scroll.max(1);
            p.fill(
                &win::rect(rc.right - p.sc(4), thumb_y, p.sc(2), thumb_h),
                win::blend(bg, fg, 0.40),
            );
        }
    }

    fn on_click(&mut self, ctx: &mut Ctx, x: i32, y: i32) {
        for (rc, i) in &self.rows {
            if contains(rc, x, y) {
                let mut items: Vec<TaskItem> = ctx.cfg.opt_items("items");
                if let Some(t) = items.get_mut(*i) {
                    t.done = !t.done;
                    ctx.cfg.set_items("items", &items);
                    ctx.save();
                }
                break;
            }
        }
    }

    fn on_rclick(&mut self, ctx: &mut Ctx, x: i32, y: i32) -> bool {
        let mut hit: Option<usize> = None;
        for (rc, i) in &self.rows {
            if contains(rc, x, y) {
                hit = Some(*i);
                break;
            }
        }
        let Some(i) = hit else { return false };
        let items: Vec<TaskItem> = ctx.cfg.opt_items("items");
        let Some(t) = items.get(i) else { return true };
        let label = format!("Удалить «{}»", t.text);
        unsafe {
            let menu =
                windows::Win32::UI::WindowsAndMessaging::CreatePopupMenu().unwrap_or_default();
            win::append_menu(menu, 1, &label, false);
            let (mx, my) = win::cursor_pos();
            let cmd = win::track_menu(ctx.hwnd, menu, mx, my);
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyMenu(menu);
            if cmd == 1 {
                let mut items: Vec<TaskItem> = ctx.cfg.opt_items("items");
                if items.len() > i {
                    items.remove(i);
                    ctx.cfg.set_items("items", &items);
                    ctx.save();
                }
                win::invalidate(ctx.hwnd);
            }
        }
        true
    }

    fn on_wheel(&mut self, ctx: &mut Ctx, up: bool) {
        if self.max_scroll > 0 {
            let step = win::sc(30, ctx.dpi);
            self.scroll = (self.scroll + if up { -step } else { step }).clamp(0, self.max_scroll);
            win::invalidate(ctx.hwnd);
        }
    }

    fn on_command(&mut self, ctx: &mut Ctx, id: usize, _code: usize) {
        if id == ID_ADD && !self.edit.0.is_null() {
            let text = win::child_text(self.edit).trim().to_string();
            if !text.is_empty() {
                let mut items: Vec<TaskItem> = ctx.cfg.opt_items("items");
                items.push(TaskItem { text, done: false });
                ctx.cfg.set_items("items", &items);
                ctx.save();
            }
            win::set_child_text(self.edit, "");
            unsafe {
                let _ = SetFocus(self.edit);
            }
            win::invalidate(ctx.hwnd);
        }
    }

    fn on_draw_item(&mut self, ctx: &mut Ctx, dis: &mut DRAWITEMSTRUCT) {
        let bg = ctx.cfg.color;
        let fg = win::text_of(bg);
        let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
        let color = if pressed {
            win::ACCENT
        } else {
            win::blend(bg, fg, 0.22)
        };
        let p = Painter {
            hdc: dis.hDC,
            dpi: ctx.dpi,
        };
        p.fill_rounded(&dis.rcItem, color, 8);
        p.text(
            &dis.rcItem,
            "+",
            12,
            true,
            if pressed { win::DARK_TEXT } else { fg },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    }

    fn on_ctl_color(
        &mut self,
        ctx: &mut Ctx,
        hdc: HDC,
    ) -> Option<windows::Win32::Graphics::Gdi::HBRUSH> {
        let bg = ctx.cfg.color;
        let input = win::input_of(bg);
        unsafe {
            let _ = SetBkColor(hdc, win::colorref(input));
            let _ = SetTextColor(hdc, win::colorref(win::text_of(input)));
        }
        Some(win::cached_brush(input))
    }

    fn menu_items(&mut self, _ctx: &mut Ctx) -> Vec<(usize, String, bool)> {
        vec![(MENU_CLEAR, "Очистить выполненные".into(), false)]
    }

    fn on_menu(&mut self, ctx: &mut Ctx, id: usize) {
        if id == MENU_CLEAR {
            let items: Vec<TaskItem> = ctx.cfg.opt_items("items");
            let kept: Vec<TaskItem> = items.into_iter().filter(|t| !t.done).collect();
            ctx.cfg.set_items("items", &kept);
            ctx.save();
            win::invalidate(ctx.hwnd);
        }
    }
}
