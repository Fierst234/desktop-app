//! Виджет «Часы»: время крупно, дата снизу.
//! Клик — переключить секунды. Меню: секунды, дата.

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::registry::{Ctx, WidgetHandler};
use crate::win::{self, Painter};

pub struct Clock;

impl Clock {
    pub fn new() -> Box<dyn WidgetHandler> {
        Box::new(Clock)
    }
}

const MENU_SECONDS: usize = 100;
const MENU_DATE: usize = 101;

const WDAYS: [&str; 7] = [
    "понедельник",
    "вторник",
    "среда",
    "четверг",
    "пятница",
    "суббота",
    "воскресенье",
];

const MONTHS: [&str; 12] = [
    "января",
    "февраля",
    "марта",
    "апреля",
    "мая",
    "июня",
    "июля",
    "августа",
    "сентября",
    "октября",
    "ноября",
    "декабря",
];

impl WidgetHandler for Clock {
    fn on_paint(&mut self, ctx: &mut Ctx, p: &Painter, rc: &RECT) {
        let t = win::now();
        let bg = ctx.cfg.color;
        let fg = win::text_of(bg);

        p.fill(rc, bg);

        // Блок времени и даты центрируется по вертикали в карточке.
        let has_date = ctx.cfg.opt_bool("date");
        let h = rc.bottom - rc.top;
        let block_h = p.sc(if has_date { 70 } else { 48 });
        let y0 = rc.top + ((h - block_h) / 2).max(p.sc(4));

        let seconds = ctx.cfg.opt_bool("seconds");
        let s = if seconds {
            format!("{:02}:{:02}:{:02}", t.h, t.mi, t.s)
        } else {
            format!("{:02}:{:02}", t.h, t.mi)
        };
        // Горизонтальный инсет 10 — боксы не упираются в скруглённые края.
        let box_x = rc.left + p.sc(10);
        let box_w = (rc.right - rc.left - p.sc(20)).max(0);
        let rc_time = win::rect(box_x, y0, box_w, p.sc(48));
        p.text(
            &rc_time,
            &s,
            34,
            true,
            fg,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );

        if has_date {
            let d = format!(
                "{}, {} {}",
                WDAYS[t.wd as usize],
                t.d,
                MONTHS[(t.mo as usize - 1) % 12]
            );
            let rc_date = win::rect(box_x, y0 + p.sc(52), box_w, p.sc(18));
            p.text(
                &rc_date,
                &d,
                10,
                false,
                win::dim_of(bg),
                DT_CENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
        }
    }

    fn on_click(&mut self, ctx: &mut Ctx, _x: i32, _y: i32) {
        let s = !ctx.cfg.opt_bool("seconds");
        ctx.cfg.set_bool("seconds", s);
        ctx.save();
        win::invalidate(ctx.hwnd);
    }

    fn menu_items(&mut self, ctx: &mut Ctx) -> Vec<(usize, String, bool)> {
        let s = ctx.cfg.opt_bool("seconds");
        let d = ctx.cfg.opt_bool("date");
        vec![
            (MENU_SECONDS, "Показывать секунды".into(), s),
            (MENU_DATE, "Показывать дату".into(), d),
        ]
    }

    fn on_menu(&mut self, ctx: &mut Ctx, id: usize) {
        match id {
            MENU_SECONDS => {
                let v = !ctx.cfg.opt_bool("seconds");
                ctx.cfg.set_bool("seconds", v);
                ctx.save();
                win::invalidate(ctx.hwnd);
            }
            MENU_DATE => {
                let v = !ctx.cfg.opt_bool("date");
                ctx.cfg.set_bool("date", v);
                ctx.save();
                win::invalidate(ctx.hwnd);
            }
            _ => {}
        }
    }
}
