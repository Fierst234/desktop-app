//! Встроенные виджеты. Каждый виджет — отдельный модуль в этом каталоге.
//!
//! Новый виджет:
//! 1. создай модуль `имя.rs` и реализуй `WidgetHandler`;
//! 2. добавь `pub mod имя;` ниже;
//! 3. добавь `WidgetKind` в список `registry::registry()`.

pub mod apps;
pub mod calendar;
pub mod clock;
pub mod folder;
pub mod tasks;
