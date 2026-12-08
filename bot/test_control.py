import hashlib,hmac,json,sqlite3,tempfile,time,unittest
from pathlib import Path
from urllib.parse import urlencode
from unittest.mock import patch
from control import Control
from copy_access import copy_db
from telegram_auth import verify_init_data,ApiError
import tg_link_access as access

class Tests(unittest.TestCase):
    def setUp(self):
        self.d=tempfile.TemporaryDirectory();self.root=Path(self.d.name);(self.root/'01_SURVIVAL_1X_7778').mkdir();(self.root/'01_SURVIVAL_1X_7778/server_rates.json').write_text('{"gather":1}');self.db=self.root/'test_access.sqlite3';sqlite3.connect(self.db).close();self.c=Control(self.root,'12345',self.db)
    def tearDown(self):self.d.cleanup()
    def test_permissions(self):
        with self.assertRaises(ValueError):self.c.execute('33333','rate',['10'])
        self.c.execute('12345','controller',['33333','confirm']);self.c.execute('33333','rate',['3']);self.assertEqual(json.loads(self.c.ratepath.read_text())['gather'],3)
        with self.assertRaises(ValueError):self.c.execute('33333','controller',['44444','confirm'])
        self.c.execute('12345','uncontroller',['33333','confirm'])
        with self.assertRaises(ValueError):self.c.execute('33333','off',['confirm'])
    def test_systemd_fixed_actions(self):
        with patch('control.system',return_value='active') as call:
            self.c.execute('12345','restart',['confirm']);call.assert_called_once_with('restart')
            with self.assertRaises(ValueError):self.c.execute('12345','restart',[])
    def test_pass_and_referral(self):
        acct='ABCDEF0123456789';code=access.code_for_login(self.c.store,acct);self.c.execute('33333','link',[code]);self.c.execute('12345','pass',[acct,'perm','confirm']);self.assertTrue(self.c.profile('33333')['active']);self.c.execute('12345','unpass',[acct,'confirm']);self.assertFalse(self.c.profile('33333')['active'])
    def test_link_code_expires_after_ten_minutes_and_can_only_be_used_once(self):
        store = self.c.store
        account = 'ABCDEF0123456789'
        start = 1000.0
        expiry = start + 600
        with patch('tg_link_access.secrets.choice', side_effect='ABCDEABCDEEDCBA'):
            code = access.code_for_login(store, account, start)
            self.assertEqual(access.code_for_login(store, account, expiry - 30), code)
            self.assertEqual(access.code_for_login(store, account, expiry - 1), code)
            self.assertEqual(access.code_for_login(store, account, expiry - 0.25), code)
            with self.assertRaisesRegex(ValueError, 'Код неверный или истёк'):
                access.link_by_code(store, '33333', code, expiry)
            replacement = access.code_for_login(store, account, expiry)
        self.assertNotEqual(replacement, code)
        self.assertEqual(access.link_by_code(store, '33333', replacement, expiry + 599.75), account)
        with self.assertRaisesRegex(ValueError, 'Код неверный или истёк'):
            access.link_by_code(store, '44444', replacement, expiry + 599.75)
        self.assertIsNone(access.code_for_login(store, account, expiry + 599.75))
    def test_rate_wipe(self):
        for n in ['nan','inf','10001','0']:
            with self.assertRaises(ValueError):self.c.execute('12345','rate',[n])
        self.c.execute('12345','access',['public']);self.assertEqual(self.c.settings()['access'],'public')
        self.c.execute('12345','rate',['10000']);self.assertEqual(json.loads(self.c.ratepath.read_text())['gather'],10000)
    def test_wipe_backup(self):
        save=self.root/'rust_test_players_v1.json';data={'format':'revoked-rust-test-players-v1','players':{'x':{'items':[1]}},'world_extra':{'moderation':{'bans':[]},'buildings':[1]}}
        save.write_text(json.dumps(data));token=self.c.execute('12345','wipeprepare',[])['token']
        with patch('control.system',return_value='inactive'):
            result=self.c.execute('12345','wipenow',[token]);self.assertTrue(result['wiped'])
            with self.assertRaises(ValueError):self.c.execute('12345','wipenow',[token])
        self.assertEqual(json.loads((self.root/'backups'/result['backup']).read_text()),data)
        self.assertEqual(json.loads(save.read_text())['players'],{});self.assertEqual(json.loads(save.read_text())['world_extra'],{'moderation':{'bans':[]}})
        self.assertTrue(self.db.exists())
    def test_tickets(self):
        i=self.c.execute('33333','ticket',['test issue'])['id']
        self.assertEqual(self.c.execute('33333','tickets',[])[0]['id'],i)
        self.assertEqual(self.c.execute('44444','tickets',[]),[])
        with self.assertRaises(ValueError):self.c.execute('33333','inbox',[])
        self.assertEqual(self.c.execute('12345','inbox',[])[0]['id'],i)
        self.c.execute('12345','reply',[str(i),'done'])
        self.assertEqual(self.c.execute('33333','tickets',[])[0]['reply'],'done')
    def test_snapshot(self):
        copy=self.root/'copy.sqlite3';copy_db(self.db,copy)
        with sqlite3.connect(copy) as db:self.assertEqual(db.execute('PRAGMA quick_check').fetchone()[0],'ok')
        with self.assertRaises(ValueError):copy_db(self.db,copy)
    def test_initdata(self):
        fields={'auth_date':str(int(time.time())),'user':json.dumps({'id':12345})};secret=hmac.new(b'WebAppData',b'test-token',hashlib.sha256).digest();check='\n'.join(f'{k}={v}' for k,v in sorted(fields.items()));fields['hash']=hmac.new(secret,check.encode(),hashlib.sha256).hexdigest();self.assertEqual(verify_init_data(urlencode(fields),'test-token')['id'],'12345')
        fields['user']=json.dumps({'id':33333})
        with self.assertRaises(ApiError):verify_init_data(urlencode(fields),'test-token')
if __name__=='__main__':unittest.main()
