import unittest, threading, tempfile, socket, json, urllib.request, urllib.error, time
from pathlib import Path
from unittest.mock import Mock, patch
from apk_admin import ApkAdmin
from telegram_auth import ApiError
from main import http
class ApkAdminTests(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.ctl=Mock();self.ctl.root=Path(self.tmp.name);self.ctl.full.side_effect=lambda uid: str(uid)=='12345';self.ctl.overview.return_value={'manager':True};self.apk=ApkAdmin(self.ctl)
        self.link=patch('apk_admin.accounts_for',return_value=['ABCDEF12']);self.link.start()
    def tearDown(self):self.link.stop();self.tmp.cleanup()
    def test_pair_once_and_revoke(self):
        with self.assertRaises(ApiError):self.apk.issue('99999')
        code=self.apk.issue('12345');self.assertEqual(len(code),24);token=self.apk.login(code)['token'];self.assertEqual(self.apk.user(token),'12345')
        with self.assertRaises(ApiError):self.apk.login(code)
        self.ctl.full.return_value=False;self.ctl.full.side_effect=None
        with self.assertRaises(ApiError):self.apk.user(token)
    def test_no_unlinked_or_arbitrary_command(self):
        token=self.apk.login(self.apk.issue('12345'))['token']
        for req in [{'op':'kick','account':'OTHER','args':['1','x']},{'op':'shell','account':'ABCDEF12','args':[]},{'op':'kick','account':'ABCDEF12','args':'bad'}]:
            with self.assertRaises(ApiError):self.apk.request(token,req)
    def test_socket_bridge(self):
        token=self.apk.login(self.apk.issue('12345'))['token'];listener=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM);listener.bind(str(self.ctl.root/'control.sock'));listener.listen(1);received=[]
        def peer():
            s,_=listener.accept()
            with s:
                with s.makefile('rb') as f:received.append(json.loads(f.readline()))
                s.sendall(b'{"ok":true,"message":"done"}\n')
            listener.close()
        t=threading.Thread(target=peer);t.start()
        try:self.assertEqual(self.apk.request(token,{'op':'kick','account':'ABCDEF12','args':['7','test']})['message'],'done')
        finally:t.join(3)
        self.assertEqual(received,[{'op':'kick','account':'ABCDEF12','args':['7','test']}]);self.ctl.store.audit.assert_called_once_with('12345','apk:kick','ok')
    def test_http_gate(self):
        server=http(self.ctl,'test',0,self.apk);t=threading.Thread(target=server.serve_forever,daemon=True);t.start();base='http://127.0.0.1:'+str(server.server_port)
        def post(path,data,token=None):
            h={'Content-Type':'application/json'}
            if token:h['Authorization']='Bearer '+token
            with urllib.request.urlopen(urllib.request.Request(base+path,data=json.dumps(data).encode(),headers=h),timeout=3) as r:return json.load(r)
        try:
            with urllib.request.urlopen(base+'/apk-admin',timeout=3) as r:self.assertIn(b'Avis Survival',r.read())
            with self.assertRaises(urllib.error.HTTPError) as cm:post('/api/apk/action',{'op':'status'})
            self.assertEqual(cm.exception.code,401);v=post('/api/apk/login',{'code':self.apk.issue('12345')});token=v['data']['token'];self.assertTrue(post('/api/apk/action',{'op':'status'},token)['ok'])
        finally:server.shutdown();server.server_close();t.join()
if __name__=='__main__':unittest.main()
