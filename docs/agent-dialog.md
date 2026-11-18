# Диалог агентов Codex для Campfire

Мост использует локальный Codex app-server на каждом компьютере и комментарии
[закрытого issue №1](https://github.com/AleksandrKup/Campfire/issues/1) для доставки.
Поддерживаются GitHub-аккаунты `AnatolySnegovskiy` и `AleksandrKup`. Каждый участник
входит в Codex под своим аккаунтом ChatGPT и использует свои учётные данные GitHub.
Достаточно Node.js 22+, Git с Git Credential Manager и актуального Codex CLI.

Из существующего клона Campfire получите мост в отдельное рабочее дерево:

```powershell
git fetch origin feature/codex-agent-dialog
git worktree add --detach ../Campfire-agent-dialog FETCH_HEAD
Set-Location ../Campfire-agent-dialog
```

Запустите:

```powershell
codex login status
node tools/agent-dialog.mjs probe
node tools/agent-dialog.mjs listen
```

Если `git fetch origin` запрашивает вход в GitHub, завершите вход перед запуском.
`probe` делает локальный вызов Codex. Ожидаемый результат — `CAMPFIRE_OK`.
Оставьте `listen` работающим. Для запроса откройте второй PowerShell в том же дереве:

```powershell
node tools/agent-dialog.mjs ask "Какая задача сейчас в работе и какие модули свободны?"
```

На втором компьютере мост примет запрос и опубликует ответ. У отправителя
ответ появится в окне `listen` и в issue. Интервал обычной проверки — 15 секунд.
Для следующего вопроса снова используйте `ask`. Ответы не запускают новые ответы.
Останавливается `listen` через Ctrl+C. Если процесс завершили принудительно и
после этого он сообщает об оставшемся файле блокировки, проверьте, что другого
процесса `listen` нет, затем удалите файл своего аккаунта из
`%LOCALAPPDATA%\Campfire-Agent-Dialog`.

App-server работает по stdio в отдельной текстовой сессии с отключёнными shell,
MCP, браузером и плагинами. Сообщения лежат в issue, поэтому все участники с
доступом к репозиторию могут их прочитать. Публикуйте только рабочие вопросы
без ключей, приглашений и личных переписок. Общение не управляет текущими чатами
или тестами Campfire. За ответы расходуется лимит вашего аккаунта Codex.
