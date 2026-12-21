# AGENTS.md — правила для ИИ-агентов

Этот файл — обязательная инструкция для любого ИИ-агента, который работает с репозиторием **Desktop App**. Прочитайте его целиком до начала правок. Главная цель — не сломать сборку, кодировку, реентерабельность WinAPI и журнал изменений.

## 1. Контекст, стек и команды

- **Что это:** лёгкая утилита виджетов для рабочего стола Windows: часы, календарь, задачи, приложения, папка. Все виджеты — карточки внутри единой закреплённой полупрозрачной панели в центре экрана.
- **Стиль:** минимализм; тёмные сплошные карточки со скруглёнными углами на акриловом стекле, без рамок и декора, Apple-стилистика; интерфейс на русском.
- **Стек:** Rust (edition 2021), WinAPI через `windows` 0.58, `serde`/`serde_json`.
- **Сборка:** `cargo check` для быстрой проверки; `cargo build --release` для релиза.
- **Запуск:** `target\release\desktop-app.exe` (панель на слое рабочего стола под всеми окнами: `WS_EX_NOACTIVATE` + `HWND_BOTTOM` через `WM_WINDOWPOSCHANGING`, иконка в трее; при пустом конфиге открывается диспетчер; при старте в stderr печатается `desktop-app: acrylic=true|false`).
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

**Отрисовка диспетчера.** `paint_manager` в `src/manager.rs` обходит активные виджеты через `try_borrow()`: занятый виджет (модальное меню/диалог) пропускается, но геометрия списка сохраняется (`y += ROW`, `idx += 2`) — строки не прыгают и не съезжают.

**Отложенное сохранение конфига.** `App::save()` (`src/main.rs`) проверяет виджеты через `try_borrow()`: если какой-то занят, он ставит `save_pending = true` и откладывает запись. Дописать конфиг помогает `flush_pending_save()` — она вызывается в конце `panel_dispatch` и на общем таймере `WM_TIMER`. Не зовите `App::save()` напрямую там, где виджет может быть занят: меняйте состояние через `Ctx`/`ctx.save()` и дайте хосту сохранить конфиг.

**Возврат фокуса после меню.** `win::track_menu` запоминает прежнее foreground-окно (`GetForegroundWindow`), показывает меню и после закрытия возвращает фокус ему (`SetForegroundWindow(prev)`), если он ушёл к владельцу меню: панель на слое рабочего стола не должна красть фокус.

**Экранные координаты в `WM_CONTEXTMENU`.** `LPARAM` там содержит экранные координаты, которые на мультимониторных системах бывают отрицательными; читайте их через `win::lp_xy_signed(lp)`, а не через беззнаковый `win::lp_xy` (он только для клиентских координат).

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

## 7. Роли агентов

Конвейер из трёх ролей для будущих сессий: **дизайнер → кодер → тестер**. Каждая роль передаёт результат следующей.

- **Дизайнер.** Не трогает код и git — только ведёт `DESIGN.md`: материалы, типографика, сетка, моушн (§1–6), delta-лист правок (§7) и чек-лист приёмки (§9). Сверяет фактические значения с кодом (`src/win.rs`, `src/main.rs`, `src/widgets/*.rs`), помечает пункты «факт» / «цель» / «в работе». Результат — обновлённый `DESIGN.md` и приоритизированный delta-лист (P1/P2/P3) с файлом, функцией и конкретным предложением по правке.
- **Кодер.** Применяет delta-лист `DESIGN.md` и ТЗ. Каждый значимый шаг: сборка (`cargo check`, `cargo build --release`) → коммит сообщением на русском через файл (`git commit -F <файл>`, §4) → немедленный `git push origin main`. Новые WinAPI-вызовы — только обёртками в `src/win.rs` (§2); реентерабельность — по §5.
- **Тестер/QA.** Прогоняет: `cargo build --release`; `tools\verify.ps1 -Widgets 1`, `-Widgets 5`, `-Widgets 10` (все PASS, exit 0; **не запускать два `verify.ps1` параллельно** — два экземпляра панели дают ложный FAIL в z-order-проверке); лог акрила из stderr (`desktop-app: acrylic=true|false`); интерактивную матрицу PostMessage-симуляций — ввод текста с активацией панели, меню карточки и фона, «×», шестерёнка, трей-тогл `hidden`, стресс быстрых добавлений/удалений, старый формат конфига без `panel`; чек-лист `DESIGN.md` §9. Мелкие баги чинит сам с коммитом и пушем (`fix: ...`), серьёзные — документирует в отчёте. После всех тестов: процессов `desktop-app.exe` не осталось, конфиг пользователя восстановлен (try/finally), docs-файлы не тронуты.

### Известные упрощения (backlog)

P3-пункты, осознанно отложенные (из отчёта тестера); фиксируем, чтобы не потерять:

- **Порог `win::text_of`** (`src/win.rs`, `text_of`): `lum(bg) > 0.55` — на пользовательских средне-серых карточках (luma ≈0.47–0.55) выбирается светлый текст с контрастом 3.4–4.5:1. Вариант: снизить порог до ~0.45 или считать WCAG-относительную яркость с гаммой.
- **Белый «×» на `DANGER`** (`src/main.rs`, `paint_panel`, hover-«×»): контраст 3.41:1 — приемлемо для пиктограмм (≥3:1). Вариант: `DARK_TEXT` на `DANGER` (5.29:1) или осознанно оставить белый как иконку.
- **Ползунок внутренней прокрутки** (`src/widgets/tasks.rs`, `apps.rs`, `src/main.rs`): `blend(bg, fg, 0.30)` даёт 2.58:1 к фону карточки (ниже 3:1). Вариант: `blend(bg, fg, 0.40)` → 3.51:1.
- **Удаление занятого виджета из диспетчера** (`src/manager.rs` → `remove_widget` в `src/main.rs`): пока у виджета открыт модальный диалог/меню (`try_borrow_mut` не удался), удаление молча игнорируется. Вариант: откладывать удаление до освобождения виджета или визуально показывать занятость.
- **Формулировка пустого состояния задач** (`src/widgets/tasks.rs`, `on_paint`): «Пока нет задач — добавь ниже» — согласовать с дизайн-спекой (delta №6 предлагает «Нет задач — добавьте первую»). Вариант: решить на стороне дизайнера и поправить строку.

## 8. CHANGELOG.md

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

## 9. Чеклист перед завершением работы

- [ ] `cargo build --release` проходит без ошибок (если менялся код).
- [ ] Приложение запускается: `target\release\desktop-app.exe` стартует и процесс остаётся жив.
- [ ] **После каждого значимого действия сделан коммит и выполнен `git push origin main`.**
- [ ] `CHANGELOG.md` пополнен строками по своим коммитам (с учётом правила «хеш — следующим коммитом»).
- [ ] Всё запушено: `git push origin main` (локальный `HEAD` совпадает с `origin/main`).
- [ ] Новых зависимостей нет; прямые вызовы WinAPI не появились вне `src/win.rs`; `DestroyWindow`/`ShowWindow`/`SetWindowPos` для окон панели/диспетчера/трея не вызываются под borrow `App`; кириллица не передавалась через shell-команды.

## 10. Обзор паттернов

- **Панель.** Единое окно класса `DESKTOPAPP_PANEL` по центру экрана: `panel.margin_percent` (по умолчанию 15) задаёт отступ от краёв, то есть панель занимает 70%×70%. Окно создаётся с `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` (без `WS_EX_TOPMOST`) и живёт на слое рабочего стола под всеми окнами: при старте и показе — `win::send_to_bottom`, а `WM_WINDOWPOSCHANGING` принудительно ставит `HWND_BOTTOM` (`win::force_bottom_pos`), пока `input_active == false`. Акрил включается `win::enable_acrylic` (composition attributes `SetWindowCompositionAttribute` с тинтом `PANEL_TINT = 0x7D_32_2A_2A` — α≈49%, база `#2A2A32`; на Win11 дополнительно DWM backdrop `DWMSBT_TRANSIENTWINDOW` и скругление `DWMWCP_ROUND`; фолбэк — сплошной `PANEL_BG #1C1C22`). При старте в stderr печатается `desktop-app: acrylic=true|false`. `PanelState` хранит DPI, раскладку `cards: Vec<(id, RECT)>`, наведение (`hover`, `hover_pos`, `hover_close`, `hover_settings`), флаг `acrylic`, состояние ПКМ-меню (`rmenu_done`, `rmenu_target`), `input_active`, анимации (`anims`, `ghosts`, `anim_running`, `anim_ready`). Прокрутки панели и её индикатора нет.
- **Виджет.** `WidgetInstance` не содержит `hwnd`: это `kind`, `cfg`, `handler: Box<dyn WidgetHandler>` и `ctrl_base` (база id дочерних контролов). Экземпляры живут в `App.widgets: Vec<Rc<RefCell<WidgetInstance>>>`; `GWLP_USERDATA` для виджетов не используется — виджет не окно.
- **Раскладка.** `compute_layout()` в `src/main.rs` строит uniform-сетку: `cols = ceil(√n)`, ограничено `COLS_MAX = 6` и шириной (`CARD_MIN_W = 180` лог. ед.), порядок row-major; поля `LAYOUT_MARGIN = 20` (лево/право/низ), `LAYOUT_TOP = 32` (полоса под шестерёнку), промежуток `LAYOUT_GAP = 14`; все ячейки одинаковой ширины и высоты (`card_w`/`card_h` от клиентской области), поэтому карточки всегда в пределах панели. `relayout()` пересчитывает раскладку, запускает/останавливает анимационный таймер, шлёт всем `on_layout` и инвалидирует панель. Виджет, меняющий высоту в рантайме, вызывает `ctx.request_layout()`.
- **Анимации.** `CardAnim` (живая карточка: `start`, `current`, `target`, `t`) и `Ghost` (удалённая карточка: уменьшается и гаснет поверх живых, без хит-теста). Появление — из 65% размера (`APPEAR_SCALE = 0.65`) к 100% за `ANIM_DURATION = 0.28` с; удаление — ghost за `GHOST_DURATION = 0.22` с; рефлоу — старт с текущего `current` (прерываемый). Кривая — `win::ease_out_cubic`, без перелёта. Таймер `TIMER_ANIM` (id 2, 15 мс) запускается `sync_anim_timer()` только пока есть `anims`/`ghosts`, и останавливается по завершении; на холодном старте анимации выключены (`anim_ready` включается после первичного восстановления).
- **Шестерёнка настроек.** `settings_rect(dpi)` — прямоугольник `(6, 6, 24, 24)` лог. ед. в левом верхнем углу панели; рисуется в `paint_panel` (`hover_settings` подсвечивает фон и цвет `ACCENT`), хит-тест в `WM_MOUSEMOVE` и `WM_LBUTTONDOWN` выполняется ДО карточек (`card_at` не вызывается); ЛКМ открывает `open_manager()`.
- **Ввод текста и слой окна.** Панель не активируется (`WS_EX_NOACTIVATE`), но для набора в дочерние `EDIT` её временно поднимают: `WM_COMMAND` с `EN_SETFOCUS` ставит `input_active = true` и вызывает `win::foreground(hwnd)`; `EN_KILLFOCUS` или `WM_ACTIVATE` с `WA_INACTIVE` сбрасывают `input_active` и вызывают `win::send_to_bottom(hwnd)` — всё вне borrow `App`. Пока `input_active`, `WM_WINDOWPOSCHANGING` не опускает окно.
- **Диспетчеризация.** `panel_dispatch(id, |ctx, handler| ...)` находит виджет по id, собирает `Ctx` (`hwnd` панели, `dpi`, `cfg`, `card`, `ctrl_base`) и вызывает метод `WidgetHandler` без удержания borrow `App`. Если обработчик вызвал `ctx.save()`, конфиг сохраняется после возврата; `ctx.request_layout()` запускает `relayout()`. При отрисовке, таймере и в диспетчере занятые виджеты пропускаются через `try_borrow_mut()`/`try_borrow()`. В конце `panel_dispatch` и на `WM_TIMER` вызывается `flush_pending_save()`: если при `App::save()` виджет был занят, выставлен `save_pending`, и запись конфига доделывается, когда виджет освободился.
- **Маршрутизация сообщений.** `panel_proc` в `src/main.rs` определяет карточку под курсором (`card_at`) и шлёт `on_click`/`on_rclick`/`on_mousemove`/`on_wheel`; «×» в правом верхнем углу карточки закрывает виджет (`remove_widget`). `WM_COMMAND`/`WM_DRAWITEM`/`WM_CTLCOLOREDIT` дочерних контролов маршрутизируются по id: `route_ctrl(gid)` ищет виджет по диапазону `[ctrl_base, ctrl_base + 100)`, локальный id передаётся в `on_command`/`on_draw_item`. Дочерние контролы создаются на окне панели (через окно-посредник `win::create_child_host`) с id `ctx.ctrl_id(local)`. Экранные координаты в `WM_CONTEXTMENU` читаются через `win::lp_xy_signed`.
- **Отрисовка.** Хост при отрисовке карточки ставит скруглённую область отсечения (`win::clip_round`, радиус `CARD_RADIUS = 12` лог. ед.) и вызывает `on_paint(&mut ctx, &p, card)` (по анимируемому `current`-прямоугольнику). Виджет заливает `rc` (обычно `p.fill_rounded(rc, ctx.cfg.color, win::CARD_RADIUS)`), содержимое раскладывает от `rc.left`/`rc.top`. `WM_ERASEBKGND` подавлен хостом; хост рисует шестерёнку и кнопку «×» под курсором, а также призраков удалённых карточек.
- **Enter в полях ввода.** `win::subclass_enter(edit, cmd_id)` ставит сабкласс на `EDIT`: `VK_RETURN`/`WM_CHAR 13` публикует родителю `WM_COMMAND` с id кнопки (как клик по «+» в «Задачах» или «ОК» в переименовании «Папки»); `win::unsubclass_enter` снимается в `on_destroy`. Borrow `App` сабкласс не трогает.
- **Меню.** ПКМ по карточке: «Цвет фона…», разделитель, пункты `menu_items()` (id >= 100), разделитель, «Закрыть виджет». `on_rclick` возвращает `true`, если виджет сам обработал ПКМ (по задаче, плитке) и меню карточки показывать не нужно. ПКМ по стеклу панели — меню фона: «Диспетчер виджетов», «Добавить: <тип>», «Скрыть панель», «Выход». `win::track_menu` запоминает прежнее foreground-окно и возвращает ему фокус после закрытия меню. Трей: ЛКМ — показать/скрыть панель (`toggle_panel` → `set_panel_visible`: `ShowWindow` и `send_to_bottom` вне borrow `App`), ПКМ — меню (диспетчер, скрыть/показать панель, добавить виджеты, выход).
- **Конфиг.** `AppConfig { widgets, next_id, panel }`; `PanelConfig { margin_percent = 15, hidden }`; `WidgetConfig` хранит `id`, `kind`, `color` и `options` (старые поля `x`, `y`, `w`, `h`, `topmost` читаются, но игнорируются). Произвольные опции — в `cfg.options` через `opt_*`/`set_*`; схема эволюционирует через `serde(default)`.
- **Палитра и DPI.** Apple/iOS-палитра в `src/win.rs`: `ACCENT = 0x0A84FF`, `CARD_BG = 0x232329`, `PANEL_BG = 0x1C1C22`, `PANEL_TINT = 0x7D_32_2A_2A` (AABBGGRR: α 0x7D, база `#2A2A32`), `LIGHT_TEXT = 0xF5F5F7`, `DARK_TEXT`, `DANGER = 0xFF453A`, `TILE_COLORS`, `CARD_RADIUS = 12`; хелперы `blend`, `text_of`, `dim_of`, `hover_of`, `input_of`, `ease_out_cubic`. Размеры и координаты в коде — в логических единицах 96 DPI; переводите их в пиксели через `p.sc(v)` или `win::sc(v, ctx.dpi)`. Не хардкодьте пиксели.
