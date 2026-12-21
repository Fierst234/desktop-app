# AGENTS.md — правила для ИИ-агентов

Этот файл — обязательная инструкция для любого ИИ-агента, который работает с репозиторием **Desktop App**. Прочитайте его целиком до начала правок. Главная цель — не сломать сборку, кодировку, реентерабельность WinAPI и журнал изменений.

## 1. Контекст, стек и команды

- **Что это:** лёгкая утилита виджетов для рабочего стола Windows: часы, календарь, задачи, приложения, папка.
- **Стиль:** минимализм, сплошные цвета, без рамок и декора; интерфейс на русском.
- **Стек:** Rust (edition 2021), WinAPI через `windows` 0.58, `serde`/`serde_json`.
- **Сборка:** `cargo check` для быстрой проверки; `cargo build --release` для релиза.
- **Запуск:** `target\release\desktop-app.exe` (иконка в трее; при первом запуске открывается диспетчер).
- **Конфиг:** `%APPDATA%\desktop-app\config.json`.

Перед изменениями откройте `src/registry.rs` (точка расширения) и `src/win.rs` (WinAPI, палитра и рисование).

## 2. Зависимости и границы слоёв

- **Не добавляйте новые зависимости** в `Cargo.toml` без крайней необходимости. Разрешённый минимум: `windows`, `serde`, `serde_json`.
- **Все прямые вызовы WinAPI — только в `src/win.rs`.** Если виджету или другому модулю нужен новый системный вызов, добавьте обёртку в `win.rs` (и при необходимости фичу в `Cargo.toml`), а не вызывайте API напрямую.
- Держите стиль проекта: сплошные цвета, без рамок; для цветов используйте палитру и хелперы из `win` (`ACCENT`, `text_of`, `dim_of`, `hover_of`, `input_of`, `TILE_COLORS`), чтобы текст автоматически контрастировал с фоном.

## 3. Кодировка: кириллица только через файлы (критично)

Кириллица, переданная напрямую в shell-командах Windows, ломается при передаче в консоль. Поэтому:

- **Не пишите кириллицу в shell-командах** — ни в `git commit -m`, ни в inline-скриптах, ни в аргументах `curl`/`Invoke-RestMethod`.
- Русские строки для коммитов передавайте файлом: `git commit -F <файл>`.
- Тела API-запросов в PowerShell передавайте файлом: `Invoke-RestMethod ... -InFile <файл>`.
- Тексты файлов (`.rs`, `README.md`, `AGENTS.md`, `CHANGELOG.md`) создавайте и правьте инструментами записи/редактирования в UTF-8, а не через shell heredoc или `echo`.

В самих исходниках и Markdown кириллица допустима и нормальна — ограничение касается только shell-команд.

## 4. Реентерабельность: не разрушать окна под borrow `App` (критично)

`WM_DESTROY` окна виджета или диспетчера вызывает `with_app(...)`, а `with_app` делает `RefCell::borrow_mut()` глобального `App`. Если вызвать `DestroyWindow` (или другую операцию, синхронно доставляющую `WM_DESTROY`) внутри замыкания `with_app` / пока жив borrow `App`, повторный borrow приведёт к панике `RefCell`.

Правильный паттерн: сначала собрать `HWND` под borrow, затем отпустить borrow и только потом разрушать окна:

```rust
let targets: Vec<HWND> = with_app(|app| {
    let mut v: Vec<HWND> = app.widgets.iter().map(|w| w.borrow().hwnd).collect();
    if let Some(m) = app.manager {
        v.push(m);
    }
    v.push(app.tray_hwnd);
    v
});

for hwnd in targets {
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}
```

Это реальный паттерн из `exit_app()` в `src/main.rs` — сохраняйте его в новом коде.

Не вызывайте `DestroyWindow` из обработчиков `WidgetHandler` (`on_click`, `on_menu`, `on_timer` и т. п.): закрытие виджета выполняет хост. Меняйте состояние через `Ctx`, вызывайте `ctx.save()` и `win::invalidate(ctx.hwnd)`.

## 5. Как добавить виджет

Точка расширения — `src/registry.rs` (трейт `WidgetHandler` и список `registry::registry()`). Ядро править не нужно.

Порядок действий:

1. **Создайте модуль** `src/widgets/<имя>.rs` и реализуйте `WidgetHandler`.
2. **Подключите модуль** в `src/widgets/mod.rs`: `pub mod <имя>;`.
3. **Опишите тип** в `registry::registry()` (`src/registry.rs`), добавив `WidgetKind { id, title, hint, size, color, create }`.
4. **Соберите и проверьте:** `cargo check`, затем `cargo build --release`; запустите приложение и добавьте виджет через диспетчер или трей.

Правила:

- `WidgetKind.id` — постоянный уникальный идентификатор. **Менять его нельзя:** по нему виджет находится в `config.json`. `title` и `hint` — для интерфейса, `size` — в логических единицах 96 DPI, `color` — цвет фона по умолчанию в формате `0xRRGGBB`.
- Рисуйте только через `Painter` (`p.fill`, `p.frame`, `p.text`, `p.text_strike`). Координаты задавайте в единицах 96 DPI и переводите в пиксели через `p.sc(...)` (в отрисовке) или `win::sc(..., ctx.dpi)` (в обработчиках). Шрифты — Segoe UI, размер в пунктах.
- `on_click` получает клиентские координаты `(x, y)` в физических пикселях и вызывается только для клика без перетаскивания. Перетаскивание фона за виджет делает хост.
- Свои пункты меню возвращайте из `menu_items()` с `id >= 100` (id 1, 2 и 9 заняты хостом: цвет, «поверх всех», закрытие) и обрабатывайте в `on_menu()`. ПКМ по фону открывает меню хоста; `on_rclick()` нужен для ПКМ по внутренним элементам, и возврат `true` подавляет стандартное меню.
- Состояние виджета храните в `ctx.cfg.options`: `opt_str`/`set_str`, `opt_bool`/`set_bool`, `opt_items`/`set_items`. После изменений вызывайте `ctx.save()` — конфиг сохранится после возврата из обработчика.
- После изменения состояния, влияющего на отрисовку, вызывайте `win::invalidate(ctx.hwnd)`.
- Таймеры: `win::start_timer(ctx.hwnd, id, ms)` и `win::stop_timer(ctx.hwnd, id)`; запускайте в `on_create`/логике, останавливайте в `on_destroy`.
- Дочерние контролы (поля ввода, кнопки) создавайте в `on_create`, а уничтожайте в `on_destroy`; уведомления приходят в `on_command(id, code)`.

### Мини-шаблон

`src/widgets/note.rs` — заметка, клик переключает состояние:

```rust
//! Пример виджета: заметка, клик переключает состояние.

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER};

use crate::registry::{Ctx, WidgetHandler};
use crate::win::{self, Painter};

const MENU_RESET: usize = 100;

pub struct Note;

impl WidgetHandler for Note {
    fn on_paint(&mut self, ctx: &mut Ctx, p: &Painter, rc: &RECT) {
        let bg = ctx.cfg.color;
        p.fill(rc, bg);

        let done = ctx.cfg.opt_bool("done");
        let color = if done { win::dim_of(bg) } else { win::text_of(bg) };
        let label = if done { "Готово" } else { "Нажми меня" };

        let pad = p.sc(8);
        let text_rc = win::rect(
            rc.left + pad,
            rc.top + pad,
            rc.right - rc.left - pad * 2,
            rc.bottom - rc.top - pad * 2,
        );
        p.text(
            &text_rc,
            label,
            13,
            true,
            color,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }

    fn on_click(&mut self, ctx: &mut Ctx, _x: i32, _y: i32) {
        let done = ctx.cfg.opt_bool("done");
        ctx.cfg.set_bool("done", !done);
        ctx.save();
        win::invalidate(ctx.hwnd);
    }

    fn menu_items(&mut self, _ctx: &mut Ctx) -> Vec<(usize, String, bool)> {
        vec![(MENU_RESET, "Сбросить".to_string(), false)]
    }

    fn on_menu(&mut self, ctx: &mut Ctx, id: usize) {
        if id == MENU_RESET {
            ctx.cfg.set_bool("done", false);
            ctx.save();
            win::invalidate(ctx.hwnd);
        }
    }
}
```

Если виджету нужен таймер:

```rust
fn on_create(&mut self, ctx: &mut Ctx) {
    win::start_timer(ctx.hwnd, 1, 1000);
}

fn on_timer(&mut self, ctx: &mut Ctx) {
    win::invalidate(ctx.hwnd);
}

fn on_destroy(&mut self, ctx: &mut Ctx) {
    win::stop_timer(ctx.hwnd, 1);
}
```

Подключение модуля в `src/widgets/mod.rs`:

```rust
pub mod note;
```

Регистрация в `registry()` (`src/registry.rs`):

```rust
WidgetKind {
    id: "note",
    title: "Заметка",
    hint: "Клик переключает состояние",
    size: (180, 80),
    color: 0x1A1A22,
    create: || Box::new(crate::widgets::note::Note),
},
```

## 6. CHANGELOG.md

Перед началом работы прочитайте `CHANGELOG.md`. Если файла ещё нет — создайте его при первом коммите по правилам ниже.

- Каждый агент добавляет **свой блок сверху** (новые даты выше старых) и не переписывает чужие блоки.
- Внутри блока — **по одной строке на каждый свой коммит**.
- Хеш коммита узнаётся **после** коммита: `git rev-parse --short HEAD`. Он попадает в `CHANGELOG.md` уже **следующим** коммитом.
- Коммит, в котором обновляется сам `CHANGELOG.md`, фиксируется в журнале следующим агентом: свой хеш внутри своего коммита узнать нельзя.

Точный формат (по мотивам Keep a Changelog):

```markdown
## [YYYY-MM-DD] - <имя агента>
- <hash> — <однострочное описание коммита>
- <hash> — <однострочное описание коммита>
```

Пример:

```markdown
## [2026-12-21] - executor
- a1b2c3d — добавил виджет заметок и описал его в реестре
- e4f5a6b — исправил перерисовку после клика
```

## 7. Чеклист перед завершением работы

- [ ] `cargo build --release` проходит без ошибок.
- [ ] Приложение запускается: `target\release\desktop-app.exe` стартует и процесс остаётся жив.
- [ ] `CHANGELOG.md` пополнен строками по своим коммитам (с учётом правила «хеш — следующим коммитом»).
- [ ] Всё запушено: `git push origin main`.
- [ ] Новых зависимостей нет; прямые вызовы WinAPI не появились вне `src/win.rs`; `DestroyWindow` не вызывается под borrow `App`; кириллица не передавалась через shell-команды.

## 8. Обзор паттернов

- **Окно виджета** хранит `Rc<RefCell<WidgetInstance>>` в `GWLP_USERDATA`. `WidgetInstance` содержит `hwnd`, `kind`, `cfg`, `handler`, `dpi` и состояние перетаскивания.
- **Диспетчеризация.** Сообщения окна виджета передаются в обработчик через `widget_dispatch(hwnd, |ctx, handler| ...)`: функция собирает `Ctx` (`hwnd`, `dpi`, `cfg`) и вызывает нужный метод `WidgetHandler`. Если обработчик вызвал `ctx.save()`, конфиг автоматически сохраняется после возврата из обработчика.
- **Перетаскивание.** Хост сам обрабатывает ЛКМ по фону: различает клик и перетаскивание, двигает окно и сохраняет позицию. `on_click` вызывается только при клике без перетаскивания; `on_mousemove` — только когда хост не тащит окно.
- **Меню.** ПКМ по фону открывает стандартное меню хоста: «Цвет фона…», «Поверх всех окон», разделитель, пункты `menu_items()` (id >= 100), разделитель, «Закрыть виджет». `on_rclick` возвращает `true`, если виджет сам обработал ПКМ (например, по задаче или плитке) и стандартное меню показывать не нужно.
- **Конфиг.** Позиция, размер, цвет и признак «поверх всех» живут в `WidgetConfig`; произвольные опции конкретного виджета — в `cfg.options` (`BTreeMap<String, serde_json::Value>`) через `opt_*`/`set_*`. Схема эволюционирует через `serde(default)` — новые поля не должны ломать старые конфиги.
- **Отрисовка.** `on_paint` получает `Painter` с `dpi` и `rc`. Фон заливается через `p.fill(rc, ctx.cfg.color)`, текст рисуется через `p.text(...)`. `WM_ERASEBKGND` уже подавлен хостом, поэтому перерисовывайте всю клиентскую область.
- **DPI.** Размеры и координаты в коде — в логических единицах 96 DPI; переводите их в пиксели через `p.sc(v)` или `win::sc(v, ctx.dpi)`. Не хардкодьте пиксели.
