"""Configure a separate, empty deployment. No external requests or secrets in source."""
import getpass, os, re, json
from pathlib import Path
from configure_services import write_env
from control import atomic_json
from tg_store import TelegramStore
ROOT=Path(__file__).resolve().parent.parent

def setup():
    game=ROOT/'game.env'; bot=ROOT/'bot.env'; db=ROOT/'test_access.sqlite3'; marker=ROOT/'.fresh_initialized'
    if marker.exists():
        if not all(p.is_file() and not p.is_symlink() for p in (game,bot,db)):
            raise SystemExit('Конфигурация неполная. Восстановите файлы, автоматический вайп запрещён.')
        return
    if any(p.exists() for p in (game,bot,db,ROOT/'rust_test_players_v1.json',ROOT/'dev_grants.json',ROOT/'telegram_dev_grants.json',ROOT/'solo_settings.json')):
        raise SystemExit('Обнаружено существующее состояние. Установка не будет его заменять.')
    secret=os.environ.get('PLAYFAB_SECRET_KEY') or getpass.getpass('PlayFab secret для 1B2B42 (скрыт): ').strip()
    token=os.environ.get('TG_BOT_TOKEN') or getpass.getpass('Новый Telegram bot token (скрыт): ').strip()
    if not re.fullmatch(r'[A-Za-z0-9_-]{20,200}',secret):raise SystemExit('Неверный формат PlayFab secret')
    if not re.fullmatch(r'[0-9]{5,20}:[A-Za-z0-9_-]{20,100}',token):raise SystemExit('Неверный формат токена')
    url=os.environ.get('TG_WEBAPP_URL')
    if url is None:url=input('Отдельный HTTPS URL WebApp (Enter — без внешнего WebApp): ').strip()
    if url and (not url.startswith('https://') or any(c.isspace() for c in url)):raise SystemExit('WebApp требует HTTPS')
    fields={'PLAYFAB_TITLE_ID':'1B2B42','PLAYFAB_SECRET_KEY':secret,'REVOKED_FRESH_INSTANCE':'1','REVOKED_TEST_PORT':'7806','REVOKED_TEST_BIND':'0.0.0.0','REVOKED_TEST_EXTERNAL':'1','REVOKED_TEST_REPORT':'0','REVOKED_TEST_SOCIAL':'1','REVOKED_LIVE_CONFIG':'0','REVOKED_TEST_NAME':'[GLOBAL] Avis Survival 1X'}
    write_env(game,fields);write_env(bot,{'TG_BOT_TOKEN':token,'TG_OWNER_ID':'8037256132','REVOKED_WEB_PORT':'18767','TG_WEBAPP_URL':url})
    TelegramStore(db);os.chmod(db,0o600)
    atomic_json(ROOT/'solo_settings.json',{'access':'passes','workers':7,'delegates':[],'devs':[],'wipe':None})
    atomic_json(ROOT/'telegram_dev_grants.json',{'granted':[]})
    marker.touch(mode=0o600)
    print('Созданы пустые базы и отдельные закрытые настройки.')
if __name__=='__main__':setup()
