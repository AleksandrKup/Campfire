# Структура Campfire

```text
Cargo.toml / Cargo.lock    виртуальный Workspace, один граф зависимостей
apps/
  desktop/                исполняемый пакет campfire, встроенные ресурсы
    Cargo.toml            версия и зависимости desktop
    build.rs              генерация ресурсов и происхождения сборки
    src/
      main.rs             точка входа процесса
      bootstrap.rs        выбор режима, блокировки, профиль и сборка адаптеров
    tests/slot/           интеграционные сценарии для постоянного тестового EXE
      main.rs             регистрация сценариев и связывание тестовых адаптеров
      build_info.rs       проверка манифеста именно исполняемого пакета
      audio/ и media/     звук, видеопоток, вход в дочерний процесс тестового EXE
      networking.rs       сценарии акторов с префиксом networking_fixtures::
      profile/            совместимость настроек и восстановление профиля
      voice_probe/        аппаратные сценарии голосового тракта
crates/
  domain/                 правила звонков, голосовые маршруты, сообщения и реакции
  application/            порты и сценарии доставки сообщений и очистки, настройки
    src/desktop.rs        порты трея, оверлея и сообщений горячих клавиш
    src/live_video.rs     источник кадра, сцена окна и слой для видеоплитки
    src/room/notice.rs    состояния доставки и причины ошибок для баннера комнаты
    src/room/admission.rs причины отказа при проверке приглашения, допуска и прав
    src/network_settings/binding.rs  причины сбоя UDP-привязки и выбора адаптера
    src/network_settings/upnp.rs  причины отказа при открытии и продлении внешнего UDP-порта
  audio/                  адаптеры CPAL, обработка микрофона, Opus и микшер
    src/devices.rs        выбор, открытие и перечисление устройств
    src/desktop_capture/  захват системного звука для трансляций
    src/voice_wire.rs     заголовки голосовых кадров CFO1 и пакетов CFVC
    src/voice_buffer.rs   буфер, компенсация задержек и статистика голоса
    src/playback.rs       микшер голоса, звука трансляций и уведомлений
  infrastructure/         переносимые пути, атомарный JSON, история переписки,
                          файловые адаптеры ОС и нативные события возобновления
    src/history/          JSON для личной переписки, JSONL для комнат
      rooms/              журнал, индекс ленты, реакции, правки, очистка и поиск
    src/attachments/      исходящие снимки, запись с докачкой, локальная проверка
    src/storage_usage/    инвентаризация и проверенное удаление локальных копий
    src/profile_avatar.rs  переносимый формат и кодек аватара
    src/profile_backup.rs  формат, шифрование и чтение резервной копии
    src/profile_keys/     IdentityStore, переносимые ключи и Windows DPAPI
    src/attachment_preview.rs  проверка SHA-256 и декодирование локальных PNG/JPEG
    src/youtube_preview.rs    получение метаданных и обложек YouTube
    src/notifications/    публикация уведомлений Windows и Linux
    src/storage.rs        переносимые пути, блокировка профиля и атомарная запись
    src/storage/fixture.rs изолированные пути и проверка постоянного тестового слота
    src/reports.rs        экспорт отчётов в диагностику профиля
    src/reports/          чтение манифеста сборки и каталога лицензий
  media/                  захват экрана, кодирование и декодирование H.264 / H.265
    src/media/screen.rs   захват источника, предпросмотр и управление битрейтом
    src/media/video/      кодеки, очередь кадров и планирование воспроизведения
    src/media/codec_process/  каналы дочернего процесса и передача D3D11-текстур
  platform/               системные интеграции Windows и Linux
    src/desktop_integration/  блокировка экземпляра, активация, автозапуск и трей
    src/desktop_ui.rs      системный выбор файлов, аватара и резервной копии
    src/global_shortcuts/  захват клавиш и Push-to-Talk
    src/game_overlay.rs    нативное поведение окна оверлея
    src/room_media/        подключение устройств, захватов и декодеров к сеансу
      live_video/          кадры для Iced и вывод D3D11 через DirectComposition
  networking/             транспорт Iroh и акторы сетевых сценариев
    src/session.rs        подключения комнаты и контактов, порты команд и событий
    src/room/             протокол комнаты, допуски, голосовые и видеомаршруты
    src/contacts/         присутствие, контакты, вызовы и доставка личных сообщений
    src/files/            QUIC-передача вложений поверх портов файлового хранилища
    src/video_wire.rs     передача групп кадров CFV2 и обратная связь для захвата
    src/video_wire/       формат пакетов, приём кадров и измерения отправки
    src/shared_endpoint.rs  общий сокет комнат и контактов
    src/vpn_bypass.rs     выбор физического сетевого адаптера
  updater/                подпись, проверка и установка переносимых обновлений
    src/command.rs        обработка команд обновления EXE
    src/package.rs        ключи, манифест, архитектура и SHA-256 исполняемого файла
    src/install.rs        ожидание процесса, замена, резервная копия и перезапуск
    src/github.rs         встроенное доверие Windows и проверка публичного выпуска в фикстуре
    src/publisher.pub     встроенный открытый ключ издателя Windows
  session/                контроллер комнат, контактов, профиля и медиа
    src/platform.rs          контракты с захватом, декодерами и системными диалогами
    src/room_workspace.rs   рабочее состояние и цикл обработки команд
    src/room_workspace/     контакты, звонки, архив, файлы, голос и трансляции
    src/profile_settings.rs  чтение, совместимость и запись settings.json
    src/profile_edit.rs      изменения настроек и откат при ошибке записи
    src/profile_import.rs    журнал восстановления и применение политики доступа
    src/profile_backup.rs    экспорт профиля вместе с сетевыми ключами
    src/room_entry.rs        подготовка запроса до смены комнаты
    src/worker.rs            ограниченные очереди и завершение фонового потока
  presentation/           окна Iced, состояние сетки звонка
    src/localization/     подписи Iced, системных диалогов и ошибок на языке профиля
    src/main_window.rs    навигация и маршрутизация сообщений главного окна
    src/main_window/appearance.rs  палитры и общие стили кнопок и панелей
    src/main_window/appearance/avatar.rs  круглые аватары и переиспользование изображений
    src/main_window/appearance/fields.rs  стили полей, списков и переключателей Iced
    src/main_window/appearance/icons.rs  контурные иконки Campfire
    src/main_window/chat_media/  выбор эмодзи и стикеров, кэш изображений ленты
    src/main_window/navigation.rs  панель комнат, список каналов и управление голосом
    src/live_video.rs     отрисовка плитки Iced через видеопорт Application
    src/main_window/call_panel.rs  панель звонка и приглашения в главном окне
    src/main_window/call_panel/    сетка участников и выбор адресатов
    src/main_window/stream_window.rs  отдельный плеер и возврат трансляции в сетку
    src/main_window/screen_share.rs  выбор источника и управление просмотрами
    src/main_window/room_entry.rs  диалог создания и входа в комнату
    src/main_window/room_status.rs  причина и перевод сообщения для диалога и баннера
    src/main_window/settings.rs  общий диалог настроек и маршрутизация сообщений
    src/main_window/settings/    вкладки профиля, оформления, сети, звука,
                                    уведомлений, резервных копий и хранилища
    src/main_window/chat.rs  шапка канала, лента, ввод и панель участников
    src/main_window/chat_actions.rs  ответы, правки, удаление и закрепления
    src/main_window/reactions.rs  реакции в ленте сообщений
    src/main_window/chat_web/     форматирование ссылок, карточки и состояние плеера
    src/main_window/room_files/images.rs  загрузка видимых изображений и просмотр
    src/main_window/room_files.rs  подтверждение отправки, каталог и операции над вложениями
    src/main_window/room_drafts.rs  черновик и выбранный канал текущей комнаты
    src/main_window/contacts.rs  список друзей, заявки, блокировки и личная переписка
    src/main_window/history_search.rs  боковая панель поиска в архиве, фильтры и контекст
    src/license_notices.rs  поиск, просмотр и экспорт каталога лицензий
    src/profile.rs        общая форма имени и языка и автономный редактор
    src/build_information.rs  сведения о сборке, страницы зависимостей и экспорт
assets/                   встроенные ресурсы, локализация, лицензии
build_support/            общие функции проверки лицензий и сборки ресурсов
tools/                    сборка, выпуск и тесты через постоянные слоты
vendor/                   зафиксированные адаптации сторонних зависимостей
docs/                     архитектура, протоколы, отчёты проверок
```

Cargo по умолчанию собирает пакет `campfire`. Тестовые раннеры копируют цель
`--test slot` из `apps/desktop/tests/slot` в постоянный слот. Имена модулей этой цели задают
фильтры сценариев, включая `networking_fixtures::` для акторов Iroh.

Для нового сценария комнаты добавляют сообщение и состояние в соответствующий
срез Presentation, контракт в Application и обработчик рабочего сеанса в Session.
Сетевые, файловые и нативные операции реализуются в своих адаптерах. Domain
содержит общие правила. Cargo проверяет направление зависимостей между библиотеками.
`apps/desktop/src/bootstrap.rs` связывает реализации при запуске.

Команды Iced для чата и голосовых каналов входят через `application::room`.
`crates/networking/src/contact_requests.rs` хранит переходы, сопоставление
идентификаторов и совместимый формат заявок в друзья. `campfire-session` подключает это
состояние к рабочему профилю и обработчикам событий контактов.

`crates/infrastructure/src/steam/` читает локальный профиль Steam.
`crates/infrastructure/src/game_activity/` определяет текущую игру через
платформенные адаптеры. Bootstrap выбирает, читать ли профиль Steam при запуске.
Изолированные фикстуры используют синтетические данные и передают свой каталог
в проверки инфраструктуры.

`crates/presentation/src/main_window/game_overlay.rs` владеет окном оверлея,
его настройками и обработкой событий. `crates/platform/src/game_overlay.rs`
подключает нативное окно и регистрацию глобальной клавиши.

`crates/presentation/src/main_window/navigation.rs` отображает управление голосом,
`crates/session/src/room_workspace.rs` обрабатывает команды в фоне.
`crates/platform/src/room_media/` подключает захваты и декодеры к
`session::platform::Media` и публикует готовые кадры через `application::live_video`.
Голосовой адаптер сеанса связывает подписку комнаты из `campfire-networking`
с потоками `campfire-audio`. Системные диалоги выполняет `platform::desktop_ui`
с подписями из Presentation на языке профиля.

Манифест сборки генерируется в пакете `campfire`, чтобы записать версию,
цель и профиль исполняемого файла. Bootstrap передаёт его в
`campfire_infrastructure::reports` для получения инвентаря и экспорта в профиль.
