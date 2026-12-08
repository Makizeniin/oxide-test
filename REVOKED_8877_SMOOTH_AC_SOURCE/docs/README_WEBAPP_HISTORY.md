# REVOKED RUST RECOVERY WEBAPP

Основа ADMINCLEAN. Бот и Telegram WebApp остаются Python 3.9+, игровой сервер — Rust. Домен `https://revokedshop.duckdns.org/`, backend `127.0.0.1:18766`. Используются существующие TLS сертификаты и токен из перенесённого test-bot.env. Не запускайте одновременно два long-polling бота с одним токеном.

```bash
systemctl --user stop revoked-control-recovery revoked-rust-recovery
cd /home/opc
unzip REVOKED_RUST_RECOVERY_WEBAPP_LINUX_X64_READY.zip
cd REVOKED_RUST_RECOVERY_WEBAPP
bash migrate_auto.sh && bash setup_webapp.sh && bash start_all.sh
```

Если nginx имеет нестандартную структуру, setup_webapp.sh останавливается вместо изменения чужих конфигов. В существующем HTTPS vhost домена поменяйте только `location /` → `proxy_pass http://127.0.0.1:18766;`, сохранив TLS и остальные маршруты, включая `/pass/`. Затем `sudo nginx -t && sudo systemctl reload nginx && bash start_all.sh`. Проверка `curl -fsS https://revokedshop.duckdns.org/healthz`, `systemctl --user status revoked-control-recovery`, `journalctl --user -u revoked-control-recovery -n 50 --no-pager`.

Python: systemd Restart=always, enable + linger. WebApp запускается независимо от подключения к Telegram. В панели доступны профиль/проходки, управление сервером, рейты, обращения игроков и ответы управляющих; приём оплат, полноценный магазин и автоматический вайп не добавлены. HTTP API требует проверенной Telegram initData; healthz выдаёт только ok. На сервере не тестировалось. Nginx установщик сохраняет существующий vhost и не трогает прочие маршруты; если домен ранее не настроен, новый vhost создаётся только при наличии сертификата. Для отдельного существующего `/pass/` требуется прежний backend.

Rust: `/col радиус [высота]`, `/wall длина [толщина] [высота]`, `/cols`, `/delcol` — частичная адаптация исходных DEV-команд: ручные преграды проверяются при движении игрока, хранятся в manual_colliders.json, лимит 256, удаление ближайшей в 8 м. В Python эти преграды использовались для игровой симуляции снарядов; такой механизм здесь пока отсутствует. Существующие сохранения и команды не изменены. Осталось 5 полезных DEV-команд (/devach /donate /kill /turret /wipe) и неполные механики из DEV_COMMANDS_COVERAGE.txt. Бота переписывать на Rust не требуется.
