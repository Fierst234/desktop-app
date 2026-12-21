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

/// Контекст, через который виджет получает окно, DPI и свой конфиг.
pub struct Ctx<'a> {
    pub hwnd: HWND,
    pub dpi: u32,
    pub cfg: &'a mut WidgetConfig,
    pub(crate) dirty: Cell<bool>,
}

impl<'a> Ctx<'a> {
    /// Пометить конфиг как изменённый — он будет сохранён после обработки сообщения.
    pub fn save(&self) {
        self.dirty.set(true);
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty.get()
    }
}

/// Обработчик сообщений виджета. Все методы необязательны.
pub trait WidgetHandler {
    /// Окно создано (можно создать дочерние контролы и таймеры).
    fn on_create(&mut self, _ctx: &mut Ctx) {}

    /// Отрисовка. `rc` — клиентская область окна.
    fn on_paint(&mut self, _ctx: &mut Ctx, _p: &Painter, _rc: &RECT) {}

    /// Клик ЛКМ без перетаскивания (клиентские координаты).
    fn on_click(&mut self, _ctx: &mut Ctx, _x: i32, _y: i32) {}

    /// Клик ПКМ. Верни `true`, если виджет обработал его сам —
    /// тогда хост не покажет стандартное меню (цвет / поверх всех / закрыть).
    fn on_rclick(&mut self, _ctx: &mut Ctx, _x: i32, _y: i32) -> bool {
        false
    }

    fn on_mousemove(&mut self, _ctx: &mut Ctx, _x: i32, _y: i32) {}

    /// Прокрутка колеса мыши.
    fn on_wheel(&mut self, _ctx: &mut Ctx, _up: bool) {}

    fn on_timer(&mut self, _ctx: &mut Ctx) {}

    /// Уведомление от дочернего контрола (id контрола, код уведомления).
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

    /// Окно уничтожается (убери дочерние контролы и таймеры).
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
            color: 0x1A1A22,
            create: crate::widgets::clock::Clock::new,
        },
        WidgetKind {
            id: "calendar",
            title: "Календарь",
            hint: "Месяц, «сегодня» акцентом",
            size: (280, 300),
            color: 0x1E1E2A,
            create: crate::widgets::calendar::Calendar::new,
        },
        WidgetKind {
            id: "tasks",
            title: "Задачи",
            hint: "Список дел с отметками",
            size: (240, 330),
            color: 0x191920,
            create: crate::widgets::tasks::Tasks::new,
        },
        WidgetKind {
            id: "apps",
            title: "Приложения",
            hint: "Запуск выбранных программ",
            size: (220, 280),
            color: 0x20202A,
            create: crate::widgets::apps::Apps::new,
        },
        WidgetKind {
            id: "folder",
            title: "Папка",
            hint: "Группа приложений (до ~10)",
            size: (96, 96),
            color: 0x1C2030,
            create: crate::widgets::folder::Folder::new,
        },
    ]
}

/// Найти тип виджета по идентификатору.
pub fn find(kind_id: &str) -> Option<&'static WidgetKind> {
    registry().iter().find(|k| k.id == kind_id)
}
