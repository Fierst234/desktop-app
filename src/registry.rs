//! Реестр типов виджетов — главная точка расширения приложения.
//!
//! Чтобы добавить новый виджет, создай модуль в `src/widgets/`, реализуй
//! [`WidgetHandler`] и добавь [`WidgetKind`] в [`registry()`].

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{HBRUSH, HDC};
use windows::Win32::UI::Controls::DRAWITEMSTRUCT;

use crate::config::WidgetConfig;
use crate::win::Painter;

/// Контекст, через который виджет получает окно панели, DPI, карточку и свой конфиг.
pub struct Ctx<'a> {
    /// Окно общей панели (родитель дочерних контролов, владелец меню/диалогов).
    pub hwnd: HWND,
    pub dpi: u32,
    pub cfg: &'a mut WidgetConfig,
    /// Прямоугольник карточки виджета в клиентских координатах панели.
    pub card: RECT,
    /// База идентификаторов дочерних контролов виджета (диапазон 100 id).
    pub ctrl_base: usize,
    pub(crate) dirty: Cell<bool>,
    pub(crate) relayout: Cell<bool>,
}

impl<'a> Ctx<'a> {
    /// Пометить конфиг как изменённый — он будет сохранён после обработки сообщения.
    pub fn save(&self) {
        self.dirty.set(true);
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty.get()
    }

    /// Попросить хост пересчитать раскладку карточек (например, виджет изменил высоту).
    pub fn request_layout(&self) {
        self.relayout.set(true);
    }

    pub fn layout_requested(&self) -> bool {
        self.relayout.get()
    }

    /// Глобальный id дочернего контрола с локальным номером `local` (< 100).
    pub fn ctrl_id(&self, local: usize) -> usize {
        self.ctrl_base + local
    }

    pub fn card_w(&self) -> i32 {
        self.card.right - self.card.left
    }

    pub fn card_h(&self) -> i32 {
        self.card.bottom - self.card.top
    }
}

/// Обработчик сообщений виджета. Все методы необязательны.
///
/// Виджеты живут карточками внутри общей панели: окон у них нет, `ctx.hwnd` —
/// окно панели, а координаты кликов/наведения — клиентские координаты панели.
pub trait WidgetHandler {
    /// Виджет добавлен на панель (можно создать дочерние контролы на `ctx.hwnd`).
    fn on_create(&mut self, _ctx: &mut Ctx) {}

    /// Отрисовка карточки. `rc` — прямоугольник карточки в координатах панели.
    fn on_paint(&mut self, _ctx: &mut Ctx, _p: &Painter, _rc: &RECT) {}

    /// Клик ЛКМ по карточке (координаты панели).
    fn on_click(&mut self, _ctx: &mut Ctx, _x: i32, _y: i32) {}

    /// Клик ПКМ. Верни `true`, если виджет обработал его сам —
    /// тогда хост не покажет меню карточки (цвет / пункты виджета / закрыть).
    fn on_rclick(&mut self, _ctx: &mut Ctx, _x: i32, _y: i32) -> bool {
        false
    }

    fn on_mousemove(&mut self, _ctx: &mut Ctx, _x: i32, _y: i32) {}

    /// Прокрутка колеса мыши над карточкой.
    fn on_wheel(&mut self, _ctx: &mut Ctx, _up: bool) {}

    fn on_timer(&mut self, _ctx: &mut Ctx) {}

    /// Уведомление от дочернего контрола (локальный id контрола, код уведомления).
    fn on_command(&mut self, _ctx: &mut Ctx, _id: usize, _code: usize) {}

    /// Отрисовка owner-draw кнопки.
    fn on_draw_item(&mut self, _ctx: &mut Ctx, _dis: &mut DRAWITEMSTRUCT) {}

    /// Фон дочернего EDIT (WM_CTLCOLOREDIT). Верни кисть для заливки фона.
    fn on_ctl_color(&mut self, _ctx: &mut Ctx, _hdc: HDC) -> Option<HBRUSH> {
        None
    }

    /// Дополнительные пункты меню: (id >= 100, подпись, показать галочку).
    fn menu_items(&mut self, _ctx: &mut Ctx) -> Vec<(usize, String, bool)> {
        Vec::new()
    }

    /// Выбран дополнительный пункт меню (id >= 100).
    fn on_menu(&mut self, _ctx: &mut Ctx, _id: usize) {}

    /// Пересчёт раскладки: передвинуть дочерние контролы под `ctx.card`.
    fn on_layout(&mut self, _ctx: &mut Ctx) {}

    /// Желаемая высота карточки в логических единицах 96 DPI
    /// (`None` — взять `WidgetKind::size.1`).
    fn desired_height(&self, _cfg: &WidgetConfig) -> Option<i32> {
        None
    }

    /// Виджет убран с панели (убери дочерние контролы; окна виджета больше нет).
    fn on_destroy(&mut self, _ctx: &mut Ctx) {}
}

/// Описание типа виджета.
pub struct WidgetKind {
    /// Уникальный идентификатор (хранится в конфиге, менять нельзя).
    pub id: &'static str,
    /// Название для интерфейса.
    pub title: &'static str,
    /// Короткое описание для диспетчера.
    pub hint: &'static str,
    /// Размер по умолчанию в единицах 96 DPI: (ширина, высота).
    pub size: (i32, i32),
    /// Цвет фона по умолчанию, 0xRRGGBB.
    pub color: u32,
    /// Фабрика обработчика.
    pub create: fn() -> Box<dyn WidgetHandler>,
}

/// Все доступные типы виджетов. **Новые виджеты добавляются в этот список.**
pub fn registry() -> &'static [WidgetKind] {
    &[
        WidgetKind {
            id: "clock",
            title: "Часы",
            hint: "Время и дата",
            size: (180, 110),
            color: crate::win::CARD_BG,
            create: crate::widgets::clock::Clock::new,
        },
        WidgetKind {
            id: "calendar",
            title: "Календарь",
            hint: "Месяц, «сегодня» акцентом",
            size: (280, 300),
            color: crate::win::CARD_BG,
            create: crate::widgets::calendar::Calendar::new,
        },
        WidgetKind {
            id: "tasks",
            title: "Задачи",
            hint: "Список дел с отметками",
            size: (240, 330),
            color: crate::win::CARD_BG,
            create: crate::widgets::tasks::Tasks::new,
        },
        WidgetKind {
            id: "apps",
            title: "Приложения",
            hint: "Запуск выбранных программ",
            size: (220, 280),
            color: crate::win::CARD_BG,
            create: crate::widgets::apps::Apps::new,
        },
        WidgetKind {
            id: "folder",
            title: "Папка",
            hint: "Группа приложений (до ~10)",
            size: (96, 96),
            color: crate::win::CARD_BG,
            create: crate::widgets::folder::Folder::new,
        },
    ]
}

/// Найти тип виджета по идентификатору.
pub fn find(kind_id: &str) -> Option<&'static WidgetKind> {
    registry().iter().find(|k| k.id == kind_id)
}
