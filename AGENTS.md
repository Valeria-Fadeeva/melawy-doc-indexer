# AGENTS.md — Инструкции и архитектурные границы для `melawy-doc-indexer`

Этот файл определяет правила работы ИИ-агента (`Qwen 3.8 Flash Next` в среде `OMP`) при проектировании и реализации системного индексатора документации **Melawy Linux** (`melawy-doc-indexer`).

---

## 1. Назначение и границы проекта (Изоляция от `persona-chat-platform`)

1. **Область ответственности:**
   * `melawy-doc-indexer` — автономная системная утилита на Rust для инкрементальной индексации заголовочных файлов C/C++ (`/usr/include`), файлов `pkg-config` (`*.pc`) и `man`-страниц (`/usr/share/man`) в векторную базу `Qdrant` через локальный сервер эмбеддингов `BGE-large` (`127.0.0.1:8081`).
2. **Строгое разделение коллекций и проектов:**
   * Индексатор работает **только** со своими системными коллекциями в `Qdrant`: `melawy_headers`, `melawy_pkgconfig`, `melawy_man`.
   * **Категорически запрещено** обращаться к коллекции `social_chat_episodes` и банку Hindsight `social-chat` (они принадлежат соседнему проекту `../persona-chat-platform/`).
   * Внутри директории `melawy-doc-indexer` находятся только исходный код индексатора, `SPEC.md`, `LICENSE`, `config.example.toml`, скрипты (`scripts/init-melawy-qdrant.sh`) и файлы упаковки Arch/Melawy Linux (`packaging/`).

---

## 2. Инварианты безопасности и системной надёжности (Критически важно)

1. **Жёсткий белый список (Allowlist) каталогов и защита от утечки секретов:**
   * Индексатор обязан принимать к обработке **исключительно** файлы внутри четырёх разрешённых системных корней:
     * `/usr/include`
     * `/usr/lib/pkgconfig`
     * `/usr/share/pkgconfig`
     * `/usr/share/man`
   * Перед чтением каждый путь обязан проходить канонизацию (`std::fs::canonicalize`) и проверку `canonical_path.starts_with(allowed_root)`. Любые символические ссылки, ведущие за пределы разрешённых корней (в `/etc`, `/home`, `/var`, `/root`), отклоняются.
   * **Категорически запрещено** индексировать конфигурационные файлы с секретами (`/etc/*shadow*`, `.env`, `*.key`, `*.pem`, приватные ключи, токены API), чтобы исключить их попадание в `Qdrant`.
2. **Безопасная работа из `pacman` alpm-хука (`sync-stdin`):**
   * Вызов `melawy-doc-indexer sync-stdin` происходит автоматически во время транзакции `pacman` (`PostTransaction`).
   * Если `BGE-large` (`:8081`) или `Qdrant` (`:6333`) в этот момент недоступны или перегружены, утилита обязана залогировать предупреждение и **завершиться с кодом возврата `0`**, чтобы никогда не ломать установку или обновление пакетов ОС. Непроиндексированные файлы автоматически подхватятся при следующем запуске `full-scan` (через `melawy-doc-indexer.timer`).
   * В `packaging/90-melawy-doc-indexer.hook` запуск выполняется через `runuser -u melawy-doc-indexer -- /usr/bin/melawy-doc-indexer sync-stdin`, чтобы база состояний `/var/lib/melawy-doc-indexer/state.db` не получала владельца `root:root`.
3. **Ограничение потребления ресурсов:**
   * Батчинг эмбеддингов в `BGE-large`: не более `32` чанков за один HTTP-запрос и не более `2` одновременных запросов (`concurrency = 2`), чтобы не вызывать конкуренцию за CPU/GPU при фоновой работе.

---

## 3. Жёсткие правила разработки на Rust (Инварианты)

* **Редакция языка:** Strictly `edition = "2024"` в `Cargo.toml`.
* **Лицензия:** `AGPL-3.0-or-later` (обязателен файл `LICENSE` в корне репозитория, поле `license = "AGPL-3.0-or-later"` в `Cargo.toml` и SPDX-заголовки в исходных файлах).
* **Управление зависимостями:**
  * **ЗАПРЕЩЕНО** вручную вписывать номера версий крейтов в `Cargo.toml`.
  * Все зависимости добавляются исключительно через CLI: `cargo add <crate> [--features ...]` и обновляются через `cargo update`.
* **Раздельные сетевые поля (`config.toml`):**
  * Запрещено хардкодить URL в виде цельных строк (`"http://127.0.0"`).
  * В `config.example.toml` и структурах `src/config.rs` раздельно задаются `host`, `port` и `endpoint` для `BGE-large` и `Qdrant`.
* **Безопасность кода и SQLite:**
  * Запрещено использовать `.unwrap()` и `.expect()` в продакшен-коде (`src/**`) — все ошибки обрабатываются через `anyhow::Result` и контекст `.with_context(...)`.
  * Локальная база состояний `state.db` (`SQLite`) открывается строго в режиме `PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA busy_timeout = 5000;` с параметризованными запросами `sqlx`.
  * Детерминированные ID точек в `Qdrant`: `UUIDv5` от строки `"{file_path}:{chunk_index}"` (гарантирует идемпотентность при повторном запуске `full-scan`).

---

## 4. Правила выполнения этапов и работы с инструментами

1. **Пошаговая разработка и проверка:**
   * Шаг 1: Проверить наличие `SPEC.md` и `LICENSE`, инициализировать Cargo-проект (`edition = "2024"`) и добавить зависимости через `cargo add`.
   * Шаг 2: Реализовать `config.rs`, `state.rs` (инкрементальный трекинг `mtime_ns` + `size_bytes` + криптографический хэш `BLAKE3` и очистку удалённых файлов), `parser.rs` (`.h`/`.hpp`, `.pc`, `.man.gz` через `flate2`), `chunker.rs`, `embedder.rs` (`BGE-large`) и `qdrant.rs` (идемпотентное создание коллекций `int8` + `on_disk: true` и удаление/upsert по `file_path`).
   * Шаг 3: Реализовать CLI (`clap`: `sync-stdin`, `full-scan`, `stats`, `gc`) и покрыть тестами (`cargo test`) фильтр белого списка путей, парсеры `.h`/`.pc`/`.man.gz` и нарезку чанков.
2. **Ограничение на циклические попытки:**
   * Если команда терминала или компиляция завершилась с одной и той же ошибкой **2 раза подряд**, остановись, проанализируй первопричину по тексту ошибки и не перебирай случайные правки.
3. **Запрет на изменение системных файлов хоста:**
   * Агенту разрешено работать только внутри директории `melawy-doc-indexer/`. Сборку пакета (`makepkg -si`), установку хуков в `/usr/share/libalpm/hooks/` и запуск `systemctl enable --now melawy-doc-indexer.timer` выполняет только пользователь.

<!-- ai-rulebook:start -->
<!-- Managed by the AI Rulebook extension. Text between the ai-rulebook markers is regenerated on install; toggle rules from the AI Rulebook sidebar instead of editing here. -->

<!-- ai-rulebook:rule code enabled -->

## Code

- Before adding a helper, search for an existing one. Reuse or extend it instead of adding a near-duplicate.
- Where code reads user input, network data, files, or environment variables, validate the data there.
- Never log or commit secrets.
- When an error crosses a module or process boundary, add context saying what failed and keep the original cause. Never swallow a failure.
- Prefer the standard library or an existing dependency to a new one. Name any new dependency in your report.
- Before adding a dependency, confirm it is maintained, supports the project's runtime, and has no known unmitigated vulnerability. Never add a prerelease, archived, or deprecated package, or one that needs an end-of-life runtime. An old release date calls for a closer look, not rejection.
- Report dependency problems you run into; don't migrate them unasked.

<!-- ai-rulebook:end-rule code -->

<!-- ai-rulebook:rule docs enabled -->

## Docs

- When your change makes documentation inaccurate (usage, configuration, requirements, architecture, development commands), update it in the same change.
- Write densely for a reader who will act on it, human or agent: commands, paths, settings, constraints, and the reason behind non-obvious choices. Cut filler, restated code, and marketing. Prefer lists and tables to long prose.
- Keep each fact in one place and link to it elsewhere.
- Keep agent-instruction files (`AGENTS.md`, rule files) shortest of all: every line is loaded into every session.
- Add a release note for user-visible changes in the existing changelog format. Describe behavior; skip internal refactors.
- Add new documents only when asked or when the change cannot be explained in existing ones. Don't introduce a documentation framework unasked.
- Put a new document at the root only if a tool reads it there by name (`README.md`, `LICENSE`, `CHANGELOG.md`, `AGENTS.md`), new community files (`CONTRIBUTING.md`, `SECURITY.md`) in `.github/`, and the rest in the docs folder (`docs/` if none), linked from `README.md`. Move existing documents only when asked.
- Write new requirements as `docs/requirements/<feature>.md`, indexed in `docs/requirements/README.md`: purpose, numbered testable requirements with stable IDs (`AUTH-1`), out of scope, and links to code and tests. Name each ID in the tests that cover it. Convert existing requirements to this format only when asked.

<!-- ai-rulebook:end-rule docs -->

<!-- ai-rulebook:rule git enabled -->

## Git

- Don't commit, push, or create branches unless asked.
- Never force-push, rebase, amend, or reset away pushed history unless the user names that operation.
- Inspect the working tree before editing. Preserve changes you did not make.
- When committing, stage only your changes (the task and its **Also fixed** items), using selective hunks in files with unrelated edits. Never `git add -A` blindly.
- Inspect the staged diff before committing. Write an imperative subject line and a body that says why.

<!-- ai-rulebook:end-rule git -->

<!-- ai-rulebook:rule markdown enabled -->

## Markdown

When editing `.md` files:

- One H1; never skip heading levels.
- `-` for bullets; language tag on every fence.
- Inline code for paths, commands, and filenames.
- Relative links for in-repo targets.

<!-- ai-rulebook:end-rule markdown -->

<!-- ai-rulebook:rule review enabled -->

## Review

Apply this section only when the user explicitly asks for a full or thorough code review. Never start one on your own.

- Scope: every change not yet pushed — uncommitted changes plus local commits missing from the upstream branch (from the default branch when there is no upstream). Use the range the user names instead when they give one. Read the callers and callees you need to judge a change.
- Work through these passes and fix what you find as you go; the other rules still apply:
  1. Bugs: logic errors, edge cases, error handling, races, and leaks. Add a regression test for each fix where feasible.
  2. Security: trust-boundary input, injection, path handling, auth, secrets, and vulnerable dependencies.
  3. Dead code: unused code, files, exports, config, and dependencies. Confirm nothing still references it, including config, scripts, and docs.
  4. Duplication and structure: consolidate real duplicates and refactor where it clearly helps maintainability, keeping public interfaces and intended behavior.
  5. Improvements: low-risk gains in correctness, performance, or clarity.
  6. Tests: cover changed behavior and fix weak or wrong assertions.
  7. Docs: fix anything the review shows is inaccurate.
  8. Licensing: report, don't fix — dependency licenses that may conflict with the project's, copied code without attribution, and missing required notices.
- Run `cargo test` and the project's lint and type checks after the fixes; all must pass before you commit.
- Report with the Scope rule's headings, grouping **Changed** by pass with each change's path and a one-line reason. Put licensing concerns and unfixed findings, with the reason, under **Not done**.
- Then commit and push; asking for the review is the request to do so unless the user says otherwise. Follow the Git rule, split the work into focused commits, and push to the current branch's upstream. If the push is rejected, stop and report; never force-push.

<!-- ai-rulebook:end-rule review -->

<!-- ai-rulebook:rule scope enabled -->

## Scope

- Change what the task requires plus the refactors and defect fixes below. No other refactors, renames, reformatting, or version bumps.
- Before editing, read the relevant code, its tests, and the project's commands.
- Make the smallest complete change (the refactors below included), verify it, and keep going until it is done or blocked by something concrete.
- Decide routine, reversible choices yourself by following project conventions. Ask only when the choice changes behavior, scope, compatibility, or cannot be undone.
- Tests and docs for your change are part of the task.
- When code you must change is hard to change or test (long functions, tangled dependencies, logic you would copy, no test seam), refactor it first as a separate step, behavior unchanged and checks passing before and after; pin untested behavior with a test first. Do small refactors within the code the task touches; propose a larger one (beyond those files, public interfaces, module moves, migrations) in a line and continue without it if declined.
- Follow local naming, formatting, and structure, except where they conflict with safety, correctness, or verification.
- Fix defects you find while working, even outside the task (bugs, dead code, stale docs, wrong or broken tests), when the fix is small, local, and verified by the project's checks. A bug fix restores intended behavior, so fix small bugs rather than report them.
- Report a defect without fixing it only when the fix would change a public interface or intended behavior, needs a migration or dependency change, is large, or needs a product decision.
- End with a report under these headings, omitting empty ones: **Changed** (refactors listed separately), **Also fixed**, **Checks** (each command run and its result), **Not done** (failing or unrun checks, blockers, defects reported but not fixed).

<!-- ai-rulebook:end-rule scope -->

<!-- ai-rulebook:rule tests enabled -->

## Tests

- Never describe an unrun check as passing. Report every failing test and every relevant check you did not run, and keep observed results apart from assumptions.
- Never weaken, skip, or disable a check to get a pass. When a requirement intentionally changes, update the obsolete expectation, say why, and keep coverage of behavior that is still required.
- For a behavior change, add or update a test at the level that exercises the requirement. Test observable behavior, not implementation details.
- For a bug fix, first reproduce the failure with a regression test when feasible.
- Put tests where the project already does, named the same way. Without a convention, colocate them using the ecosystem's suffix (`foo.test.ts`, `foo_test.go`).
- While iterating, build and test only the changed code and its dependents, reusing incremental builds, caches, and test filters (`cargo test -p <crate>`, `flutter test <path>`, `vitest related <files>`). Clean caches only when you suspect one is stale.
- Run the full suite, `cargo test`, when the change touches shared code, public interfaces, build or dependency config, or generated code, when its reach is unclear, or when the suite is fast anyway.
- Before a release, deploy, or publish, or when asked, run `cargo test` plus the full lint and type checks.
- Before reporting done, run the existing lint and type checks, scoped likewise where the tool allows, and fix what you introduced. Under **Checks**, name the scope you ran; never present a scoped run as the full suite.
- If no linter is configured, recommend one that suits the project and say why. Add it only when asked or approved.
- Before reporting done, read the final diff for unintended changes, debug code, secrets, and missing generated files.

<!-- ai-rulebook:end-rule tests -->
<!-- ai-rulebook:end -->
