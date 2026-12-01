# Значимые зависимости

| Зависимость | Ответственность |
| --- | --- |
| Iced 0.14 | TEA-рантайм обычной сборки и редактора профиля. На Linux включает wgpu и резервный tiny-skia для X11 и Wayland, на Windows используется tiny-skia. |
| wgpu 27 | Linux-зависимость Presentation, включает Vulkan и OpenGL для рендерера Iced. Campfire работает с графикой через виджеты Iced. |
| Wry, WebView2 и WebKitGTK 4.1 | Нативный плеер YouTube в Platform. Пакет Linux указывает системные библиотеки WebKitGTK. |
| pulldown-cmark и url | Presentation разбирает оформление сообщений, Application проверяет HTTP(S)-адреса и распознаёт ссылки на видео YouTube. |
| Iroh и Tokio | P2P-транспорт, асинхронное I/O и очереди акторов `campfire-networking`. |
| CPAL, Sonora и Opus | Устройства, обработка микрофона и кодирование в `campfire-audio`. |
| PulseAudio и ALSA | На Linux каталог читает доступные входы и выходы PulseAudio или pipewire-pulse. CPAL открывает потоки через тот же сервер. При отсутствии сервера каталог показывает аппаратные устройства ALSA. |
| WASAPI | Нативный backend CPAL на Windows и системный захват звука трансляций в `campfire-audio`. |
| moq-video | Захват и платформенные видеокодеки. |
| serde и serde_json | Общие правила представления данных и существующий JSON профиля. |
| Jiff | Локальные даты для фильтров поиска в архиве и метки времени резервных копий. |
| age | Парольное шифрование переносимых резервных копий в Infrastructure. |
| raw-window-handle | Дескриптор окна для портов `application::desktop`. Iced передаёт его при подключении трея и оверлея. |
| windows, rfd, ksni | `campfire-platform` реализует нативные операции окна, выбор файлов и интеграцию с треем. |

В Workspace версии внутренних crates и общих зависимостей задаются
в корне. Cargo.lock используется для проверки воспроизводимости и
каталогов лицензий. При изменении lock-файла экспортируют каталоги Windows
и Linux с помощью `tools/export-third-party-notices.ps1`. Собственные
пакеты Workspace исключаются из перечня сторонних зависимостей.
Граф поставляемого бинарника проверяется командой
`cargo tree -p campfire -e normal,build --locked`. Инвентарь всего Cargo.lock
также перечисляет тестовые зависимости.
