# Локальный выпуск Windows и Ubuntu

Обе сборки публикуются в [выпусках основного репозитория](https://github.com/AleksandrKup/Campfire/releases).
Тег версии `v<версия>` и тег обновления `windows-<номер>` должны указывать на один коммит.
Открытый ключ встроен в приложение. Закрытый ключ хранится только у издателя.

## Подготовка

1. Обновите версию в `apps/desktop/Cargo.toml`, затем `Cargo.lock` и [оба каталога лицензий](third-party-notices.md).
2. Увеличьте `BUILTIN_SEQUENCE` в `crates/updater/src/github.rs`. Номер обновления Windows растёт независимо от версии.
3. Проверьте изменения [локально](../CONTRIBUTING.md) и влейте PR в `main`. GitHub Actions оставьте выключенными.
4. Создайте аннотированный тег `v<версия>` на проверенном коммите `origin/main` и отправьте тег.
   На каждой платформе выберите этот тег в чистой рабочей копии. Сверьте `git rev-parse HEAD`.

## Windows x64

Передайте путь к ключу и номер обновления через локальные переменные PowerShell.

```powershell
./build.ps1 -SkipInstall -PublicRelease -SigningKeyFile $signingKeyFile -UpdateSequence $sequence
```

Сверьте размер и SHA-256 файла `dist/Campfire.exe` с манифестами. Проверьте подпись
`Campfire.update.json` опубликованным ключом. Не включайте ключ подписи в состав выпуска.

## Ubuntu 24.04 amd64

Помимо [зависимостей сборки](../CONTRIBUTING.md#ubuntu-2404-amd64) нужны `desktop-file-utils` и `dpkg-dev`.
Запустите из корня репозитория в Ubuntu.

```bash
export CAMPFIRE_RELEASE_PLATFORM=ubuntu-24.04
bash tools/linux-release/package.sh "$(git describe --exact-match --tags --match 'v[0-9]*')" "$(git rev-parse HEAD)" "$PWD/dist"
```

Проверьте метаданные пакета, обновление предыдущей версии в тестовом профиле и запуск из меню.

## Публикация

В `AleksandrKup/Campfire` создайте черновик выпуска с тегом `windows-<номер>` на коммите сборки.
Клиент читает подписанный манифест из `releases/latest/download/Campfire.update.json`,
а EXE запрашивает по номеру из манифеста в `releases/download/windows-<номер>/Campfire.exe`.
Приложите EXE, DEB, `Campfire.update.json`, `publisher.pub` и `SHA256SUMS`.
Сверьте размеры и контрольные суммы с локальными файлами, опубликуйте стабильный выпуск и проверьте
скачивание без авторизации. Для исправленного EXE используйте следующий номер.

Выпуск №58 (0.2.21) также доступен в прежнем канале для перехода установленных клиентов.
Оставьте его последним в том канале и сохраните прежние ссылки на манифест и EXE.
Последующие выпуски публикуйте только в основном репозитории.

Проверьте обновление в отдельном тестовом профиле Windows.

```powershell
./tools/run-local-tests.ps1 -Slot 1 -FixtureName update -BuildProfile release -TestArguments @(
    'portable_update::github::tests::signed_public_release_download', '--ignored', '--exact', '--nocapture'
)
```

В результате должны быть один выполненный тест, ожидаемый номер выпуска и точный размер EXE.
