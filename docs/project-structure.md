# Структура Campfire

```text
Cargo.toml / Cargo.lock    виртуальный Workspace, один граф зависимостей
apps/
  desktop/                исполняемый пакет campfire, встроенные ресурсы
    Cargo.toml            версия и зависимости desktop
    build.rs              генерация ресурсов и происхождения сборки
    src/
      main.rs             вход процесса и объявления desktop-модулей
      bootstrap.rs        CLI, блокировки, профиль, выбор GUI, сборка адаптеров
      portable_update.rs CLI обновлений и захват блокировок сеанса и профиля
      adapters/
        filesystem/       выбор профиля рядом с EXE
        media/            захват экрана, кодеки трансляций, нативное видео и GPU
        media/live_video/ нативный вывод Windows через DirectComposition
        networking/       подключение медиа, клавиатуры и системных диалогов к сеансу
        platform/         трей, активация, горячие клавиши
      features/           модели desktop-сценариев и форматы, ещё связанные с адаптерами
      fixtures/           сценарии для постоянного тестового EXE, включая audio/
        chat.rs           регистрация тестов чата из session
        history.rs        регистрация тестов истории из infrastructure
        networking.rs     сетевые сценарии с префиксом networking_fixtures::
        network_video.rs  сценарии доставки CFV2 через QUIC
        profile_keys.rs   сценарии защиты ключей Windows
        profile/          совместимость и восстановление профиля
      support/            диагностика, время и сведения о сборке
crates/
  domain/                 правила звонков, голосовые маршруты, сообщения и реакции
  application/            порты и сценарии доставки сообщений и очистки, настройки
    src/room/notice.rs    состояния доставки и причины ошибок для баннера комнаты
    src/room/admission.rs причины отказа при проверке приглашения, допуска и прав
    src/network_settings/binding.rs  причины сбоя UDP-привязки и выбора адаптера
  audio/                  адаптеры CPAL, обработка микрофона, Opus и микшер
    src/devices.rs        выбор, открытие и перечисление устройств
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
    src/attachment_preview.rs  проверка и кодек предпросмотра вложения
    src/notifications/    публикация уведомлений Windows и Linux
    src/reports.rs        запись отчётов в диагностику профиля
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
    src/main_window/appearance.rs  палитра, стили и изображения главного окна
    src/main_window/appearance/icons.rs  контурные иконки Campfire
    src/main_window/navigation.rs  панель комнат, список каналов и управление голосом
    src/live_video.rs     граница видеоплитки Iced и нативного адаптера
    src/main_window/call_window/  сетка участников и выбор адресатов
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
    src/main_window/room_files.rs  подтверждение отправки, каталог и операции над вложениями
    src/main_window/room_drafts.rs  черновик и выбранный канал текущей комнаты
    src/main_window/contacts.rs  список друзей, заявки, блокировки и личная переписка
    src/main_window/history_search.rs  поиск в архиве, фильтры и контекст
    src/license_notices.rs  поиск, просмотр и экспорт каталога лицензий
    src/profile.rs        общая форма имени и языка и автономный редактор
    src/build_information.rs  сведения о сборке, страницы зависимостей и экспорт
assets/                   встроенные ресурсы, локализация, лицензии
build_support/            общие функции проверки лицензий и сборки ресурсов
tools/                    сборка, выпуск и тесты через постоянные слоты
vendor/                   зафиксированные адаптации сторонних зависимостей
docs/                     архитектура, протоколы, отчёты проверок
```

Cargo по умолчанию выбирает пакет `campfire`. Приложение и тестовый бинарник
собираются в общий каталог `target` Workspace. Исходники desktop сгруппированы
по ответственности. Явные пути в `main.rs` задают имена модулей для фильтров
раннера. Фикстуры сетевой библиотеки запускаются из общего тестового EXE
под `networking_fixtures::`. Фикстуры защиты ключей и видеотранспорта
объявлены отдельно в том же EXE.

Новый вертикальный срез добавляет правила в Domain, сценарий и порт в
Application, реализацию порта в инфраструктурной библиотеке, виджеты и
состояния в Presentation. `apps/desktop/src/bootstrap.rs` связывает эти части.
Группы внутри `apps/desktop` помогают найти код, а
направление зависимостей между библиотеками проверяет Cargo.

Команды Iced для чата и голосовых каналов входят через `application::room`.
`crates/networking/src/contact_requests.rs` хранит переходы, сопоставление
идентификаторов и совместимый формат заявок в друзья. Desktop подключает это
состояние к рабочему профилю и обработчикам событий контактов.

`crates/infrastructure/src/steam/` читает локальный профиль Steam.
`crates/infrastructure/src/game_activity/` определяет текущую игру через
платформенные адаптеры. Bootstrap выбирает, читать ли профиль Steam при запуске.
Изолированные фикстуры используют синтетические данные и передают свой каталог
в проверки инфраструктуры.

`crates/presentation/src/main_window/game_overlay.rs` владеет окном оверлея,
его настройками и обработкой событий. `apps/desktop/src/adapters/platform/game_overlay.rs`
подключает нативное окно и регистрацию глобальной клавиши.

`crates/presentation/src/main_window/navigation.rs` отображает управление голосом,
`crates/session/src/room_workspace.rs` обрабатывает команды в фоне.
`apps/desktop/src/adapters/networking/room_workspace/` реализует порты
`campfire-session`: создает нативные захваты и декодеры, публикует готовые кадры
и открывает системные диалоги. Голосовой адаптер сеанса связывает подписку комнаты
из `campfire-networking` с потоками `campfire-audio`.
`support/build_info.rs` читает встроенный манифест и передаёт ресурсы адаптеру
`crates/infrastructure/src/reports.rs` для экспорта.
