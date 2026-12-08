# REVOKED_RUST_RECOVERY_WILDLIFESYNC

Обновление WORLDFIX. PlayFab, Python-бот и WebApp не менялись.

- Бочки: обработка ударов по выбранному сервером предмету, запасные характеристики как в Python world.hit (10 урона, 0.6 с), поддержка топоров, кирки, дубинки, факела и двух игровых копий. Расход прочности, ограничения дистанции, кулдаун и однократное выпадение лута сохранены.
- Экспериментальное мирное патрулирование животных: сервер перемещает существующий объект и обновляет пространственный индекс, обходит известные препятствия, сохраняет здоровье и ID. При смерти восстановление происходит в исходной точке патруля. Обновление клиента посредством Mirror.SpawnMessage с тем же ID и RPC анимации: это гипотеза совместимости, не подтверждённая в Unity. Не является полноценным NetworkTransform, возможны рывки, неверное отображение или дубли в клиенте. По умолчанию выключено.
- 91 тест библиотеки Rust, 0 ошибок. Статический Linux x64 бинарник. Полный workspace, VPS и игровой клиент не проверены.

## Установка

```bash
OLD=$(systemctl --user show revoked-rust-recovery -p WorkingDirectory --value)
systemctl --user stop revoked-control-recovery revoked-rust-recovery
cd /home/opc
unzip REVOKED_RUST_RECOVERY_WILDLIFESYNC_LINUX_X64_READY.zip
cd REVOKED_RUST_RECOVERY_WILDLIFESYNC
bash migrate_auto.sh "$OLD" && bash start_all.sh
```

## Экспериментальный режим

В файле `test-game.env` установите `REVOKED_ANIMAL_MOTION=1`, затем перезапустите только `revoked-rust-recovery` через systemctl --user. Чтобы отключить режим, установите значение 0 и снова перезапустите. Не включать на публичном сервере до проверки движения и отсутствия дубликатов в реальном клиенте. Животные не атакуют игроков.

Историческая документация находится в docs/README_WORLDFIX_HISTORY.md.
