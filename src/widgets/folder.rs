//! Виджет «Папка приложений»: сворачивается в плитку, разворачивается в
//! сетку приложений. ЛКМ — развернуть/свернуть/запустить, ПКМ по плитке —
//! убрать, колесо — прокрутка. Меню: добавить приложение, переименовать.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER,
};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, SendMessageW, BS_OWNERDRAW, ES_AUTOHSCROLL, HMENU, WM_SETFONT,
    WS_CHILD, WS_VISIBLE, WINDOW_EX_STYLE, WINDOW_STYLE,
};

use crate::config::{AppItem, WidgetConfig};
use crate::registry::{Ctx, WidgetHandler};
use crate::win::{self, contains, Painter};
use crate::widgets::apps::{add_app, first_letter, paint_grid, remove_menu};

const MENU_ADD: usize = 100;
const MENU_RENAME: usize = 101;
const ID_EDIT: usize = 10;
const ID_OK: usize = 11;

const EN_KILLFOCUS: usize = 0x200;
const EM_SETSEL: u32 = 0x00B1;

const HDR: i32 = 36;
const ROW: i32 = 38;
const COLLAPSED_TILE: i32 = 56;

pub struct Folder {
    expanded: bool,
    host: HWND,
    edit: HWND,
    btn: HWND,
    rc_back: RECT,
    cells: Vec<(RECT, usize)>,
    scroll: i32,
    max_scroll: i32,
}

impl Folder {
    pub fn new() -> Box<dyn WidgetHandler> {
        Box::new(Folder {
            expanded: false,
            host: HWND(std::ptr::null_mut()),
            edit: HWND(std::ptr::null_mut()),
            btn: HWND(std::ptr::null_mut()),
            rc_back: RECT::default(),
            cells: Vec::new(),
            scroll: 0,
            max_scroll: 0,
        })
    }

    fn collapse(&mut self, ctx: &mut Ctx) {
        self.finish_rename(ctx);
        self.expanded = false;
        self.scroll = 0;
        ctx.request_layout();
        win::invalidate(ctx.hwnd);
    }

    fn expand(&mut self, ctx: &mut Ctx) {
        self.expanded = true;
        ctx.request_layout();
        win::invalidate(ctx.hwnd);
    }

    /// Прямоугольник оверлея переименования в координатах панели.
    fn rename_host_rect(ctx: &Ctx) -> RECT {
        let dpi = ctx.dpi;
        let c = &ctx.card;
        let w = c.right - c.left;
        let margin = win::sc(8, dpi);
        win::rect(
            c.left + margin,
            c.top + win::sc(4, dpi),
            (w - margin * 2).max(win::sc(60, dpi)),
            win::sc(28, dpi),
        )
    }

    fn layout_rename(&self, ctx: &Ctx) {
        if self.host.0.is_null() {
            return;
        }
        let dpi = ctx.dpi;
        let rc_host = Self::rename_host_rect(ctx);
        win::move_window(self.host, &rc_host);
        let host_w = rc_host.right - rc_host.left;
        let host_h = rc_host.bottom - rc_host.top;
        let btn_w = win::sc(28, dpi);
        let gap = win::sc(4, dpi);
        let edit_w = (host_w - btn_w - gap).max(win::sc(40, dpi));
        win::move_window(self.edit, &win::rect(0, 0, edit_w, host_h));
        win::move_window(self.btn, &win::rect(edit_w + gap, 0, btn_w, host_h));
    }

    fn start_rename(&mut self, ctx: &mut Ctx) {
        if !self.host.0.is_null() {
            return;
        }
        if !self.expanded {
            self.expanded = true;
            ctx.request_layout();
        }
        let dpi = ctx.dpi;
        let rc_host = Self::rename_host_rect(ctx);
        let host_w = rc_host.right - rc_host.left;
        let host_h = rc_host.bottom - rc_host.top;
        let host = win::create_child_host(ctx.hwnd, &rc_host, ctx.cfg.color);
        if host.0.is_null() {
            win::invalidate(ctx.hwnd);
            return;
        }
        self.host = host;

        let btn_w = win::sc(28, dpi);
        let gap = win::sc(4, dpi);
        let edit_w = (host_w - btn_w - gap).max(win::sc(40, dpi));
        let hinst = win::hinst();
        let name = folder_name(ctx);
        let edit_id = ctx.ctrl_id(ID_EDIT);
        let ok_id = ctx.ctrl_id(ID_OK);

        let class_edit = win::to_wide("EDIT");
        let text = win::to_wide(&name);
        self.edit = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_edit.as_ptr()),
                PCWSTR(text.as_ptr()),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                0,
                0,
                edit_w,
                host_h,
                host,
                HMENU(edit_id as usize as *mut core::ffi::c_void),
                hinst,
                None,
            )
            .unwrap_or_default()
        };

        let class_btn = win::to_wide("BUTTON");
        let empty = win::to_wide("");
        self.btn = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_btn.as_ptr()),
                PCWSTR(empty.as_ptr()),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_OWNERDRAW as u32),
                edit_w + gap,
                0,
                btn_w,
                host_h,
                host,
                HMENU(ok_id as usize as *mut core::ffi::c_void),
                hinst,
                None,
            )
            .unwrap_or_default()
        };

        let font = win::make_font(dpi, 10, false, false);
        unsafe {
            let _ = SendMessageW(self.edit, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            let _ = SendMessageW(self.btn, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            let _ = SendMessageW(self.edit, EM_SETSEL, WPARAM(0), LPARAM(-1));
            let _ = SetFocus(self.edit);
        }
        win::delete_font(font);
        win::invalidate(ctx.hwnd);
    }

    fn finish_rename(&mut self, ctx: &mut Ctx) {
        if self.host.0.is_null() && self.edit.0.is_null() && self.btn.0.is_null() {
            return;
        }
        if !self.edit.0.is_null() {
            let text = win::child_text(self.edit).trim().to_string();
            if !text.is_empty() {
                ctx.cfg.set_str("name", &text);
                ctx.save();
            }
        }
        let host = self.host;
        let edit = self.edit;
        let btn = self.btn;
        self.host = HWND(std::ptr::null_mut());
        self.edit = HWND(std::ptr::null_mut());
        self.btn = HWND(std::ptr::null_mut());
        unsafe {
            if !host.0.is_null() {
                let _ = DestroyWindow(host);
            } else {
                if !edit.0.is_null() {
                    let _ = DestroyWindow(edit);
                }
                if !btn.0.is_null() {
                    let _ = DestroyWindow(btn);
                }
            }
        }
        win::invalidate(ctx.hwnd);
    }
}

fn folder_name(ctx: &Ctx) -> String {
    ctx.cfg
        .opt_str("name")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Папка".to_string())
}

impl WidgetHandler for Folder {
    fn on_paint(&mut self, ctx: &mut Ctx, p: &Painter, rc: &RECT) {
        let bg = ctx.cfg.color;
        let fg = win::text_of(bg);
        let dim = win::dim_of(bg);
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        let name = folder_name(ctx);
        let items: Vec<AppItem> = ctx.cfg.opt_items("items");

        p.fill(rc, bg);

        if !self.expanded {
            // ---- свёрнутый вид: плитка + имя + счётчик ----
            let sz = p.sc(COLLAPSED_TILE);
            let tile = win::rect(rc.left + (w - sz) / 2, rc.top + p.sc(20), sz, sz);
            let color = win::tile_color(&name);
            p.fill_rounded(&tile, color, 14);
            p.text(
                &tile,
                &first_letter(&name),
                22,
                true,
                win::DARK_TEXT,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            let name_rc = win::rect(
                rc.left + p.sc(3),
                tile.bottom + p.sc(4),
                w - p.sc(6),
                p.sc(14),
            );
            p.text(
                &name_rc,
                &name,
                9,
                false,
                fg,
                DT_CENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            let count_rc = win::rect(
                rc.left + p.sc(3),
                rc.top + h - p.sc(18),
                w - p.sc(6),
                p.sc(13),
            );
            p.text(
                &count_rc,
                &items.len().to_string(),
                8,
                false,
                dim,
                DT_CENTER | DT_SINGLELINE,
            );
            self.cells.clear();
            self.max_scroll = 0;
            return;
        }

        // ---- развёрнутый вид: шапка + сетка плиток ----
        self.rc_back = win::rect(rc.left + p.sc(6), rc.top + p.sc(4), p.sc(24), p.sc(28));
        p.text(
            &self.rc_back,
            "‹",
            14,
            true,
            dim,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        p.text(
            &win::rect(rc.left + p.sc(34), rc.top + p.sc(6), w - p.sc(64), p.sc(24)),
            &name,
            11,
            true,
            fg,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        let top = rc.top + p.sc(HDR);
        let bottom = rc.bottom - p.sc(8);
        self.max_scroll = paint_grid(
            p,
            rc,
            ctx.dpi,
            top,
            bottom,
            bg,
            &items,
            &mut self.scroll,
            &mut self.cells,
        );
    }

    fn on_click(&mut self, ctx: &mut Ctx, x: i32, y: i32) {
        if !self.expanded {
            self.expand(ctx);
            return;
        }
        if contains(&self.rc_back, x, y) {
            self.collapse(ctx);
            return;
        }
        let hit = self
            .cells
            .iter()
            .find(|(rc, _)| contains(rc, x, y))
            .map(|(_, i)| *i);
        let Some(i) = hit else { return };
        let items: Vec<AppItem> = ctx.cfg.opt_items("items");
        let Some(item) = items.get(i) else { return };
        if !win::launch(&item.path) {
            win::alert(ctx.hwnd, &format!("Не удалось запустить: {}", item.name));
        }
    }

    fn on_rclick(&mut self, ctx: &mut Ctx, x: i32, y: i32) -> bool {
        if !self.expanded {
            return false;
        }
        let handled = remove_menu(ctx, &self.cells, x, y);
        if handled {
            ctx.request_layout();
            win::invalidate(ctx.hwnd);
        }
        handled
    }

    fn on_wheel(&mut self, ctx: &mut Ctx, up: bool) {
        if self.expanded && self.max_scroll > 0 {
            let step = win::sc(30, ctx.dpi);
            self.scroll = (self.scroll + if up { -step } else { step }).clamp(0, self.max_scroll);
            win::invalidate(ctx.hwnd);
        }
    }

    fn on_command(&mut self, ctx: &mut Ctx, id: usize, code: usize) {
        if id == ID_OK {
            self.finish_rename(ctx);
        } else if id == ID_EDIT && code == EN_KILLFOCUS {
            self.finish_rename(ctx);
        }
    }

    fn on_layout(&mut self, ctx: &mut Ctx) {
        self.layout_rename(ctx);
    }

    fn desired_height(&self, cfg: &WidgetConfig) -> Option<i32> {
        if !self.expanded {
            return Some(120);
        }
        let items: Vec<AppItem> = cfg.opt_items("items");
        let rows = ((items.len() + 1) / 2) as i32;
        // 36 (шапка) + строки + 16 (нижний отступ), но не меньше свёрнутой.
        Some((HDR + rows * ROW + 16).max(120))
    }

    fn menu_items(&mut self, _ctx: &mut Ctx) -> Vec<(usize, String, bool)> {
        vec![
            (MENU_ADD, "Добавить приложение…".into(), false),
            (MENU_RENAME, "Переименовать…".into(), false),
        ]
    }

    fn on_menu(&mut self, ctx: &mut Ctx, id: usize) {
        match id {
            MENU_ADD => {
                add_app(ctx);
                if self.expanded {
                    ctx.request_layout();
                }
            }
            MENU_RENAME => self.start_rename(ctx),
            _ => {}
        }
    }

    fn on_destroy(&mut self, _ctx: &mut Ctx) {
        let host = self.host;
        let edit = self.edit;
        let btn = self.btn;
        self.host = HWND(std::ptr::null_mut());
        self.edit = HWND(std::ptr::null_mut());
        self.btn = HWND(std::ptr::null_mut());
        unsafe {
            if !host.0.is_null() {
                let _ = DestroyWindow(host);
            } else {
                if !edit.0.is_null() {
                    let _ = DestroyWindow(edit);
                }
                if !btn.0.is_null() {
                    let _ = DestroyWindow(btn);
                }
            }
        }
    }
}
