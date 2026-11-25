# Проверки Campfire

```bash
cargo fmt --all -- --check
cargo check --workspace --all-targets --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked --no-run
```

Desktop-тесты на Windows запускаются через `tools/run-local-tests.ps1`,
а GUI-сценарии через `tools/run-ui-fixture.ps1`, с постоянным `-Slot 1`
или `-Slot 2`. Сборка дистрибутива проверяется командой
`./build.ps1 -SkipInstall`. GPU и WASAPI-тесты запускаются на подходящем
оборудовании отдельно. [Сценарии проверки](test-runners.md).

Crate Domain проверяет переходы звонков без GUI. В Application есть проверка
редактирования Unicode-имени, в Presentation — сохранения, повторной попытки
и запроса закрытия. Тест JSON-адаптера сравнивает сохранённый профиль,
включая поля за пределами редактора. Windows CI выполняет тесты Workspace.
