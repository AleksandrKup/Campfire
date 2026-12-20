# Документация Campfire

## Для пользователей

- [Установка и первый звонок](user-guide.md) · [Подключение](user-guide.md#если-участники-не-видят-друг-друга) · [Передача сеанса](user-guide.md#передача-сеанса)
- [Голосовые каналы](voice-channels.md) · [Демонстрация экрана](user-guide.md#демонстрация-экрана) · [Игровой оверлей](game-overlay.md)
- [Профиль и резервные копии](user-guide.md#данные-и-восстановление) · [Защита ключей](key-protection.md) · [Доступ к комнате](room-access.md)

## Для разработчиков

| Раздел | Материалы |
| --- | --- |
| Начало работы | [Сборка](../CONTRIBUTING.md) · [Структура](project-structure.md) · [Архитектура](architecture.md) |
| Интерфейс | [Iced](adr/0001-iced-migration.md) · [Состояние](state-management.md) · [Переводы](../assets/locales/README.md) |
| Сеть | [Восстановление связей](mesh-recovery.md) · [Возврат после сна](network-resume.md) · [Качество соединения](connection-quality.md) |
| Медиа | [Очередь голоса](voice-playback-inbox.md) · [Видеокодеки](video-encoders.md) · [Звук трансляции](share-audio-source.md) |
| Чат | [Сообщения](message-identities.md) · [Редактирование и удаление](message-revisions.md) · [Вложения](resumable-downloads.md) |
| Проверки | [Локальные тесты](testing.md) · [Тестовые профили](test-runners.md) · [Несколько ПК](collaboration.md) |
| Выпуск | [Сборки Windows и Ubuntu](public-releases.md) · [Состав сборки](build-provenance.md) · [Лицензии](third-party-notices.md) |

Архивные отчёты отражают состояние проекта на дату проверки. Актуальный пользовательский сценарий
описан в [руководстве](user-guide.md). Для предложений и статусов см. [план развития](feature-roadmap.md)
и [результаты реализации](implementation-plan.md).
