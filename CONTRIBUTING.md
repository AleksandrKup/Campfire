# Как участвовать в разработке

Для старта выберите небольшую задачу с воспроизводимым результатом. Архитектура приложения
описана в [карте модулей](docs/architecture.md), правила работы с исходниками — в [AGENTS.md](AGENTS.md).

Об ошибках в обычных сценариях можно сообщать через [Issues](https://github.com/AleksandrKup/Campfire/issues).
Для уязвимостей используйте [отдельный порядок](SECURITY.md). Пожалуйста, не отправляйте реальные
приглашения, профили, ключи и снимки экрана с адресами участников.

Вклад в код и документацию принимается на условиях [Apache-2.0](LICENSE).
Для сторонних материалов укажите источник и лицензию. Перед отправкой коммитов
проверьте адрес автора. Для приватности можно использовать
[адрес noreply от GitHub](https://docs.github.com/en/account-and-profile/how-tos/email-preferences/setting-your-commit-email-address).

## Получение исходников

```sh
git clone https://github.com/AleksandrKup/Campfire.git
cd Campfire
git switch -c fix/short-description
```

Начинайте от актуальной `main`. Для новой функции используйте префикс `feature/`, для исправления — `fix/`.
Если у вас уже есть рабочая копия, проверьте `git status` перед переключением ветки.

## Сборка

Версия Rust для выпусков указана в [tools/rust-version.txt](tools/rust-version.txt).
Установите инструменты Rust с компонентами `rustfmt` и `clippy`. Для первого получения зависимостей
Cargo понадобится доступ к сети. Сохраняйте `Cargo.lock` в репозитории.

### Windows x64

Нужны Git, PowerShell 7, Rust с целью `x86_64-pc-windows-msvc`, Visual Studio C++ Build Tools
и Windows SDK. В корне репозитория выполните следующие команды.

```powershell
rustup toolchain install (Get-Content tools/rust-version.txt) --component rustfmt --component clippy
rustup override set (Get-Content tools/rust-version.txt)
./build.ps1 -SkipInstall
```

Результат — `dist/Campfire.exe`. Параметр `-SkipInstall` сохраняет установленное приложение без изменений.
Для установки в собственный каталог используйте `./install.ps1 -InstallDirectory <путь>`.
В RustRover есть общая конфигурация **Campfire Build** для сборки через Cargo.

### Ubuntu 24.04 amd64

В чистой среде установите системные зависимости. Список для сборочного образа поддерживается
в [install-dependencies.sh](tools/linux-release/install-dependencies.sh). Сам скрипт предназначен
для контейнера и меняет его настройки APT.

```bash
sudo apt update
sudo apt install build-essential binutils ca-certificates clang cmake git libclang-dev nasm pkg-config python3 \
  fonts-noto-color-emoji libasound2-dev libdrm-dev libegl1-mesa-dev libgbm-dev libgl-dev \
  libpipewire-0.3-dev libpulse-dev libva-dev libwayland-dev libwebkit2gtk-4.1-dev \
  libx11-dev libxcb-randr0-dev libxcb-shm0-dev libxcb-xfixes0-dev libxcursor-dev \
  libxi-dev libxkbcommon-dev libxkbcommon-x11-0 libxrandr-dev
rustup toolchain install "$(cat tools/rust-version.txt)" --component rustfmt --component clippy
rustup override set "$(cat tools/rust-version.txt)"
python3 tools/linux-release/build_paths.py cargo build --locked --release --package campfire --bin campfire
```

Обычный путь к программе — `target/release/campfire`. При заданном `CARGO_TARGET_DIR` ищите её в
каталоге `release` этого кэша. Подготовка пакетов описана в [инструкции для выпусков](docs/public-releases.md).

Если в старом кэше остались абсолютные пути в диагностике Opus, выполните
`cargo clean --release --package opus-codec` и повторите сборку. При собственном
`CMAKE_TOOLCHAIN_FILE` подключите в нём `tools/linux-release/opus-diagnostics.cmake`.

## Локальные проверки

Сборки и тесты выполняются локально. Для каждого изменения проверьте форматирование,
запустите Clippy и выберите сценарии для затронутого модуля.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
```

| Система | Быстрая проверка | Полный набор |
| --- | --- | --- |
| Windows | `./tools/run-local-tests.ps1 -Slot 1` | `./tools/run-local-tests.ps1 -Slot 1 -Suite full` |
| Ubuntu | `bash tools/run-local-tests.sh` | `CAMPFIRE_TEST_SUITE=full bash tools/run-local-tests.sh` |

Для проверки интерфейса на Windows используйте `./tools/run-ui-fixture.ps1 -Slot 2 -FixtureName smoke`.
Тестовые профили изолированы. Для больших изменений сети, хранения, звука или видео запустите
полный набор и [подходящие проверки устройств](docs/testing.md). Для проверки связи через интернет
используйте [сценарий на двух ПК](docs/collaboration.md).

У проекта два постоянных пути для тестовых программ. Смотрите [правила запуска и работы с кэшем](docs/test-runners.md).
В общей папке `target` могут находиться рабочие копии и диски виртуальных машин. Перед очисткой
проверьте `git worktree list` и `git status`. Не удаляйте общий `target` целиком.

## Pull Request

- Опишите изменение для пользователя и способ повторить проверку. Укажите платформы и оставшиеся ограничения.
- При изменении интерфейса проверьте [русский и английский переводы](assets/locales/README.md).
- После обновления зависимостей проверьте [каталоги лицензий](docs/third-party-notices.md).
- Перед отправкой выполните `git diff --cached --check` и просмотрите состав коммита.
  Не включайте профили, ключи, данные реальных комнат и локальные сборки.
- Отправьте свою ветку и создайте Pull Request в `main`. Обсуждение конкретной правки ведите в её PR.
