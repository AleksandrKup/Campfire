# Два постоянных тестовых EXE

Все локальные тесты исполняются из двух путей основного checkout:

```
target/ui-fixtures/slot-1/Campfire-test.exe
target/ui-fixtures/slot-2/Campfire-test.exe
```

Корень вычисляется по git-common-dir, поэтому все worktree на одном ПК используют
те же пути. Cargo только компилирует через `test --no-run`; его EXE с меняющимся
хешем не запускается. При смене checkout, HEAD или профиля сборки пакет campfire
пересобирается принудительно с сохранением библиотек. Выбранный exact-тест
проверяется в списке скопированного бинарника. Работающий слот не заменяется,
параллельная операция того же слота блокируется файловой блокировкой.

```powershell
./tools/run-local-tests.ps1 -Slot 1
./tools/run-local-tests.ps1 -Slot 2 -BuildProfile release -TestArguments @('hardware_4k60', '--ignored', '--nocapture', '--test-threads=1')
./tools/run-ui-fixture.ps1 -Slot 1 -FixtureName appearance -Scenario standard
./tools/run-ui-fixture.ps1 -Slot 2 -FixtureName hidden-keys -Scenario global-keys -Wait
```

Сценарии сохраняют отдельные данные в
`<slot>/DataCampfire/Profiles/<FixtureName>/DataCampfire`. Переносить или удалять
прежний профиль для переключения не требуется. Выбор профиля и альтернативный
корень runner существуют только в cfg(test); производственный EXE хранит данные
непосредственно в DataCampfire рядом с собой. Имена профилей проверяются против
выхода из каталога. UI-защита разрешает только slot-1/slot-2 под корнем сборки.

Для явно разрешенной пользователем настройки брандмауэра предусмотрен отдельный
`tools/allow-test-runners.ps1 -TestRunnerRoot <absolute-root>`. Он требует прав
администратора и добавляет ровно два правила входящего UDP для точных путей EXE
в профилях Private/Public. Существующее одноимённое правило другого приложения
не меняется. Итог проверяется чтением правил. Обычные тестовые скрипты этот
помощник не вызывают и правила брандмауэра не меняют.

До первой записи проверяются оба EXE и обе привязки существующих правил.
Если Windows отклонит запись или проверку, firewall-result.json перечисляет
успешно применённые и предпринятые операции; ошибка не скрывает частичное
применение. Откат чужих настроек не выполняется. Модельные проверки помощника
запускаются через tools/tests/test-runner-firewall.ps1 без NetSecurity и UAC.
