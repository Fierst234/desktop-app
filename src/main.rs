//! Desktop App — минималистичные виджеты для рабочего стола Windows.
//!
//! Архитектура:
//! - [`App`] — глобальное состояние: виджеты, панель, трей, диспетчер;
//! - все виджеты — карточки внутри единой закреплённой полупрозрачной панели
//!   класса `DESKTOPAPP_PANEL`; логика виджета — реализация трейта
//!   [`registry::WidgetHandler`];
//! - [`registry`] — список типов виджетов (точка расширения);
//! - [`manager`] — окно «Диспетчер виджетов»;
//! - [`config`] — сохранение в %APPDATA%\desktop-app\config.json.
//!
//! ВАЖНО для агентов: никогда не вызывай `DestroyWindow`/`ShowWindow` внутри
//! borrow `App` (внутри `with_app`) — синхронно доставленные сообщения снова
//! вызывают `with_app` и это приведёт к панике RefCell. Сначала собери HWND,
//! отпусти borrow, потом разрушай. Обработчики виджетов вызываются без
//! удерживаемого borrow `App` (через `Rc<RefCell<WidgetInstance>>`), причём
//! панель использует `try_borrow_mut` — занятые модальным меню/диалогом
//! виджеты пропускаются при перерисовке и таймере.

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
    CreateDIBSection, DeleteDC, DIB_RGB_COLORS, DT_CENTER, DT_SINGLELINE, DT_VCENTER, HDC,
    PAINTSTRUCT,
};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, WM_MOUSELEAVE};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use registry::{Ctx, WidgetHandler, WidgetKind};

const PANEL_CLASS: &str = "DESKTOPAPP_PANEL";
const MANAGER_CLASS: &str = "DESKTOPAPP_MANAGER";
const TRAY_CLASS: &str = "DESKTOPAPP_TRAY";
const WM_APP_TRAY: u32 = 0x8000; // WM_APP
const TRAY_ID: u32 = 1;

// Идентификаторы стандартных пунктов меню карточки.
const MENU_COLOR: i32 = 1;
const MENU_CLOSE: i32 = 9;

// Диапазон id дочерних контролов одного виджета.
const CTRL_BASE0: usize = 1000;
const CTRL_SLOT: usize = 100;
const CTRL_BASE_MAX: usize = 64000;

// ---- раскладка карточек (логические единицы 96 DPI) ----
const LAYOUT_MARGIN: i32 = 20;
const LAYOUT_TOP: i32 = 32;
const LAYOUT_GAP: i32 = 14;
const CARD_MIN_W: i32 = 180;
const COLS_MAX: i32 = 6;

// Уведомления EDIT о получении/потере фокуса (WM_COMMAND, старшее слово).
const EN_SETFOCUS: usize = 0x0100;
const EN_KILLFOCUS: usize = 0x0200;

// ---- анимации карточек ----
const TIMER_TICK: usize = 1;
const TIMER_ANIM: usize = 2;
const ANIM_TIMER_MS: u32 = 15;
const ANIM_DURATION: f32 = 0.28;
const GHOST_DURATION: f32 = 0.22;
const APPEAR_SCALE: f32 = 0.65;

// ---------------------------------------------------------------- App

pub struct WidgetInstance {
    pub kind: &'static WidgetKind,
    pub cfg: config::WidgetConfig,
    pub handler: Box<dyn WidgetHandler>,
    /// База id дочерних контролов виджета.
    pub ctrl_base: usize,
}

/// Ссылка на виджет. `id` лежит рядом с `RefCell`, чтобы проверять
/// существование/занятость виджета без borrow (у занятого виджета
/// `try_borrow`/`try_borrow_mut` не проходят).
pub struct WidgetRef {
    pub id: u64,
    inst: RefCell<WidgetInstance>,
}

impl WidgetRef {
    pub fn try_borrow(&self) -> Result<std::cell::Ref<'_, WidgetInstance>, std::cell::BorrowError> {
        self.inst.try_borrow()
    }

    pub fn try_borrow_mut(
        &self,
    ) -> Result<std::cell::RefMut<'_, WidgetInstance>, std::cell::BorrowMutError> {
        self.inst.try_borrow_mut()
    }
}

/// Анимация живой карточки: `current` — презентационное значение (то, что рисуется),
/// `start` — откуда стартовали, `target` — куда едем, `t` — прогресс 0..1.
#[derive(Clone, Copy)]
pub struct CardAnim {
    pub id: u64,
    pub start: RECT,
    pub current: RECT,
    pub target: RECT,
    pub t: f32,
}

/// «Призрак» удалённой карточки: уменьшается и исчезает, без хит-теста.
#[derive(Clone, Copy)]
pub struct Ghost {
    pub start: RECT,
    pub current: RECT,
    pub target: RECT,
    pub t: f32,
    pub color: u32,
}

pub struct PanelState {
    pub dpi: u32,
    /// Раскладка: (id виджета, прямоугольник карточки в клиентских координатах панели).
    pub cards: Vec<(u64, RECT)>,
    pub hover: Option<u64>,
    pub hover_pos: (i32, i32),
    pub hover_close: bool,
    /// Акрил/стекло включился (иначе панель заливает фон сплошным цветом).
    pub acrylic: bool,
    pub rmenu_done: bool,
    pub rmenu_target: Option<u64>,
    /// Панель временно поднята для ввода текста (фокус в EDIT).
    pub input_active: bool,
    /// Курсор над кнопкой настроек (шестерёнка в левом верхнем углу).
    pub hover_settings: bool,
    /// Активные анимации живых карточек.
    pub anims: Vec<CardAnim>,
    /// Анимации исчезновения удалённых карточек.
    pub ghosts: Vec<Ghost>,
    /// Таймер анимаций (id 2) запущен.
    pub anim_running: bool,
    /// Анимации раскладки разрешены (после первичного восстановления).
    pub anim_ready: bool,
    /// Отложенные удаления: виджеты, чьё удаление запрошено, пока они были
    /// заняты модальным меню/диалогом. Докручиваются в `flush_pending_removals`.
    pub pending_removals: Vec<u64>,
}

impl Default for PanelState {
    fn default() -> Self {
        Self {
            dpi: 96,
            cards: Vec::new(),
            hover: None,
            hover_pos: (0, 0),
            hover_close: false,
            acrylic: false,
            rmenu_done: false,
            rmenu_target: None,
            input_active: false,
            hover_settings: false,
            anims: Vec::new(),
            ghosts: Vec::new(),
            anim_running: false,
            anim_ready: false,
            pending_removals: Vec::new(),
        }
    }
}

pub struct App {
    pub hinst: HINSTANCE,
    pub tray_hwnd: HWND,
    pub icon: HICON,
    pub manager: Option<HWND>,
    pub manager_state: manager::ManagerState,
    pub panel: Option<HWND>,
    pub panel_state: PanelState,
    pub panel_cfg: config::PanelConfig,
    pub widgets: Vec<Rc<WidgetRef>>,
    pub next_id: u64,
    pub next_ctrl_base: usize,
    /// Запись конфига отложена: один из виджетов занят модальным меню/диалогом.
    pub save_pending: bool,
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

/// Дописать отложенный конфиг, когда занятый виджет освободился.
pub fn flush_pending_save() {
    let pending = with_app(|app| app.save_pending);
    if pending {
        save_app();
    }
}

impl App {
    pub fn save(&mut self) {
        // Занятый виджет (модальное меню/диалог) нельзя биндить без риска паники
        // RefCell; откладываем запись до возврата из его обработчика.
        let mut widgets = Vec::with_capacity(self.widgets.len());
        for w in &self.widgets {
            match w.try_borrow() {
                Ok(i) => widgets.push(i.cfg.clone()),
                Err(_) => {
                    self.save_pending = true;
                    return;
                }
            }
        }
        self.save_pending = false;
        let cfg = config::AppConfig {
            widgets,
            next_id: self.next_id,
            panel: self.panel_cfg.clone(),
        };
        config::save(&cfg);
    }

    /// Добавить экземпляр виджета в список (без раскладки и on_create).
    fn push_widget(
        &mut self,
        kind: &'static WidgetKind,
        cfg: config::WidgetConfig,
    ) -> u64 {
        let id = cfg.id;
        let base = self.next_ctrl_base;
        self.next_ctrl_base += CTRL_SLOT;
        if self.next_ctrl_base >= CTRL_BASE_MAX {
            self.next_ctrl_base = CTRL_BASE0;
        }
        self.widgets.push(Rc::new(WidgetRef {
            id,
            inst: RefCell::new(WidgetInstance {
                kind,
                cfg,
                handler: (kind.create)(),
                ctrl_base: base,
            }),
        }));
        if self.next_id <= id {
            self.next_id = id + 1;
        }
        id
    }

    /// Карточка виджета в клиентских координатах панели (целевой прямоугольник).
    pub fn card_of(&self, id: u64) -> Option<RECT> {
        self.panel_state
            .cards
            .iter()
            .find(|(cid, _)| *cid == id)
            .map(|(_, rc)| *rc)
    }

    /// Текущий (анимируемый) прямоугольник карточки.
    pub fn card_current(&self, id: u64) -> Option<RECT> {
        if let Some(a) = self.panel_state.anims.iter().find(|a| a.id == id) {
            return Some(a.current);
        }
        self.card_of(id)
    }

    /// Виджет под точкой (клиентские координаты панели).
    pub fn card_at(&self, x: i32, y: i32) -> Option<u64> {
        self.panel_state
            .cards
            .iter()
            .find(|(_, rc)| win::contains(rc, x, y))
            .map(|(id, _)| *id)
    }

    /// Найти виджет по глобальному id дочернего контрола.
    pub fn route_ctrl(&self, gid: usize) -> Option<(u64, usize)> {
        for w in &self.widgets {
            if let Ok(i) = w.try_borrow() {
                if gid >= i.ctrl_base && gid < i.ctrl_base + CTRL_SLOT {
                    return Some((i.cfg.id, gid - i.ctrl_base));
                }
            }
        }
        None
    }

    /// Пересчитать раскладку карточек (без вызова on_layout).
    fn compute_layout(&mut self) {
        let Some(panel) = self.panel else {
            return;
        };
        let dpi = win::dpi_of(panel).max(96);
        self.panel_state.dpi = dpi;
        let client = win::client_rect(panel);
        let w = (client.right - client.left).max(1);
        let h = (client.bottom - client.top).max(1);

        let n = self.widgets.len();
        let mut ids: Vec<u64> = Vec::with_capacity(n);
        for wref in &self.widgets {
            if let Ok(i) = wref.try_borrow() {
                ids.push(i.cfg.id);
            }
        }

        let mut cards = Vec::with_capacity(ids.len());
        if !ids.is_empty() {
            // Uniform-сетка: все карточки одного размера и всегда в пределах панели.
            let n = ids.len() as i32;
            let w_log = (w as f64) * 96.0 / dpi as f64;
            let cols = (n as f64).sqrt().ceil() as i32;
            let max_cols_w = ((w_log - 2.0 * LAYOUT_MARGIN as f64 + LAYOUT_GAP as f64)
                / (CARD_MIN_W + LAYOUT_GAP) as f64)
                .floor() as i32;
            let cols = cols.min(COLS_MAX).min(max_cols_w).max(1);
            let rows = (n + cols - 1) / cols;

            let margin = win::sc(LAYOUT_MARGIN, dpi);
            let top = win::sc(LAYOUT_TOP, dpi);
            let gap = win::sc(LAYOUT_GAP, dpi);
            let card_w = ((w - 2 * margin - (cols - 1) * gap) / cols).max(1);
            let card_h = ((h - top - margin - (rows - 1) * gap) / rows).max(1);

            for (i, id) in ids.into_iter().enumerate() {
                let col = (i as i32) % cols;
                let row = (i as i32) / cols;
                let x = margin + col * (card_w + gap);
                let y = top + row * (card_h + gap);
                cards.push((id, win::rect(x, y, card_w, card_h)));
            }
        }

        // Анимации: живые карточки едут из текущего presentation-значения в новый
        // target (рестарт с current — прерываемость), новые появляются с 65%.
        if self.panel_state.anim_ready {
            let old_cards = self.panel_state.cards.clone();
            let old_anims = self.panel_state.anims.clone();
            let mut next: Vec<CardAnim> = Vec::new();
            for (id, target) in &cards {
                let prev = old_cards.iter().find(|(cid, _)| cid == id).map(|(_, rc)| *rc);
                let anim = old_anims.iter().find(|a| a.id == *id).copied();
                match (prev, anim) {
                    (Some(_), Some(mut a)) => {
                        if !rect_eq(&a.target, target) {
                            a.start = a.current;
                            a.target = *target;
                            a.t = 0.0;
                        }
                        next.push(a);
                    }
                    (Some(prev), None) => {
                        if !rect_eq(&prev, target) {
                            next.push(CardAnim {
                                id: *id,
                                start: prev,
                                current: prev,
                                target: *target,
                                t: 0.0,
                            });
                        }
                    }
                    (None, _) => {
                        let start = shrink_rect(target, APPEAR_SCALE);
                        next.push(CardAnim {
                            id: *id,
                            start,
                            current: start,
                            target: *target,
                            t: 0.0,
                        });
                    }
                }
            }
            self.panel_state.anims = next;
        } else {
            self.panel_state.anims.clear();
        }
        self.panel_state.cards = cards;
    }

    pub fn set_widget_color(&mut self, id: u64, rgb: u32) {
        for w in &self.widgets {
            if let Ok(mut i) = w.try_borrow_mut() {
                if i.cfg.id == id {
                    i.cfg.color = rgb;
                    break;
                }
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
}

/// Открыть «Диспетчер виджетов» (или поднять уже открытый).
/// Создание окна и SetForegroundWindow выполняются ВНЕ borrow `App`:
/// они синхронно шлют сообщения другим окнам (WM_ACTIVATE панели и т. п.).
pub fn open_manager() {
    let existing = with_app(|app| app.manager);
    if let Some(h) = existing {
        win::show_window(h, true);
        win::foreground(h);
        return;
    }
    let (hinst, mw, mh) = with_app(|app| {
        let (mw, mh) = manager::manager_size();
        (app.hinst, mw, mh)
    });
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
            hinst,
            None,
        )
        .unwrap_or_default()
    };
    if !hwnd.0.is_null() {
        with_app(|app| app.manager = Some(hwnd));
        win::foreground(hwnd);
    }
}

// --------------------------------------------------- панель и виджеты

fn rect_eq(a: &RECT, b: &RECT) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}

fn lerp_rect(a: &RECT, b: &RECT, t: f32) -> RECT {
    let l = |x: i32, y: i32| x + (((y - x) as f32) * t).round() as i32;
    RECT {
        left: l(a.left, b.left),
        top: l(a.top, b.top),
        right: l(a.right, b.right),
        bottom: l(a.bottom, b.bottom),
    }
}

/// Уменьшить прямоугольник вокруг его центра (k — доля размера).
fn shrink_rect(rc: &RECT, k: f32) -> RECT {
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    let nw = ((w as f32) * k).round().max(1.0) as i32;
    let nh = ((h as f32) * k).round().max(1.0) as i32;
    let cx = (rc.left + rc.right) / 2;
    let cy = (rc.top + rc.bottom) / 2;
    let left = cx - nw / 2;
    let top = cy - nh / 2;
    RECT {
        left,
        top,
        right: left + nw,
        bottom: top + nh,
    }
}

/// Сдвинуть прогресс живых карточек и призраков на один тик таймера.
fn advance_anims(st: &mut PanelState) {
    let dt = ANIM_TIMER_MS as f32 / 1000.0;
    st.anims.retain_mut(|a| {
        a.t = (a.t + dt / ANIM_DURATION).min(1.0);
        a.current = lerp_rect(&a.start, &a.target, win::ease_out_cubic(a.t));
        a.t < 1.0
    });
    st.ghosts.retain_mut(|g| {
        g.t = (g.t + dt / GHOST_DURATION).min(1.0);
        g.current = lerp_rect(&g.start, &g.target, win::ease_out_cubic(g.t));
        g.t < 1.0
    });
}

/// Включить таймер анимаций, если есть что анимировать, и выключить по завершении.
fn sync_anim_timer() {
    let (panel, need, running) = with_app(|app| {
        let st = &app.panel_state;
        let need = !st.anims.is_empty() || !st.ghosts.is_empty();
        (app.panel, need, st.anim_running)
    });
    let Some(panel) = panel else {
        return;
    };
    if need && !running {
        win::start_timer(panel, TIMER_ANIM, ANIM_TIMER_MS);
        with_app(|app| app.panel_state.anim_running = true);
    } else if !need && running {
        win::stop_timer(panel, TIMER_ANIM);
        with_app(|app| app.panel_state.anim_running = false);
    }
}

/// Пересчитать раскладку и разослать `on_layout` всем виджетам.
pub fn relayout() {
    with_app(|app| app.compute_layout());
    sync_anim_timer();
    let ids: Vec<u64> = with_app(|app| {
        app.widgets
            .iter()
            .filter_map(|w| w.try_borrow().ok().map(|i| i.cfg.id))
            .collect()
    });
    for id in ids {
        panel_dispatch(id, |ctx, h| h.on_layout(ctx));
    }
    if let Some(p) = with_app(|app| app.panel) {
        win::invalidate(p);
    }
}

/// Диспетчеризация в обработчик виджета без удержания borrow `App`.
/// При `ctx.save()` конфиг сохраняется, при `ctx.request_layout()` — пересчёт.
pub fn panel_dispatch<R>(
    id: u64,
    f: impl FnOnce(&mut Ctx, &mut dyn WidgetHandler) -> R,
) -> Option<R> {
    let inst = with_app(|app| {
        app.widgets
            .iter()
            .find(|w| w.try_borrow().map(|i| i.cfg.id == id).unwrap_or(false))
            .cloned()
    })?;
    let (card, dpi, panel) = with_app(|app| {
        (
            app.card_of(id).unwrap_or_default(),
            app.panel_state.dpi.max(96),
            app.panel.unwrap_or_default(),
        )
    });
    let (result, dirty, need_layout) = {
        let mut w = inst.try_borrow_mut().ok()?;
        let WidgetInstance {
            cfg,
            handler,
            ctrl_base,
            ..
        } = &mut *w;
        let mut ctx = Ctx {
            hwnd: panel,
            dpi,
            cfg,
            card,
            ctrl_base: *ctrl_base,
            dirty: Cell::new(false),
            relayout: Cell::new(false),
        };
        let r = f(&mut ctx, &mut **handler);
        (r, ctx.is_dirty(), ctx.layout_requested())
    };
    if dirty {
        save_app();
    }
    if need_layout {
        relayout();
    }
    flush_pending_save();
    flush_pending_removals();
    Some(result)
}

/// Добавить новый виджет с настройками по умолчанию и показать панель.
pub fn add_widget(kind: &'static WidgetKind) {
    let id = with_app(|app| {
        let id = app.next_id;
        app.next_id += 1;
        let cfg = config::WidgetConfig {
            id,
            kind: kind.id.to_string(),
            x: 0,
            y: 0,
            w: 0,
            h: 0,
            color: kind.color,
            topmost: true,
            options: Default::default(),
        };
        app.push_widget(kind, cfg)
    });
    relayout();
    panel_dispatch(id, |ctx, h| h.on_create(ctx));
    panel_dispatch(id, |ctx, h| h.on_layout(ctx));
    save_app();
    show_panel();
    if let Some(p) = with_app(|app| app.panel) {
        win::invalidate(p);
    }
    if let Some(m) = with_app(|app| app.manager) {
        win::invalidate(m);
    }
}

/// Удалить виджет с панели. Если виджет занят модальным меню/диалогом
/// (`try_borrow_mut` не удался), удаление не теряется, а откладывается:
/// id попадает в `pending_removals` (без дублей) и докручивается на тике
/// панели в `flush_pending_removals`, когда виджет освободится.
pub fn remove_widget(id: u64) {
    enum State {
        Missing,
        Deferred,
        Ready,
    }
    let state = with_app(|app| {
        let Some(w) = app.widgets.iter().find(|w| w.id == id) else {
            return State::Missing;
        };
        if w.try_borrow_mut().is_err() {
            if !app.panel_state.pending_removals.contains(&id) {
                app.panel_state.pending_removals.push(id);
            }
            State::Deferred
        } else {
            State::Ready
        }
    });
    if !matches!(state, State::Ready) {
        return;
    }
    remove_widget_now(id);
}

/// Докрутить отложенные удаления занятых виджетов. Вызывается на тике панели
/// (и в конце `panel_dispatch`): уже удалённые id вычёркиваются, освободившиеся
/// удаляются обычным путём, всё ещё занятые остаются до следующего тика.
pub fn flush_pending_removals() {
    loop {
        let ready: Option<u64> = with_app(|app| {
            if app.panel_state.pending_removals.is_empty() {
                return None;
            }
            let ids: Vec<u64> = app.widgets.iter().map(|w| w.id).collect();
            app.panel_state
                .pending_removals
                .retain(|id| ids.contains(id));
            let next = app
                .panel_state
                .pending_removals
                .iter()
                .copied()
                .find(|&id| {
                    app.widgets
                        .iter()
                        .find(|w| w.id == id)
                        .map(|w| w.try_borrow_mut().is_ok())
                        .unwrap_or(false)
                });
            if let Some(id) = next {
                app.panel_state.pending_removals.retain(|&x| x != id);
            }
            next
        });
        let Some(id) = ready else {
            break;
        };
        remove_widget_now(id);
    }
}

/// Обычное удаление свободного виджета: `on_destroy` (дочерние контролы),
/// ghost-анимация, раскладка и сохранение конфига.
fn remove_widget_now(id: u64) {
    let (inst, card, dpi, panel) = with_app(|app| {
        let pos = app.widgets.iter().position(|w| w.id == id);
        // Ghost стартует с текущего (анимируемого) прямоугольника карточки.
        let card = app.card_current(id).unwrap_or_default();
        let color = pos
            .and_then(|p| app.widgets[p].try_borrow().ok().map(|i| i.cfg.color))
            .unwrap_or(win::CARD_BG);
        let dpi = app.panel_state.dpi.max(96);
        let panel = app.panel;
        let inst = pos.map(|p| app.widgets.remove(p));
        if inst.is_some() {
            app.panel_state.anims.retain(|a| a.id != id);
            app.panel_state.pending_removals.retain(|&x| x != id);
            if card.right > card.left && card.bottom > card.top {
                app.panel_state.ghosts.push(Ghost {
                    start: card,
                    current: card,
                    target: shrink_rect(&card, APPEAR_SCALE),
                    t: 0.0,
                    color,
                });
            }
        }
        (inst, card, dpi, panel)
    });
    let Some(inst) = inst else {
        return;
    };
    {
        let mut w = match inst.try_borrow_mut() {
            Ok(w) => w,
            Err(_) => return,
        };
        let WidgetInstance {
            cfg,
            handler,
            ctrl_base,
            ..
        } = &mut *w;
        let mut ctx = Ctx {
            hwnd: panel.unwrap_or_default(),
            dpi,
            cfg,
            card,
            ctrl_base: *ctrl_base,
            dirty: Cell::new(false),
            relayout: Cell::new(false),
        };
        handler.on_destroy(&mut ctx);
    }
    drop(inst);
    relayout();
    save_app();
    if let Some(p) = panel {
        win::invalidate(p);
    }
    if let Some(m) = with_app(|app| app.manager) {
        win::invalidate(m);
    }
}

/// Скрыть/показать панель (ShowWindow — вне borrow App).
pub fn set_panel_visible(show: bool) {
    let (panel, hidden) = with_app(|app| (app.panel, app.panel_cfg.hidden));
    if let Some(p) = panel {
        if hidden != !show {
            win::show_window(p, show);
            if show {
                win::send_to_bottom(p);
            }
            with_app(|app| {
                app.panel_cfg.hidden = !show;
                app.save();
            });
            if show {
                win::invalidate(p);
            }
        }
    }
}

pub fn toggle_panel() {
    let hidden = with_app(|app| app.panel_cfg.hidden);
    set_panel_visible(hidden);
}

fn show_panel() {
    let hidden = with_app(|app| app.panel_cfg.hidden);
    if hidden {
        set_panel_visible(true);
    }
}

/// Размер и позиция панели: margin% от краёв экрана (15% → 15%…70%).
fn panel_rect(margin_percent: u32) -> RECT {
    let (sw, sh) = win::screen_size();
    let mp = margin_percent.min(45) as i32;
    let x = sw * mp / 100;
    let y = sh * mp / 100;
    let w = (sw - 2 * x).max(200);
    let h = (sh - 2 * y).max(200);
    win::rect(x, y, w, h)
}

/// Зона «×» в правом верхнем углу карточки (22×22 лог. ед.).
fn close_rect(card: &RECT, dpi: u32) -> RECT {
    let size = win::sc(22, dpi);
    RECT {
        left: card.right - size,
        top: card.top,
        right: card.right,
        bottom: card.top + size,
    }
}

fn contains_close(card: &RECT, x: i32, y: i32, dpi: u32) -> bool {
    win::contains(&close_rect(card, dpi), x, y)
}

/// Кнопка настроек (шестерёнка) в левом верхнем углу панели: (6, 6, 24, 24) лог.
fn settings_rect(dpi: u32) -> RECT {
    let x = win::sc(6, dpi);
    let y = win::sc(6, dpi);
    let sz = win::sc(24, dpi);
    win::rect(x, y, sz, sz)
}

// ------------------------------------------------------- отрисовка панели

unsafe fn paint_panel(hwnd: HWND, hdc: HDC) {
    let (client, dpi, acrylic, cards, anims, ghosts, widgets, hover, hover_close, hover_settings) =
        with_app(|app| {
            let client = win::client_rect(hwnd);
            let dpi = app.panel_state.dpi.max(96);
            let cards = app.panel_state.cards.clone();
            let anims = app.panel_state.anims.clone();
            let ghosts = app.panel_state.ghosts.clone();
            let widgets: Vec<(u64, Rc<WidgetRef>, u32)> = app
                .widgets
                .iter()
                .filter_map(|w| {
                    w.try_borrow()
                        .ok()
                        .map(|i| (w.id, Rc::clone(w), i.cfg.color))
                })
                .collect();
            (
                client,
                dpi,
                app.panel_state.acrylic,
                cards,
                anims,
                ghosts,
                widgets,
                app.panel_state.hover,
                app.panel_state.hover_close,
                app.panel_state.hover_settings,
            )
        });

    // Фолбэк: если акрил недоступен — сплошной фон панели.
    if !acrylic {
        win::fill(hdc, &client, win::PANEL_BG);
    }

    // Кнопка настроек рисуется всегда в левом верхнем углу панели.
    // Постоянная непрозрачная подложка-чип (r8): на стекле контраст иконки
    // не гарантирован (обои произвольные).
    {
        let btn = settings_rect(dpi);
        let p = win::Painter { hdc, dpi };
        let chip = if hover_settings {
            win::hover_of(win::PANEL_BG)
        } else {
            win::PANEL_BG
        };
        p.fill_rounded(&btn, chip, 8);
        let color = if hover_settings {
            win::ACCENT
        } else {
            win::blend(win::PANEL_BG, win::LIGHT_TEXT, 0.55)
        };
        p.text_face(
            &btn,
            "⚙",
            12,
            false,
            color,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            "Segoe UI Symbol",
        );
    }

    let radius = win::sc(win::CARD_RADIUS, dpi);
    for (id, card) in &cards {
        // Карточка рисуется по анимируемому (presentation) прямоугольнику.
        let card = anims
            .iter()
            .find(|a| a.id == *id)
            .map(|a| a.current)
            .unwrap_or(*card);
        if card.bottom <= client.top || card.top >= client.bottom {
            continue;
        }
        let (inst, color) = match widgets.iter().find(|(wid, _, _)| wid == id) {
            Some((_, inst, color)) => (inst, *color),
            None => continue,
        };
        let painted = if let Ok(mut i) = inst.try_borrow_mut() {
            let WidgetInstance {
                cfg,
                handler,
                ctrl_base,
                ..
            } = &mut *i;
            let mut ctx = Ctx {
                hwnd,
                dpi,
                cfg,
                card,
                ctrl_base: *ctrl_base,
                dirty: Cell::new(false),
                relayout: Cell::new(false),
            };
            let p = win::Painter { hdc, dpi };
            // Скругление карточки: фон, залитый виджетом, обрезается по радиусу.
            win::clip_round(hdc, &card, radius);
            handler.on_paint(&mut ctx, &p, &card);
            win::clip_reset(hdc);
            true
        } else {
            false
        };
        if !painted {
            win::fill_rounded(hdc, &card, color, radius);
        }
    }

    // Призраки удалённых карточек — поверх живых, без хит-теста.
    for g in &ghosts {
        let color = win::blend(g.color, win::PANEL_BG, g.t * 0.7);
        win::fill_rounded(hdc, &g.current, color, radius);
    }

    // Кнопка «×» на карточке под курсором. Пока карточка в анимации (рефлоу/
    // появление) — не рисуем, чтобы «×» не отрывался от едущей карточки.
    if let Some(hid) = hover {
        if !anims.iter().any(|a| a.id == hid) {
            if let Some((_, card)) = cards.iter().find(|(id, _)| *id == hid) {
                let bg = widgets
                    .iter()
                    .find(|(id, _, _)| *id == hid)
                    .map(|(_, _, c)| *c)
                    .unwrap_or(win::CARD_BG);
                let close = close_rect(card, dpi);
                let p = win::Painter { hdc, dpi };
                let diam = win::sc(18, dpi);
                let cx = (close.left + close.right) / 2;
                let cy = (close.top + close.bottom) / 2;
                let circle = win::rect(cx - diam / 2, cy - diam / 2, diam, diam);
                if hover_close {
                    p.fill_rounded(&circle, win::DANGER, 9);
                    p.text(
                        &circle,
                        "×",
                        11,
                        true,
                        0xFFFFFF,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                } else {
                    let fg = win::text_of(bg);
                    p.fill_rounded(&circle, win::blend(bg, fg, 0.14), 9);
                    p.text(
                        &circle,
                        "×",
                        11,
                        true,
                        win::dim_of(bg),
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                }
            }
        }
    }

    // Индикатор прокрутки панели не нужен: сетка всегда в пределах панели.
}

// ------------------------------------------------------- окно панели

unsafe extern "system" fn panel_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = std::mem::zeroed::<PAINTSTRUCT>();
                let hdc = BeginPaint(hwnd, &mut ps);
                paint_panel(hwnd, hdc);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_SIZE => {
                relayout();
                LRESULT(0)
            }
            WM_DISPLAYCHANGE => {
                // Экран/DPI изменился — пересчитать геометрию панели и раскладку.
                let mp = with_app(|app| app.panel_cfg.margin_percent);
                let rc = panel_rect(mp);
                win::move_window(hwnd, &rc);
                relayout();
                LRESULT(0)
            }
            WM_TIMER => {
                if wp.0 == TIMER_ANIM {
                    // Тик анимаций карточек/призраков.
                    let stop = with_app(|app| {
                        let st = &mut app.panel_state;
                        advance_anims(st);
                        if st.anims.is_empty() && st.ghosts.is_empty() {
                            st.anim_running = false;
                            true
                        } else {
                            false
                        }
                    });
                    if stop {
                        win::stop_timer(hwnd, TIMER_ANIM);
                    }
                    win::invalidate(hwnd);
                    return LRESULT(0);
                }
                // Общий таймер панели: рассылаем on_timer всем виджетам.
                let ids: Vec<u64> = with_app(|app| {
                    app.widgets
                        .iter()
                        .filter_map(|w| w.try_borrow().ok().map(|i| i.cfg.id))
                        .collect()
                });
                for id in ids {
                    panel_dispatch(id, |ctx, h| h.on_timer(ctx));
                }
                flush_pending_save();
                flush_pending_removals();
                win::invalidate(hwnd);
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let (x, y) = win::lp_xy(lp);
                let changed = with_app(|app| {
                    let dpi = app.panel_state.dpi.max(96);
                    let over_settings = win::contains(&settings_rect(dpi), x, y);
                    let id = if over_settings { None } else { app.card_at(x, y) };
                    let close = match id {
                        Some(i) => app
                            .card_of(i)
                            .map(|c| contains_close(&c, x, y, dpi))
                            .unwrap_or(false),
                        None => false,
                    };
                    let st = &mut app.panel_state;
                    let ch = st.hover != id || st.hover_close != close || st.hover_settings != over_settings;
                    st.hover = id;
                    st.hover_pos = (x, y);
                    st.hover_close = close;
                    st.hover_settings = over_settings;
                    ch
                });
                win::track_leave(hwnd);
                if changed {
                    win::invalidate(hwnd);
                }
                if let Some(id) = with_app(|app| app.card_at(x, y)) {
                    panel_dispatch(id, |ctx, h| h.on_mousemove(ctx, x, y));
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                let changed = with_app(|app| {
                    let st = &mut app.panel_state;
                    let ch = st.hover.is_some() || st.hover_close || st.hover_settings;
                    st.hover = None;
                    st.hover_close = false;
                    st.hover_settings = false;
                    ch
                });
                if changed {
                    win::invalidate(hwnd);
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = win::lp_xy(lp);
                // Кнопка настроек важнее карточек: хит-тест до них.
                let over_settings = with_app(|app| {
                    let dpi = app.panel_state.dpi.max(96);
                    win::contains(&settings_rect(dpi), x, y)
                });
                if over_settings {
                    open_manager();
                    return LRESULT(0);
                }
                if let Some(id) = with_app(|app| app.card_at(x, y)) {
                    let close = with_app(|app| {
                        let dpi = app.panel_state.dpi.max(96);
                        app.card_of(id)
                            .map(|c| contains_close(&c, x, y, dpi))
                            .unwrap_or(false)
                    });
                    if close {
                        remove_widget(id);
                    } else {
                        panel_dispatch(id, |ctx, h| h.on_click(ctx, x, y));
                    }
                }
                LRESULT(0)
            }
            WM_RBUTTONDOWN => {
                let (x, y) = win::lp_xy(lp);
                let hit = with_app(|app| app.card_at(x, y));
                let handled = match hit {
                    Some(id) => panel_dispatch(id, |ctx, h| h.on_rclick(ctx, x, y)).unwrap_or(false),
                    None => false,
                };
                with_app(|app| {
                    let st = &mut app.panel_state;
                    st.rmenu_done = handled;
                    st.rmenu_target = if handled { None } else { hit };
                });
                LRESULT(0)
            }
            WM_CONTEXTMENU => {
                // wp — окно, в котором произошёл клик (нас интересует только своё).
                if wp.0 != hwnd.0 as usize {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
                let (suppressed, target) = with_app(|app| {
                    let st = &mut app.panel_state;
                    let s = st.rmenu_done;
                    let t = st.rmenu_target;
                    st.rmenu_done = false;
                    st.rmenu_target = None;
                    (s, t)
                });
                if suppressed {
                    return LRESULT(0);
                }
                let (mut sx, mut sy) = win::lp_xy_signed(lp);
                if sx == -1 && sy == -1 {
                    let (cx, cy) = win::cursor_pos();
                    sx = cx;
                    sy = cy;
                }
                match target {
                    Some(id) => show_widget_menu(hwnd, id, sx, sy),
                    None => show_panel_menu(hwnd, sx, sy),
                }
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                let raw = ((wp.0 >> 16) & 0xFFFF) as u16 as i16;
                let (sx, sy) = win::lp_xy(lp);
                let (x, y) = win::screen_to_client(hwnd, sx, sy);
                // Колесо маршрутизируется только карточке под курсором
                // (свою внутреннюю прокрутку ведут сами виджеты).
                if let Some(id) = with_app(|app| app.card_at(x, y)) {
                    panel_dispatch(id, |ctx, h| h.on_wheel(ctx, raw > 0));
                }
                LRESULT(0)
            }
            WM_COMMAND => {
                let gid = (wp.0 & 0xFFFF) as usize;
                let code = ((wp.0 >> 16) & 0xFFFF) as usize;
                if let Some((wid, local)) = with_app(|app| app.route_ctrl(gid)) {
                    panel_dispatch(wid, |ctx, h| h.on_command(ctx, local, code));
                }
                // Ввод текста: EDIT получил фокус — поднимаем панель поверх окон;
                // потерял фокус — возвращаем на слой рабочего стола (вне borrow App).
                if code == EN_SETFOCUS {
                    with_app(|app| app.panel_state.input_active = true);
                    win::foreground(hwnd);
                } else if code == EN_KILLFOCUS {
                    with_app(|app| app.panel_state.input_active = false);
                    win::send_to_bottom(hwnd);
                }
                LRESULT(0)
            }
            WM_WINDOWPOSCHANGING => {
                // Пока нет активного ввода, панель всегда тонет под окна.
                let active = with_app(|app| app.panel_state.input_active);
                if !active {
                    win::force_bottom_pos(lp);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_ACTIVATE => {
                // Потеря активации (клик мимо, переключение окна) — снова вниз.
                if (wp.0 & 0xFFFF) == 0 {
                    with_app(|app| app.panel_state.input_active = false);
                    win::send_to_bottom(hwnd);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_DRAWITEM => {
                let dis = lp.0 as *mut DRAWITEMSTRUCT;
                if !dis.is_null() {
                    let ctl = (*dis).CtlID as usize;
                    if let Some((wid, _)) = with_app(|app| app.route_ctrl(ctl)) {
                        panel_dispatch(wid, |ctx, h| h.on_draw_item(ctx, &mut *dis));
                        return LRESULT(1);
                    }
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_CTLCOLOREDIT => {
                let hdc = HDC(wp.0 as *mut core::ffi::c_void);
                let ctrl = HWND(lp.0 as *mut core::ffi::c_void);
                let gid = win::ctrl_id_of(ctrl);
                if let Some((wid, _)) = with_app(|app| app.route_ctrl(gid)) {
                    if let Some(Some(b)) = panel_dispatch(wid, |ctx, h| h.on_ctl_color(ctx, hdc)) {
                        return LRESULT(b.0 as isize);
                    }
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_DESTROY => {
                win::stop_timer(hwnd, TIMER_TICK);
                win::stop_timer(hwnd, TIMER_ANIM);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Меню карточки: цвет, пункты виджета, закрыть (без «Поверх всех окон»).
unsafe fn show_widget_menu(panel: HWND, id: u64, sx: i32, sy: i32) {
    unsafe {
        let color = match panel_dispatch(id, |ctx, _| ctx.cfg.color) {
            Some(c) => c,
            None => return,
        };
        let extras = panel_dispatch(id, |ctx, h| h.menu_items(ctx)).unwrap_or_default();

        let menu = CreatePopupMenu().unwrap_or_default();
        win::append_menu(menu, MENU_COLOR as u32, "Цвет фона…", false);
        if !extras.is_empty() {
            win::append_sep(menu);
        }
        for (mid, label, checked) in extras {
            win::append_menu(menu, mid as u32, &label, checked);
        }
        win::append_sep(menu);
        win::append_menu(menu, MENU_CLOSE as u32, "Закрыть виджет", false);

        let cmd = win::track_menu(panel, menu, sx, sy);
        let _ = DestroyMenu(menu);

        match cmd {
            MENU_COLOR => {
                if let Some(rgb) = win::pick_color(panel, color) {
                    with_app(|app| app.set_widget_color(id, rgb));
                    if let Some(p) = with_app(|app| app.panel) {
                        win::invalidate(p);
                    }
                    if let Some(m) = with_app(|app| app.manager) {
                        win::invalidate(m);
                    }
                }
            }
            MENU_CLOSE => remove_widget(id),
            c if c >= 100 => {
                panel_dispatch(id, |ctx, h| h.on_menu(ctx, c as usize));
            }
            _ => {}
        }
    }
}

/// Меню фона панели.
unsafe fn show_panel_menu(hwnd: HWND, sx: i32, sy: i32) {
    unsafe {
        let menu = CreatePopupMenu().unwrap_or_default();
        win::append_menu(menu, 1, "Диспетчер виджетов", false);
        win::append_sep(menu);
        for (i, kind) in registry::registry().iter().enumerate() {
            win::append_menu(
                menu,
                (10 + i) as u32,
                &format!("Добавить: {}", kind.title),
                false,
            );
        }
        win::append_sep(menu);
        win::append_menu(menu, 98, "Скрыть панель", false);
        win::append_menu(menu, 99, "Выход", false);

        let cmd = win::track_menu(hwnd, menu, sx, sy);
        let _ = DestroyMenu(menu);

        match cmd {
            1 => open_manager(),
            98 => set_panel_visible(false),
            99 => exit_app(),
            c if c >= 10 => {
                let kinds = registry::registry();
                if let Some(kind) = kinds.get((c - 10) as usize) {
                    add_widget(kind);
                }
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
                    toggle_panel();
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
        let hidden = with_app(|app| app.panel_cfg.hidden);
        let menu = CreatePopupMenu().unwrap_or_default();
        win::append_menu(menu, 1, "Диспетчер виджетов", false);
        win::append_menu(
            menu,
            2,
            if hidden {
                "Показать панель"
            } else {
                "Скрыть панель"
            },
            false,
        );
        win::append_sep(menu);
        for (i, kind) in registry::registry().iter().enumerate() {
            win::append_menu(
                menu,
                (10 + i) as u32,
                &format!("Добавить: {}", kind.title),
                false,
            );
        }
        win::append_sep(menu);
        win::append_menu(menu, 99, "Выход", false);

        let (x, y) = win::cursor_pos();
        let cmd = win::track_menu(hwnd, menu, x, y);
        let _ = DestroyMenu(menu);

        match cmd {
            1 => open_manager(),
            2 => toggle_panel(),
            99 => exit_app(),
            _ => {}
        }
        if cmd >= 10 && cmd != 99 {
            let kinds = registry::registry();
            let idx = (cmd - 10) as usize;
            if let Some(kind) = kinds.get(idx) {
                add_widget(kind);
            }
        }
    }
}

/// Полное завершение: разрушаем окна ВНЕ borrow App
/// (их WM_DESTROY вызывает with_app повторно).
pub fn exit_app() {
    let targets: Vec<HWND> = with_app(|app| {
        let mut v = Vec::new();
        if let Some(p) = app.panel {
            v.push(p);
        }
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
        let c = win::TILE_COLORS;
        let tiles: [(i32, i32, u32); 4] = [
            (4, 4, c[0]),
            (18, 4, c[1]),
            (4, 18, c[3]),
            (18, 18, c[4]),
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
        let hmask = CreateBitmap(
            SZ,
            SZ,
            1,
            1,
            Some(mask_bits.as_ptr() as *const core::ffi::c_void),
        );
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
        wc.lpfnWndProc = Some(panel_proc);
        wc.hInstance = hinst;
        wc.hCursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();

        let name = win::to_wide(PANEL_CLASS);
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

    // Восстановление конфига.
    let saved = config::load();
    let app = App {
        hinst,
        tray_hwnd,
        icon,
        manager: None,
        manager_state: manager::ManagerState::default(),
        panel: None,
        panel_state: PanelState::default(),
        panel_cfg: saved.panel.clone(),
        widgets: Vec::new(),
        next_id: saved.next_id.max(1),
        next_ctrl_base: CTRL_BASE0,
        save_pending: false,
    };
    APP.with(|a| a.borrow_mut().replace(Rc::new(RefCell::new(app))));

    // Единая закреплённая панель виджетов (15%...70% экрана по умолчанию).
    let rc = panel_rect(saved.panel.margin_percent);
    let class = win::to_wide(PANEL_CLASS);
    let title = win::to_wide("");
    let panel = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(class.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN,
            rc.left,
            rc.top,
            rc.right - rc.left,
            rc.bottom - rc.top,
            None,
            None,
            hinst,
            None,
        )
        .unwrap_or_default()
    };
    if !panel.0.is_null() {
        let acrylic = win::enable_acrylic(panel);
        eprintln!("desktop-app: acrylic={}", acrylic);
        with_app(|app| {
            app.panel = Some(panel);
            app.panel_state.acrylic = acrylic;
            app.panel_state.dpi = win::dpi_of(panel).max(96);
        });
        // Панель живёт на слое рабочего стола — под всеми окнами.
        win::send_to_bottom(panel);
        win::start_timer(panel, TIMER_TICK, 500);
        if saved.panel.hidden {
            win::show_window(panel, false);
        }
    }

    // Восстановление виджетов из конфига.
    let mut ids: Vec<u64> = Vec::new();
    for cfg in saved.widgets {
        if let Some(kind) = registry::find(&cfg.kind) {
            let id = with_app(|app| app.push_widget(kind, cfg));
            ids.push(id);
        }
    }
    relayout();
    for id in &ids {
        panel_dispatch(*id, |ctx, h| h.on_create(ctx));
    }
    relayout();
    save_app();
    // После первичного восстановления раскладки включаем анимации.
    with_app(|app| app.panel_state.anim_ready = true);

    // Первый запуск (нет сохранённых виджетов) — показать диспетчер.
    if with_app(|app| app.widgets.is_empty()) {
        open_manager();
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
