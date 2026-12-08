import json,os,sqlite3,tempfile,unittest
from pathlib import Path
from unittest.mock import patch
from control import Control,UNIT
from configure_fresh import setup
from tg_store import TelegramStore
class FreshTests(unittest.TestCase):
    def test_fresh_config_and_dev(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp);(root/'01_SURVIVAL_1X_7778').mkdir();(root/'01_SURVIVAL_1X_7778/server_rates.json').write_text('{"gather":1}')
            with patch('configure_fresh.ROOT',root),patch.dict(os.environ,{'PLAYFAB_SECRET_KEY':'x'*40,'TG_BOT_TOKEN':'12345678:'+'x'*35,'TG_WEBAPP_URL':''}):
                setup()
                self.assertTrue(root.joinpath('.fresh_initialized').exists()); self.assertEqual(root.joinpath('game.env').stat().st_mode&0o777,0o600)
                self.assertIn('PLAYFAB_TITLE_ID="17735E"',root.joinpath('game.env').read_text());self.assertNotIn('REVOKED_TEST_ACCOUNTS',root.joinpath('game.env').read_text())
                c=Control(root,'8037256132',root/'test_access.sqlite3');a='ABCDEF0123456789'
                c.execute(c.owner,'controller',['33333','confirm'])
                with self.assertRaises(ValueError):c.execute('33333','dev',[a,'confirm'])
                c.execute(c.owner,'dev',[a,'confirm']);self.assertEqual(c.execute(c.owner,'devlist',[])['devs'],[a]);setup()
                self.assertEqual(c.execute(c.owner,'devlist',[])['devs'],[a]);c.execute(c.owner,'undev',[a,'confirm']);self.assertEqual(c.execute(c.owner,'devlist',[])['devs'],[])
                with sqlite3.connect(root/'test_access.sqlite3') as db:self.assertEqual(db.execute('select count(*) from tg_v3_passes').fetchone()[0],0)
                self.assertEqual(UNIT,'revoked-17735e-game.service')
