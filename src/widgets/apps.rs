//! Виджет «Приложения»: сетка плиток для быстрого запуска программ.
//! ЛКМ — запустить, ПКМ по плитке — убрать, колесо — прокрутка.
//! Меню виджета: «Добавить приложение…».

use std::path::Path;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_RIGHT, DT_SINGLELINE, DT_VCENTER,
};
use windows::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu};

use crate::config::AppItem;
use crate::registry::{Ctx, WidgetHandler};
use crate::win::{self, contains, Painter};

const MENU_ADD: usize = 100;

const HDR: i32 = 36;
const PAD: i32 = 10;
const ROW: i32 = 38;
const TILE: i32 = 30;
const GAP: i32 = 8;

pub struct Apps {
    cells: Vec<(RECT, usize)>,
    scroll: i32,
    max_scroll: i32,
}

impl Apps {
    pub fn new() -> Box<dyn WidgetHandler> {
        Box::new(Apps {
            cells: Vec::new(),
            scroll: 0,
            max_scroll: 0,
        })
    }
}

/// Имя приложения из полного пути: файл без каталога и расширения.
pub fn app_name(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Приложение".to_string())
}

/// Первая буква имени (заглавная) для плитки.
pub fn first_letter(name: &str) -> String {
    name.chars()
        .next()
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_else(|| "?".to_string())
}

/// Геометрия ячейки сетки в 2 колонки: (ячейка для хита, плитка, текст).
pub fn cell_rects(
    rc: &RECT,
    dpi: u32,
    top: i32,
    w: i32,
    i: usize,
    scroll: i32,
) -> (RECT, RECT, RECT) {
    let pad = win::sc(PAD, dpi);
    let gap = win::sc(GAP, dpi);
    let row_h = win::sc(ROW, dpi);
    let tile = win::sc(TILE, dpi);
    let col_w = (w - pad * 2 - gap) / 2;
    let col = (i % 2) as i32;
    let row = (i / 2) as i32;
    let x = rc.left + pad + col * (col_w + gap);
    let y = top + row * row_h - scroll;
    let cell = win::rect(x, y, col_w, row_h);
    let rc_tile = win::rect(x, y + (row_h - tile) / 2, tile, tile);
    let name_x = rc_tile.right + win::sc(8, dpi);
    let name_w = (x + col_w - name_x).max(0);
    let rc_name = win::rect(name_x, y, name_w, row_h);
    (cell, rc_tile, rc_name)
}

/// Нарисовать сетку плиток и вернуть (хиты, max_scroll).
pub fn paint_grid(
    p: &Painter,
    rc: &RECT,
    dpi: u32,
    top: i32,
    bottom: i32,
    bg: u32,
    items: &[AppItem],
    scroll: &mut i32,
    cells: &mut Vec<(RECT, usize)>,
) -> i32 {
    let fg = win::text_of(bg);
    let dim = win::dim_of(bg);
    let w = rc.right - rc.left;

    cells.clear();
    let row_h = win::sc(ROW, dpi);
    let rows = ((items.len() + 1) / 2) as i32;
    let total = rows * row_h;
    let max_scroll = (total - (bottom - top)).max(0);
    *scroll = (*scroll).clamp(0, max_scroll);

    if items.is_empty() {
        p.text(
            &win::rect(rc.left + p.sc(10), top, w - p.sc(20), bottom - top),
            "ПКМ — добавить приложение",
            10,
            false,
            dim,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        return max_scroll;
    }

    let cur = *scroll;
    for (i, item) in items.iter().enumerate() {
        let (cell, tile, name_rc) = cell_rects(rc, dpi, top, w, i, cur);
        if cell.bottom < top || cell.top > bottom {
            continue; // вне видимой области
        }
        cells.push((cell, i));
        let color = win::tile_color(&item.name);
        p.fill_rounded(&tile, color, 8);
        p.text(
            &tile,
            &first_letter(&item.name),
            13,
            true,
            win::DARK_TEXT,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        p.text(
            &name_rc,
            &item.name,
            10,
            false,
            fg,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
    }

    if max_scroll > 0 && total > 0 {
        let vis = (bottom - top).max(1);
        let thumb_h = (vis * vis / total).max(row_h / 2).min(vis);
        let thumb_y = top + cur * (vis - thumb_h) / max_scroll.max(1);
        p.fill(
            &win::rect(rc.left + w - p.sc(4), thumb_y, p.sc(2), thumb_h),
            win::blend(bg, fg, 0.40),
        );
    }
    max_scroll
}

/// ПКМ по плитке: меню «Убрать «имя»». Возвращает true, если плитка накрыта.
pub fn remove_menu(ctx: &mut Ctx, cells: &[(RECT, usize)], x: i32, y: i32) -> bool {
    let hit = cells
        .iter()
        .find(|(rc, _)| contains(rc, x, y))
        .map(|(_, i)| *i);
    let Some(i) = hit else { return false };
    let items: Vec<AppItem> = ctx.cfg.opt_items("items");
    let Some(item) = items.get(i) else { return true };
    let label = format!("Убрать «{}»", item.name);
    let menu = unsafe { CreatePopupMenu() }.unwrap_or_default();
    win::append_menu(menu, 1, &label, false);
    let (mx, my) = win::cursor_pos();
    let cmd = win::track_menu(ctx.hwnd, menu, mx, my);
    unsafe {
        let _ = DestroyMenu(menu);
    }
    if cmd == 1 {
        let mut items: Vec<AppItem> = ctx.cfg.opt_items("items");
        if items.len() > i {
            items.remove(i);
            ctx.cfg.set_items("items", &items);
            ctx.save();
        }
        win::invalidate(ctx.hwnd);
    }
    true
}

/// Добавить приложение через диалог выбора файла.
pub fn add_app(ctx: &mut Ctx) {
    let Some(path) = win::pick_file(ctx.hwnd) else {
        return;
    };
    let name = app_name(&path);
    let mut items: Vec<AppItem> = ctx.cfg.opt_items("items");
    items.push(AppItem { name, path });
    ctx.cfg.set_items("items", &items);
    ctx.save();
    win::invalidate(ctx.hwnd);
}

impl WidgetHandler for Apps {
    fn on_paint(&mut self, ctx: &mut Ctx, p: &Painter, rc: &RECT) {
        let bg = ctx.cfg.color;
        let fg = win::text_of(bg);
        let dim = win::dim_of(bg);
        let w = rc.right - rc.left;
        let items: Vec<AppItem> = ctx.cfg.opt_items("items");

        p.fill(rc, bg);

        // заголовок + счётчик (эталон: ширина w−104, правый край счётчика w−40)
        p.text(
            &win::rect(rc.left + p.sc(12), rc.top + p.sc(10), w - p.sc(104), p.sc(20)),
            "Приложения",
            12,
            true,
            fg,
            DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        let counter = items.len().to_string();
        p.text(
            &win::rect(rc.left + w - p.sc(96), rc.top + p.sc(10), p.sc(56), p.sc(20)),
            &counter,
            10,
            false,
            dim,
            DT_RIGHT | DT_SINGLELINE,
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
        remove_menu(ctx, &self.cells, x, y)
    }

    fn on_wheel(&mut self, ctx: &mut Ctx, up: bool) {
        if self.max_scroll > 0 {
            let step = win::sc(30, ctx.dpi);
            self.scroll = (self.scroll + if up { -step } else { step }).clamp(0, self.max_scroll);
            win::invalidate(ctx.hwnd);
        }
    }

    fn menu_items(&mut self, _ctx: &mut Ctx) -> Vec<(usize, String, bool)> {
        vec![(MENU_ADD, "Добавить приложение…".into(), false)]
    }

    fn on_menu(&mut self, ctx: &mut Ctx, id: usize) {
        if id == MENU_ADD {
            add_app(ctx);
        }
    }
}
