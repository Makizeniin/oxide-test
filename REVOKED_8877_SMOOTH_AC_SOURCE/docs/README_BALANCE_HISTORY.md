# REVOKED_RUST_RECOVERY_BALANCE
Обновление WILDLIFESYNC. PlayFab, Python-бот, WebApp и формат сохранений не менялись.

## Баланс
Исходник для сравнения: REVOKED_1X_SOLO_FULL.zip, 01_SURVIVAL_1X_7778/config.py (MELEE_DAMAGE, GUN_DAMAGE, GUN_DAMAGE_SCALE), gameplay_manifest.json (tools), sess_1.py, sess_2.py. Урон поддерживаемых инструментов в ближнем бою приведён к исходным значениям каталога: stone.hatchet 10, axe 15, pickaxe 20, bone.club 10; копья 30, факел 8. Урон поддерживаемого огнестрельного оружия уже совпадал: hunting.rifle 85, assault.rifle 34, shotgun 85, revolver 59.5 (до брони и дистанции). Копья по животным используют 30 вместо разных неподтверждённых значений. Расчёт взрыва по строительным деталям использует исходную формулу Python вместо фиксированных 65. Не полная реализация всех видов оружия, попаданий и взрывов.

## Животные
Мирное движение включено по умолчанию, обновление не чаще 200 мс вместо 500 мс; шаг зависит от прошедшего времени, повороты ограничены. ID и здоровье сохраняются. По-прежнему используется обновление через same-ID Mirror.SpawnMessage, а не настоящий NetworkTransform. Плавность в клиенте не гарантируется; по сообщению пользователя прежняя версия не создавала копий. Для выключения установить REVOKED_ANIMAL_MOTION=0 в test-game.env и перезапустить игровой сервис. Животные не атакуют игроков. Максимум 48 животных за один проход сохранён.

## Установка
```bash
OLD=$(systemctl --user show revoked-rust-recovery -p WorkingDirectory --value)
systemctl --user stop revoked-control-recovery revoked-rust-recovery
cd /home/opc
unzip REVOKED_RUST_RECOVERY_BALANCE_LINUX_X64_READY.zip
cd REVOKED_RUST_RECOVERY_BALANCE
bash migrate_auto.sh "$OLD" && bash start_all.sh
```
Если прежняя конфигурация содержит REVOKED_ANIMAL_MOTION=0, удалите эту строку или замените на 1. 92 теста библиотеки, 0 ошибок. Полный workspace, нагрузочные тесты и реальный клиент не проверены.
