import tempfile,unittest,urllib.error
from pathlib import Path
from unittest.mock import patch
from configure_services import env_line,write_env
from main import Telegram
class StartupTests(unittest.TestCase):
    def test_private_env(self):
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)/'bot.env';write_env(p,{'TG_BOT_TOKEN':'123:abc','NAME':'a b'})
            self.assertEqual(p.stat().st_mode&0o777,0o600)
            self.assertEqual(p.read_text(),'TG_BOT_TOKEN="123:abc"\nNAME="a b"\n')
            with self.assertRaises(ValueError):env_line('NAME','x\ny')
    def test_http_error_no_token(self):
        api=Telegram('test-secret-token')
        with patch('urllib.request.urlopen',side_effect=urllib.error.HTTPError('https://example/test-secret-token',409,'Conflict',None,None)):
            with self.assertRaisesRegex(RuntimeError,'^Telegram HTTP 409$'):api.call('getUpdates')
if __name__=='__main__':unittest.main()
