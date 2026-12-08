# REVOKED RUST RECOVERY SOCIAL

Накопительная сборка DEV. Новое: private Last Played, присутствие подтверждённых аккаунтов, количество принятых друзей, отдельная статистика RECOVERY. Логика перенесена из SOLO play_history.py / friend_presence.py / srv_3.py и адаптирована к изолированной сборке. Старые серверы и их ключи не изменяются. Данные не публикуются в открытый Title Data: только агрегированная статистика. Игровой поток не выполняет HTTP; очередь истории ограничена 64, повторная запись после успеха не чаще 60 секунд, снимок присутствия каждые 20 секунд. Снимки старше 90 секунд не учитываются.

## Запуск на VPS

```bash
systemctl --user stop revoked-control-recovery revoked-rust-recovery
cd /home/opc
unzip REVOKED_RUST_RECOVERY_SOCIAL_LINUX_X64_READY.zip
cd REVOKED_RUST_RECOVERY_SOCIAL
bash migrate_from_dev.sh
bash start_all.sh
```

Миграция копирует SQLite, JSON мира/игроков, настройки и env, не перезаписывая имеющиеся файлы. Предыдущую папку сохранить. Порт 7796, максимум 8 тестовых аккаунтов, allowlist без изменений. Если предыдущая папка не DEV, передайте её точный путь скрипту миграции.

## Включить новые поля PlayFab

В `test-game.env` добавить `REVOKED_TEST_SOCIAL=1` (по умолчанию отключено, чтобы не менять существующий список без согласованного CloudScript). В PlayFab добавить содержимое `playfab/append_recovery_social.js` ПОСЛЕ текущего обработчика `GetServersList` и опубликовать ревизию. Проверьте IP и порт в скрипте. Перезапустить `systemctl --user restart revoked-rust-recovery`. Для ручного `start.sh` передать `REVOKED_TEST_SOCIAL=1` через окружение. Новые записи используют только `rust_recovery_1x`, существующий серверный список и обработчики запросов друзей не заменяются. Список друзей берётся из уже существующих SOLO-маркеров `rv_ok_*`; неподтверждённые не учитываются. Prime остаётся 0, favourite false. Реальный PlayFab и Unity не проверены.

## Сборка

`bash build_release.sh` использует Rust 1.100.1, vendor, offline Cargo.lock; статическая сборка Linux x64. Готовый бинарник не требует Cargo. Проверки на Oracle Linux 9 отдельно, в том числе DNS/NSS для PlayFab. См. BUILD_INFO.txt. Старые DEV и RPC ограничения: docs/README_DEV_HISTORY.md и DEV_COMMANDS_COVERAGE.txt / RPC_COVERAGE.txt. Полный перенос игры не завершён.
