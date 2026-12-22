//! Окно «Диспетчер виджетов»: добавление, закрытие и настройка виджетов.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, ScreenToClient, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE,
    DT_VCENTER, DT_WORDBREAK, PAINTSTRUCT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, DefWindowProcW, DestroyMenu, DestroyWindow, GetClientRect, WM_CONTEXTMENU,
    WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_PAINT,
};

use crate::registry;
use crate::win::{self, contains, lp_xy, lp_xy_signed, rect, Painter};

/// Фон диспетчера (тёмный, сплошной).
pub const MANAGER_BG: u32 = 0x1C1C1E;

const HDR: i32 = 48;
const ROW: i32 = 36;
const MARGIN: i32 = 16;
const DANGER: u32 = win::DANGER;

#[derive(Clone)]
pub enum HitWhat {
    /// Клик по строке «добавить виджет такого-то типа».
    AddKind(usize),
    /// Клик по строке активного виджета (ПКМ — меню).
    WidgetRow(u64),
    /// Крестик закрытия виджета.
    CloseWidget(u64),
    /// Крестик закрытия диспетчера.
    CloseButton,
}

pub struct Hit {
    pub rc: RECT,
    pub what: HitWhat,
}

#[derive(Default)]
pub struct ManagerState {
    hits: Vec<Hit>,
    hover: Option<usize>,
}

/// Размер окна диспетчера в единицах 96 DPI.
pub fn manager_size() -> (i32, i32) {
    (380, 560)
}

pub unsafe extern "system" fn manager_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = std::mem::zeroed::<PAINTSTRUCT>();
                let hdc = BeginPaint(hwnd, &mut ps);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let p = Painter {
                    hdc,
                    dpi: win::dpi_of(hwnd),
                };
                crate::with_app(|app| paint_manager(app, &p, &rc));
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let (x, y) = lp_xy(lp);
                let changed = crate::with_app(|app| {
                    let crate::App {
                        manager_state: st, ..
                    } = app;
                    let hov = st.hits.iter().position(|h| contains(&h.rc, x, y));
                    let changed = st.hover != hov;
                    st.hover = hov;
                    changed
                });
                if changed {
                    win::invalidate(hwnd);
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = lp_xy(lp);
                let what = crate::with_app(|app| {
                    let crate::App {
                        manager_state: st, ..
                    } = app;
                    st.hits
                        .iter()
                        .find(|h| contains(&h.rc, x, y))
                        .map(|h| h.what.clone())
                });
                match what {
                    Some(HitWhat::AddKind(i)) => {
                        let kinds = registry::registry();
                        if let Some(kind) = kinds.get(i) {
                            crate::add_widget(kind);
                        }
                        win::invalidate(hwnd);
                    }
                    Some(HitWhat::CloseWidget(id)) => {
                        // Закрытие — удаление карточки из панели (окна у виджета нет).
                        crate::remove_widget(id);
                        win::invalidate(hwnd);
                    }
                    Some(HitWhat::CloseButton) => {
                        let _ = DestroyWindow(hwnd);
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_CONTEXTMENU => {
                let (sx, sy) = lp_xy_signed(lp);
                let mut pt = POINT { x: sx, y: sy };
                let _ = ScreenToClient(hwnd, &mut pt);
                let target = crate::with_app(|app| {
                    let crate::App {
                        manager_state: st, ..
                    } = app;
                    st.hits
                        .iter()
                        .find(|h| contains(&h.rc, pt.x, pt.y))
                        .and_then(|h| match &h.what {
                            HitWhat::WidgetRow(id) => Some(*id),
                            _ => None,
                        })
                });
                if let Some(id) = target {
                    show_widget_menu(hwnd, id, sx, sy);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                crate::with_app(|app| app.on_manager_destroyed(hwnd));
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Меню активного виджета, вызванное из диспетчера.
unsafe fn show_widget_menu(owner: HWND, id: u64, sx: i32, sy: i32) {
    unsafe {
        let color = match crate::with_app(|app| {
            app.widgets.iter().find_map(|w| {
                w.try_borrow()
                    .ok()
                    .filter(|i| i.cfg.id == id)
                    .map(|i| i.cfg.color)
            })
        }) {
            Some(c) => c,
            None => return,
        };

        let menu = CreatePopupMenu().unwrap_or_default();
        win::append_menu(menu, 1, "Цвет фона…", false);
        win::append_sep(menu);
        win::append_menu(menu, 9, "Закрыть виджет", false);

        let cmd = win::track_menu(owner, menu, sx, sy);
        let _ = DestroyMenu(menu);

        match cmd {
            1 => {
                if let Some(rgb) = win::pick_color(owner, color) {
                    crate::with_app(|app| app.set_widget_color(id, rgb));
                    if let Some(p) = crate::with_app(|app| app.panel) {
                        win::invalidate(p);
                    }
                    win::invalidate(owner);
                }
            }
            9 => {
                crate::remove_widget(id);
                win::invalidate(owner);
            }
            _ => {}
        }
    }
}

fn paint_manager(app: &mut crate::App, p: &Painter, rc: &RECT) {
    let crate::App {
        manager_state: st,
        widgets,
        ..
    } = app;
    let st = &mut *st;
    let widgets = &*widgets;
    st.hits.clear();

    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    let fg = win::text_of(MANAGER_BG);
    let dim = win::dim_of(MANAGER_BG);
    let hoverc = win::hover_of(MANAGER_BG);

    p.fill(rc, MANAGER_BG);

    let mut idx = 0usize;

    // ---- заголовок ----
    p.text(
        &rect(p.sc(MARGIN), p.sc(10), w - p.sc(90), p.sc(28)),
        "Desktop App — виджеты",
        13,
        true,
        fg,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );
    let close = rect(w - p.sc(44), p.sc(8), p.sc(36), p.sc(32));
    if st.hover == Some(idx) {
        p.fill_rounded(&close, DANGER, 8);
    }
    p.text(
        &close,
        "×",
        13,
        false,
        if st.hover == Some(idx) { 0xFFFFFF } else { dim },
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    st.hits.push(Hit {
        rc: close,
        what: HitWhat::CloseButton,
    });
    idx += 1;

    // ---- доступные типы виджетов ----
    let mut y = p.sc(HDR);
    p.text(
        &rect(p.sc(MARGIN), y, w, p.sc(16)),
        "ДОБАВИТЬ",
        9,
        false,
        dim,
        DT_LEFT | DT_SINGLELINE,
    );
    y += p.sc(24);
    for (i, kind) in registry::registry().iter().enumerate() {
        let row = rect(0, y, w, p.sc(ROW));
        if st.hover == Some(idx) {
            p.fill(&row, hoverc);
        }
        // «+» 16×16 r5: скруглённый акцент вместо квадрата.
        let plus = rect(p.sc(MARGIN), y + p.sc(10), p.sc(16), p.sc(16));
        p.fill_rounded(&plus, win::ACCENT, 5);
        p.text(
            &plus,
            "+",
            10,
            true,
            win::DARK_TEXT,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        p.text(
            &rect(p.sc(MARGIN) + p.sc(28), y, w - p.sc(80), p.sc(ROW)),
            &format!("{}  ·  {}", kind.title, kind.hint),
            11,
            false,
            fg,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        st.hits.push(Hit {
            rc: row,
            what: HitWhat::AddKind(i),
        });
        idx += 1;
        y += p.sc(ROW);
    }

    // ---- активные виджеты ----
    y += p.sc(10);
    p.text(
        &rect(p.sc(MARGIN), y, w, p.sc(16)),
        "АКТИВНЫЕ",
        9,
        false,
        dim,
        DT_LEFT | DT_SINGLELINE,
    );
    y += p.sc(24);
    if widgets.is_empty() {
        p.text(
            &rect(p.sc(MARGIN), y, w - p.sc(32), p.sc(40)),
            "Пока нет виджетов — добавь сверху",
            10,
            false,
            dim,
            DT_LEFT | DT_WORDBREAK,
        );
    }
    for (wi, inst) in widgets.iter().enumerate() {
        let i = match inst.try_borrow() {
            Ok(i) => i,
            Err(_) => {
                // Виджет занят модальным меню/диалогом — пропускаем строку,
                // как панель пропускает занятую карточку при отрисовке.
                y += p.sc(ROW);
                idx += 2;
                continue;
            }
        };
        let row = rect(0, y, w, p.sc(ROW));
        let boxrc = rect(
            w - p.sc(40),
            y + (p.sc(ROW) - p.sc(28)) / 2,
            p.sc(30),
            p.sc(28),
        );
        let box_hover = st.hover == Some(idx);
        let row_hover = st.hover == Some(idx + 1);
        if row_hover {
            p.fill(&row, hoverc);
        }
        // Свотч 14×14 r4: скруглённый образец цвета.
        let swatch = rect(
            p.sc(MARGIN),
            y + (p.sc(ROW) - p.sc(14)) / 2,
            p.sc(14),
            p.sc(14),
        );
        p.fill_rounded(&swatch, i.cfg.color, 4);
        p.text(
            &rect(p.sc(MARGIN) + p.sc(24), y, w - p.sc(110), p.sc(ROW)),
            &format!("{}  ·  карточка №{}", i.kind.title, wi + 1),
            11,
            false,
            fg,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        // Hover-«×» — белый крестик на DANGER (единое решение с панелью),
        // видимый круг 18×18 r9 внутри зоны нажатия 30×28.
        if box_hover {
            let diam = p.sc(18);
            let cx = (boxrc.left + boxrc.right) / 2;
            let cy = (boxrc.top + boxrc.bottom) / 2;
            let circle = rect(cx - diam / 2, cy - diam / 2, diam, diam);
            p.fill_rounded(&circle, DANGER, 9);
            p.text(
                &circle,
                "×",
                11,
                true,
                0xFFFFFF,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        } else {
            p.text(
                &boxrc,
                "×",
                11,
                false,
                dim,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }
        // «×» регистрируется раньше строки — он важнее при поиске хита.
        st.hits.push(Hit {
            rc: boxrc,
            what: HitWhat::CloseWidget(i.cfg.id),
        });
        st.hits.push(Hit {
            rc: row,
            what: HitWhat::WidgetRow(i.cfg.id),
        });
        idx += 2;
        y += p.sc(ROW);
    }

    // ---- подсказка ----
    p.fill(
        &rect(0, h - p.sc(32), w, p.sc(32)),
        win::blend(MANAGER_BG, win::DARK_TEXT, 0.3),
    );
    p.text(
        &rect(p.sc(MARGIN), h - p.sc(32), w - p.sc(32), p.sc(32)),
        "ЛКМ — добавить / закрыть · ПКМ — меню · трей — скрыть панель",
        9,
        false,
        dim,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
}
