# NATIVEGUARD — геометрия APK, время движения и сохранения

Base: WORLDOWNER. Native collision checks use the 18 existing APK-exported construction prefabs, including mesh triangles and box volumes. Only known prefabs with supported transforms are checked; stairs and tilted placements are excluded. No AABB-only mesh blocking and no new automatic ban rule. Doors retain transition grace. Movement checks use a bounded spatial corridor, account for server queue delay, and preserve physical checks during grace. Blueprint learning persists; Ready no longer grants all blueprints. Existing learned data is unchanged. Immutable save snapshot handoff avoids cloning the entire save JSON on each write, preserving format and revision acknowledgement. 195 automated Rust tests passed. Local TCP smoke: 80 connections and 1600 pings; malformed frame isolation. Live Unity gameplay, actual mass disconnect reproduction and total Python parity not verified. The APK bundle and IL2CPP metadata had matching lengths and CRC32; native RPC names checked, not all serializers recovered. Previous movement of animals remains optional.


WORLDOWNER: мир принадлежит одному потоку, глобальный Mutex<Runtime> удалён. Очередь команд ограничена 256 заданиями. TCP-потоки, запись сохранений и PlayFab остаются отдельно. Нет ручной привязки к ядрам. Не является полной проверенной 1:1 миграцией Python: требуется проверка игровыми клиентами. Рюкзаки уничтожаются при выходе из AOI по Python-оригиналу, пустые удаляются сразу и не сохраняются. При уже существующих реальных дубликатах в сохранении лут не удаляется автоматически.

# WORLDOWNER — новая архитектура мира и исправление рюкзаков

- Сеть: необязательные пакеты движения пропускаются при очереди, лимит репликации 16 объектов за тик, переотправка устаревшего движения ограничена. Время сетевой пачки ставится при записи в сокет. Ошибка отдельной игровой команды логируется, не обрывая весь сеанс. Снимки игроков каждые 5 секунд. Логи NET session ended, NET slow tick, NET pressure, NET disconnect помогают отличить разрыв TCP от ошибки клиента или перезапуска процесса.
- Для первого запуска **движение животных отключить** (`REVOKED_ANIMAL_MOTION=0`). Код движения RPC 28456 сохранён, при включении не более 8 ближайших животных, 5 раз в секунду. Не заявляется подтверждённое устранение массового вылета клиента: требуется проверка с реальными клиентами.
- Крафт: интервал одного предмета = базовое время / рейт, включая интервалы меньше секунды. Стоимость одного предмета не меняется.
- Печь: прогресс плавки масштабируется по текущему рейту. Расход топлива — по реальному времени. Обновление содержимого отправляется при изменениях.
- Ящики: количество stackable-предметов масштабируется, включая фиксированные строки. Оружие и другие нестакаемые предметы остаются единичными. Старое содержимое сохранённых ящиков не перегенерируется до респавна. Максимум — размер стака.
- Карьер: отдельные 8-слотовые выходной ящик и бак топлива, 15 секунд на единицу топлива, добыча каждые 5 секунд с множителем рейта (ограничение стаков). Состояние и содержимое сохраняются. Серверная логика перенесена по образцу Python, UI требует проверки в Unity.
- Чат: RPC на собственный PlayerManager каждого получателя, диагностика CHAT accepted/failed, без нового антифлуда. Если входящие команды приняты, но UI не показывает их, имеется экспериментальный вариант `REVOKED_CHAT_SCENE_RPC=1` (GameController RPC); по умолчанию выключен.
- Замки: установка из выбранного слота, обработка взаимодействия/строительного пакета, проверка владельца и прав, синхронизация состояния и один RPC монтажа вместо нескольких предположительных хешей и пересоздания объекта. Клиентское отображение требует проверки.
- Миграция копирует существующие файлы и SQLite. Предыдущая папка не удаляется, сохранения не сбрасываются.

## Установка
```bash
cd /home/opc
unzip REVOKED_RUST_RECOVERY_NATIVEGUARD_LINUX_X64_READY.zip
cd REVOKED_RUST_RECOVERY_NATIVEGUARD
bash start_all.sh
```
Проверьте журнал `tail -f server.log`. При вылете зафиксируйте клиентский logcat/время и состояние `systemctl --user show revoked-rust-recovery -p MainPID -p NRestarts -p ExecMainStatus`, не перезапуская сервер до сбора журнала. После проверки стабильности можно установить `REVOKED_ANIMAL_MOTION=1` в test-game.env и перезапустить только игровой сервис. При повторе краша вернуть 0.

Рейт берётся из существующей конфигурации сервера, при миграции значение сохраняется. Сборка компилируется офлайн с включённым vendor. Готовый Linux x64 файл находится в target/release/game_server_test.
