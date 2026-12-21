# AGENTS.md — правила для ИИ-агентов

Этот файл — обязательная инструкция для любого ИИ-агента, который работает с репозиторием **Desktop App**. Прочитайте его целиком до начала правок. Главная цель — не сломать сборку, кодировку, реентерабельность WinAPI и журнал изменений.

## 1. Контекст, стек и команды

- **Что это:** лёгкая утилита виджетов для рабочего стола Windows: часы, календарь, задачи, приложения, папка. Все виджеты — карточки внутри единой закреплённой полупрозрачной панели в центре экрана.
- **Стиль:** минимализм; тёмные сплошные карточки со скруглёнными углами на акриловом стекле, без рамок и декора, Apple-стилистика; интерфейс на русском.
- **Стек:** Rust (edition 2021), WinAPI через `windows` 0.58, `serde`/`serde_json`.
- **Сборка:** `cargo check` для быстрой проверки; `cargo build --release` для релиза.
- **Запуск:** `target\release\desktop-app.exe` (панель в центре экрана, иконка в трее; при первом запуске без виджетов открывается диспетчер).
- **Конфиг:** `%APPDATA%\desktop-app\config.json` (`AppConfig { widgets, next_id, panel }`; `panel.margin_percent = 15`, `panel.hidden`).

Перед изменениями откройте `src/registry.rs` (точка расширения и `Ctx`), `src/main.rs` (панель, раскладка, маршрутизация) и `src/win.rs` (WinAPI, палитра и рисование).

## 2. Зависимости и границы слоёв

- **Не добавляйте новые зависимости** в `Cargo.toml` без крайней необходимости. Разрешённый минимум: `windows`, `serde`, `serde_json`.
- **Все прямые вызовы WinAPI — только в `src/win.rs`.** Если виджету или другому модулю нужен новый системный вызов, добавьте обёртку в `win.rs` (и при необходимости фичу в `Cargo.toml`), а не вызывайте API напрямую.
- Держите стиль проекта: сплошные цвета, без рамок; для цветов используйте палитру и хелперы из `win` (`ACCENT = 0x0A84FF`, `CARD_BG = 0x232329`, `PANEL_BG = 0x1C1C22`, `LIGHT_TEXT = 0xF5F5F7`, `DARK_TEXT`, `DANGER`, `TILE_COLORS`, `CARD_RADIUS = 12`, `blend`, `text_of`, `dim_of`, `hover_of`, `input_of`), чтобы текст автоматически контрастировал с фоном. Фон карточки рисуйте через `p.fill_rounded(rc, color, win::CARD_RADIUS)`.

## 3. Коммит после каждого значимого действия (важно)

- **После каждого значимого действия — коммит на GitHub и немедленный `git push origin main`.**
- Значимое действие: завершённый рефакторинг, фича, исправление бага или обновление документации/журнала.
- Мелкие правки можно группировать, но рабочий код не должен долго жить незакоммиченным.
- Порядок: проверка (`cargo check` / `cargo build --release`, если менялся код) → `git add ...` → `git commit -F <файл с сообщением>` → `git push origin main`.
- Сообщения коммитов на русском передавайте файлом (см. следующий раздел), а не через `git commit -m`.

## 4. Кодировка: кириллица только через файлы (критично)

Кириллица, переданная напрямую в shell-командах Windows, ломается при передаче в консоль. Поэтому:

- **Не пишите кириллицу в shell-командах** — ни в `git commit -m`, ни в inline-скриптах, ни в аргументах `curl`/`Invoke-RestMethod`.
- Русские строки для коммитов передавайте файлом: `git commit -F <файл>`.
- Тела API-запросов в PowerShell передавайте файлом: `Invoke-RestMethod ... -InFile <файл>`.
- Тексты файлов (`.rs`, `README.md`, `AGENTS.md`, `CHANGELOG.md`) создавайте и правьте инструментами записи/редактирования в UTF-8, а не через shell heredoc или `echo`.

В самих исходниках и Markdown кириллица допустима и нормальна — ограничение касается только shell-команд.

## 5. Реентерабельность: не разрушать окна под borrow `App` (критично)

`WM_DESTROY` окна панели, диспетчера или трея вызывает `with_app(...)`, а `with_app` делает `RefCell::borrow_mut()` глобального `App`. Если вызвать `DestroyWindow` (или другую операцию, синхронно доставляющую `WM_DESTROY`: `ShowWindow`, `SetWindowPos` и т. п.) внутри замыкания `with_app` / пока жив borrow `App`, повторный borrow приведёт к панике `RefCell`.

Собственных окон у виджетов больше нет: все они рисуются карточками внутри единой панели, поэтому разрушать можно только окна **панели, диспетчера и трея**.

Правильный паттерн: сначала собрать `HWND` под borrow, затем отпустить borrow и только потом выполнять операции над окнами:

```rust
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

for hwnd in targets {
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}
```

Это реальный паттерн из `exit_app()` в `src/main.rs` — сохраняйте его в новом коде.

Не вызывайте `DestroyWindow`/`ShowWindow`/`SetWindowPos` для окон панели, диспетчера и трея из обработчиков `WidgetHandler` (`on_click`, `on_menu`, `on_timer` и т. п.): закрытие и показ панели выполняет хост (`remove_widget`, `set_panel_visible`, `toggle_panel`). Обработчики виджетов меняют состояние через `Ctx`, вызывают `ctx.save()`, `ctx.request_layout()` и `win::invalidate(ctx.hwnd)`.

**`try_borrow_mut` и модальные меню/диалоги.** Обработчики виджетов вызываются без удерживаемого borrow `App`, а панель обходит виджеты через `try_borrow_mut()` и пропускает занятые — например, виджет, который в этот момент показывает модальное меню (`TrackPopupMenu`) или системный диалог (`pick_file`/`pick_color`). Новый код панели и диспетчера должен следовать тому же приёму: `try_borrow_mut()` с пропуском занятого виджета, а не `borrow_mut()`.

## 6. Как добавить виджет

Точка расширения — `src/registry.rs` (трейт `WidgetHandler`, контекст `Ctx` и список `registry::registry()`). Ядро править не нужно.

Порядок действий:

1. **Создайте модуль** `src/widgets/<имя>.rs` и реализуйте `WidgetHandler`.
2. **Подключите модуль** в `src/widgets/mod.rs`: `pub mod <имя>;`.
3. **Опишите тип** в `registry::registry()` (`src/registry.rs`), добавив `WidgetKind { id, title, hint, size, color, create }`.
4. **Соберите и проверьте:** `cargo check`, затем `cargo build --release`; запустите приложение и добавьте виджет через диспетчер, меню фона панели или трей.

Правила:

- `WidgetKind.id` — постоянный уникальный идентификатор. **Менять его нельзя:** по нему виджет находится в `config.json`. `title` и `hint` — для интерфейса, `size` — размер по умолчанию в логических единицах 96 DPI (ширина, высота), `color` — цвет фона карточки по умолчанию в формате `0xRRGGBB` (обычно `win::CARD_BG`).
- **Карточка.** У виджета нет своего окна: он рисуется внутри панели. `on_paint` получает `rc` — прямоугольник карточки в клиентских координатах панели. Рисуйте фон карточки через `p.fill_rounded(rc, ctx.cfg.color, win::CARD_RADIUS)` (хост дополнительно обрезает рисование по скруглению), а содержимое раскладывайте от `rc.left`/`rc.top`. Координаты задавайте в единицах 96 DPI и переводите в пиксели через `p.sc(...)` (в отрисовке) или `win::sc(..., ctx.dpi)` (в обработчиках). Шрифты — Segoe UI, размер в пунктах; рисование только через `Painter` (`p.fill`, `p.fill_rounded`, `p.frame`, `p.text`, `p.text_strike`).
- **Координаты.** `on_click`, `on_rclick`, `on_mousemove`, `on_wheel` получают клиентские координаты **панели** (физические пиксели). Храните хит-прямоугольники своих элементов в этих же координатах (как `Tasks::rows`) и сравнивайте напрямую через `win::contains(rc, x, y)`.
- **Высота.** Метод `desired_height(&self, cfg: &WidgetConfig) -> Option<i32>` задаёт желаемую высоту карточки в логических единицах 96 DPI (`None` — берётся `WidgetKind.size.1`). Если виджет меняет высоту в рантайме (например, сворачивается/разворачивается, как «Папка»), вызовите `ctx.request_layout()` — хост пересчитает раскладку и разошлёт `on_layout`.
- **`on_layout`.** Вызывается после каждого пересчёта раскладки (изменение размера панели, добавление/удаление/сворачивание карточки). Передвиньте дочерние контролы под актуальный `ctx.card` через `win::move_window`.
- **Дочерние контролы** (поля ввода, кнопки) создаются в `on_create` на окне **панели** — `ctx.hwnd`; уничтожаются в `on_destroy`. Идентификатор контрола получайте через `ctx.ctrl_id(local)` (локальный номер `0..100` в пределах слота виджета; глобальные диапазоны и маршрутизация — автоматические). Уведомления приходят в `on_command(id, code)` с локальным id; owner-draw кнопки рисуются в `on_draw_item`, фон `EDIT` — в `on_ctl_color`.
- **Таймеры.** Собственные таймеры виджетам не нужны: панель сама тикает раз в 500 мс и вызывает `on_timer` у всех виджетов. Не вызывайте `win::start_timer` в `on_create` — используйте общий `on_timer` (если очень нужен свой таймер, id согласуйте с хостом, а останавливайте в `on_destroy`).
- **Меню.** Свои пункты возвращайте из `menu_items()` с `id >= 100` и обрабатывайте в `on_menu()`. ПКМ по карточке открывает меню хоста: «Цвет фона…», разделитель, ваши пункты, разделитель, «Закрыть виджет» (id 1 и 9 заняты хостом). ПКМ по внутренним элементам обрабатывайте в `on_rclick()`: возврат `true` подавляет меню карточки.
- **Состояние** храните в `ctx.cfg.options`: `opt_str`/`set_str`, `opt_bool`/`set_bool`, `opt_items`/`set_items`. После изменений вызывайте `ctx.save()` — конфиг сохранится после возврата из обработчика.
- После изменения состояния, влияющего на отрисовку, вызывайте `win::invalidate(ctx.hwnd)` (это окно панели).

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
        p.fill_rounded(rc, bg, win::CARD_RADIUS);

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

Если виджету нужна переменная высота (например, сворачивание):

```rust
use crate::config::WidgetConfig;

fn desired_height(&self, cfg: &WidgetConfig) -> Option<i32> {
    Some(if cfg.opt_bool("open") { 260 } else { 96 })
}

// при изменении состояния, влияющего на высоту:
ctx.request_layout();
```

Если виджету нужны дочерние контролы (поле ввода, кнопка):

```rust
fn on_create(&mut self, ctx: &mut Ctx) {
    let id = ctx.ctrl_id(1); // локальный номер 1 -> глобальный id в слоте виджета
    // CreateWindowExW(..., parent = ctx.hwnd, hMenu = id, ...)
}

fn on_layout(&mut self, ctx: &mut Ctx) {
    // передвинуть контрол под текущую карточку (координаты панели, физ. пиксели)
    let rc = win::rect(
        ctx.card.left + win::sc(10, ctx.dpi),
        ctx.card.top + win::sc(10, ctx.dpi),
        ctx.card_w() - win::sc(20, ctx.dpi),
        win::sc(26, ctx.dpi),
    );
    win::move_window(self.edit, &rc);
}

fn on_destroy(&mut self, _ctx: &mut Ctx) {
    // уничтожить свои дочерние контролы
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
    color: crate::win::CARD_BG,
    create: || Box::new(crate::widgets::note::Note),
},
```

(Если у обработчика есть конструктор `pub fn new() -> Box<dyn WidgetHandler>`, можно указать `create: crate::widgets::note::Note::new` — как в `registry()` у остальных виджетов.)

## 7. CHANGELOG.md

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

## 8. Чеклист перед завершением работы

- [ ] `cargo build --release` проходит без ошибок (если менялся код).
- [ ] Приложение запускается: `target\release\desktop-app.exe` стартует и процесс остаётся жив.
- [ ] **После каждого значимого действия сделан коммит и выполнен `git push origin main`.**
- [ ] `CHANGELOG.md` пополнен строками по своим коммитам (с учётом правила «хеш — следующим коммитом»).
- [ ] Всё запушено: `git push origin main` (локальный `HEAD` совпадает с `origin/main`).
- [ ] Новых зависимостей нет; прямые вызовы WinAPI не появились вне `src/win.rs`; `DestroyWindow`/`ShowWindow`/`SetWindowPos` для окон панели/диспетчера/трея не вызываются под borrow `App`; кириллица не передавалась через shell-команды.

## 9. Обзор паттернов

- **Панель.** Единое закреплённое окно класса `DESKTOPAPP_PANEL` по центру экрана: `panel.margin_percent` (по умолчанию 15) задаёт отступ от краёв, то есть панель занимает 70%×70%. Акрил включается `win::enable_acrylic` (composition attributes `SetWindowCompositionAttribute` + на Win11 DWM backdrop и скругление углов; фолбэк — сплошной `PANEL_BG`). `PanelState` хранит DPI, раскладку `cards: Vec<(id, RECT)>`, наведение (`hover`, `hover_close`), прокрутку (`scroll`, `max_scroll`), флаг `acrylic` и состояние ПКМ-меню.
- **Виджет.** `WidgetInstance` больше не содержит `hwnd`: это `kind`, `cfg`, `handler: Box<dyn WidgetHandler>` и `ctrl_base` (база id дочерних контролов). Экземпляры живут в `App.widgets: Vec<Rc<RefCell<WidgetInstance>>>`; `GWLP_USERDATA` для виджетов не используется — виджет не окно.
- **Раскладка.** `compute_layout()` в `src/main.rs` считает колонки (2–6 по ширине панели), высоты через `desired_height` и складывает прямоугольники карточек в `panel_state.cards`; `relayout()` пересчитывает раскладку, шлёт всем `on_layout` и инвалидирует панель. Виджет, меняющий высоту в рантайме, вызывает `ctx.request_layout()`.
- **Диспетчеризация.** `panel_dispatch(id, |ctx, handler| ...)` находит виджет по id, собирает `Ctx` (`hwnd` панели, `dpi`, `cfg`, `card`, `ctrl_base`) и вызывает метод `WidgetHandler` без удержания borrow `App`. Если обработчик вызвал `ctx.save()`, конфиг сохраняется после возврата; `ctx.request_layout()` запускает `relayout()`. При отрисовке и таймере панель обходит виджеты через `try_borrow_mut()` и пропускает занятые (модальное меню/диалог).
- **Маршрутизация сообщений.** `panel_proc` в `src/main.rs` определяет карточку под курсором (`card_at`) и шлёт `on_click`/`on_rclick`/`on_mousemove`/`on_wheel`; «×» в правом верхнем углу карточки закрывает виджет (`remove_widget`). `WM_COMMAND`/`WM_DRAWITEM`/`WM_CTLCOLOREDIT` дочерних контролов маршрутизируются по id: `route_ctrl(gid)` ищет виджет по диапазону `[ctrl_base, ctrl_base + 100)`, локальный id передаётся в `on_command`/`on_draw_item`. Дочерние контролы создаются на окне панели с id `ctx.ctrl_id(local)`.
- **Отрисовка.** Хост при отрисовке карточки ставит скруглённую область отсечения (`win::clip_round`, радиус `CARD_RADIUS = 12` лог. ед.) и вызывает `on_paint(&mut ctx, &p, card)`. Виджет заливает `rc` (обычно `p.fill_rounded(rc, ctx.cfg.color, win::CARD_RADIUS)`), содержимое раскладывает от `rc.left`/`rc.top`. `WM_ERASEBKGND` подавлен хостом; хост рисует кнопку «×» под курсором и индикатор прокрутки панели.
- **Меню.** ПКМ по карточке: «Цвет фона…», разделитель, пункты `menu_items()` (id >= 100), разделитель, «Закрыть виджет». `on_rclick` возвращает `true`, если виджет сам обработал ПКМ (по задаче, плитке) и меню карточки показывать не нужно. ПКМ по стеклу панели — меню фона: «Диспетчер виджетов», «Добавить: <тип>», «Скрыть панель», «Выход». Трей: ЛКМ — показать/скрыть панель, ПКМ — меню (диспетчер, скрыть/показать панель, добавить виджеты, выход).
- **Конфиг.** `AppConfig { widgets, next_id, panel }`; `PanelConfig { margin_percent = 15, hidden }`; `WidgetConfig` хранит `id`, `kind`, `color` и `options` (старые поля `x`, `y`, `w`, `h`, `topmost` читаются, но игнорируются). Произвольные опции — в `cfg.options` через `opt_*`/`set_*`; схема эволюционирует через `serde(default)`.
- **Палитра и DPI.** Apple/iOS-палитра в `src/win.rs`: `ACCENT = 0x0A84FF`, `CARD_BG = 0x232329`, `PANEL_BG = 0x1C1C22`, `LIGHT_TEXT = 0xF5F5F7`, `DARK_TEXT`, `DANGER = 0xFF453A`, `TILE_COLORS`, `CARD_RADIUS = 12`; хелперы `blend`, `text_of`, `dim_of`, `hover_of`, `input_of`. Размеры и координаты в коде — в логических единицах 96 DPI; переводите их в пиксели через `p.sc(v)` или `win::sc(v, ctx.dpi)`. Не хардкодьте пиксели.
