//! Виджет «Календарь»: месяц, навигация ‹ ›, «сегодня» — акцентным цветом.

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_CENTER, DT_END_ELLIPSIS, DT_SINGLELINE, DT_VCENTER,
};

use crate::registry::{Ctx, WidgetHandler};
use crate::win::{self, Painter, contains};

const MONTHS: [&str; 12] = [
    "Январь",
    "Февраль",
    "Март",
    "Апрель",
    "Май",
    "Июнь",
    "Июль",
    "Август",
    "Сентябрь",
    "Октябрь",
    "Ноябрь",
    "Декабрь",
];

const WDAYS: [&str; 7] = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"];

const MENU_TODAY: usize = 100;

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// День недели (0 = понедельник) по григорианскому календарю.
fn weekday(y: i32, m: u32, d: u32) -> u32 {
    // Алгоритм Говарда Хиннанта: количество дней от 1970-01-01.
    let y = y as i64;
    let m = m as i64;
    let d = d as i64;
    let yy = if m <= 2 { y - 1 } else { y };
    let era = if yy >= 0 { yy } else { yy - 399 } / 400;
    let yoe = yy - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    // 1970-01-01 — четверг: смещение +3 (Пн=0).
    ((days + 3) % 7).rem_euclid(7) as u32
}

pub struct Calendar {
    year: i32,
    month: u32, // 1..12
    selected: u32,
    rc_prev: RECT,
    rc_next: RECT,
    cells: Vec<RECT>,
}

impl Calendar {
    pub fn new() -> Box<dyn WidgetHandler> {
        let t = win::now();
        Box::new(Calendar {
            year: t.y,
            month: t.mo,
            selected: t.d,
            rc_prev: RECT::default(),
            rc_next: RECT::default(),
            cells: Vec::new(),
        })
    }

    fn shift_month(&mut self, delta: i32) {
        let m = self.month as i32 + delta;
        if m < 1 {
            self.month = 12;
            self.year -= 1;
        } else if m > 12 {
            self.month = 1;
            self.year += 1;
        } else {
            self.month = m as u32;
        }
        let dim = days_in_month(self.year, self.month);
        if self.selected > dim {
            self.selected = dim;
        }
    }
}

impl WidgetHandler for Calendar {
    fn on_paint(&mut self, ctx: &mut Ctx, p: &Painter, rc: &RECT) {
        let bg = ctx.cfg.color;
        let fg = win::text_of(bg);
        let dim = win::dim_of(bg);

        p.fill(rc, bg);

        let w = rc.right - rc.left;

        // ---- заголовок: ‹ Декабрь 2026 › ----
        // Заголовок: 12 pt/600, top+10, высота 20 — как у остальных карточек.
        // Стрелки 30×26 выровнены по центру заголовка (top+7 + 13 = top+20).
        let hdr = p.sc(40);
        self.rc_prev = win::rect(rc.left + p.sc(8), rc.top + p.sc(7), p.sc(30), p.sc(26));
        // Правее оставляем место под «×» панели (верхний правый угол 22×22).
        self.rc_next = win::rect(rc.right - p.sc(60), rc.top + p.sc(7), p.sc(30), p.sc(26));
        p.text(
            &self.rc_prev,
            "‹",
            16,
            true,
            dim,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        p.text(
            &self.rc_next,
            "›",
            16,
            true,
            dim,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        let title = format!("{} {}", MONTHS[(self.month - 1) as usize % 12], self.year);
        p.text(
            &win::rect(rc.left + p.sc(40), rc.top + p.sc(10), w - p.sc(100), p.sc(20)),
            &title,
            12,
            true,
            fg,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        // ---- дни недели ----
        let mut y = rc.top + hdr;
        let left = rc.left + p.sc(10);
        let grid_w = w - p.sc(20);
        let cw = grid_w / 7;
        for (i, wd) in WDAYS.iter().enumerate() {
            p.text(
                &win::rect(left + i as i32 * cw, y, cw, p.sc(16)),
                wd,
                9,
                false,
                dim,
                DT_CENTER | DT_SINGLELINE,
            );
        }

        // ---- сетка дней ----
        y += p.sc(22);
        let rh = (rc.bottom - rc.top - hdr - p.sc(22)) / 6;
        let dim_days = days_in_month(self.year, self.month);
        let first = weekday(self.year, self.month, 1);
        let today = win::now();

        self.cells.clear();
        for d in 0..dim_days {
            let col = (first + d) as i32;
            let row = col / 7;
            let cell = win::rect(
                left + (col % 7) * cw + p.sc(1),
                y + row * rh + p.sc(1),
                cw - p.sc(2),
                rh - p.sc(2),
            );
            let day = d + 1;
            let is_today = today.y == self.year && today.mo == self.month && today.d == day;
            let is_sel = self.selected == day;
            // Выбранный (не сегодня): скруглённое кольцо 2 лог. ед. — внешний
            // прямоугольник ACCENT и внутренний цветом карточки.
            if is_sel && !is_today {
                let ring = p.sc(2);
                p.fill_rounded(&cell, win::ACCENT, 6);
                let inner = win::rect(
                    cell.left + ring,
                    cell.top + ring,
                    (cell.right - cell.left - ring * 2).max(0),
                    (cell.bottom - cell.top - ring * 2).max(0),
                );
                p.fill_rounded(&inner, bg, 4);
            }
            // «Сегодня» рисуется поверх кольца (если день одновременно выбран).
            if is_today {
                p.fill_rounded(&cell, win::ACCENT, 6);
            }
            // Текст выбранного дня — semibold цветом основного текста (fg):
            // контраст ACCENT на CARD_BG 4.28:1 ниже 4.5:1 для мелкого текста.
            p.text(
                &cell,
                &day.to_string(),
                10,
                is_today || is_sel,
                if is_today { win::DARK_TEXT } else { fg },
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            self.cells.push(cell);
        }
    }

    fn on_click(&mut self, ctx: &mut Ctx, x: i32, y: i32) {
        if contains(&self.rc_prev, x, y) {
            self.shift_month(-1);
        } else if contains(&self.rc_next, x, y) {
            self.shift_month(1);
        } else {
            let mut hit = false;
            for (i, rc) in self.cells.iter().enumerate() {
                if contains(rc, x, y) {
                    self.selected = i as u32 + 1;
                    hit = true;
                    break;
                }
            }
            if !hit {
                return; // клик по фону — без изменений (но перетаскивание уже отработано)
            }
        }
        win::invalidate(ctx.hwnd);
    }

    fn menu_items(&mut self, _ctx: &mut Ctx) -> Vec<(usize, String, bool)> {
        vec![(MENU_TODAY, "Текущий месяц".into(), false)]
    }

    fn on_menu(&mut self, ctx: &mut Ctx, id: usize) {
        if id == MENU_TODAY {
            let t = win::now();
            self.year = t.y;
            self.month = t.mo;
            self.selected = t.d;
            win::invalidate(ctx.hwnd);
        }
    }
}
