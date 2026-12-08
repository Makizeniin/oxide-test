import hashlib,hmac,json,threading,time,unittest,urllib.request,urllib.error
from urllib.parse import urlencode
import test_control
from main import http
class WebTests(unittest.TestCase):
    def test_authenticated_admin_api(self):
        fixture=test_control.Tests();fixture.setUp();server=http(fixture.c,'test-token',0);thread=threading.Thread(target=server.serve_forever,daemon=True);thread.start()
        def request(uid,path,**body):
            f={'auth_date':str(int(time.time())),'user':json.dumps({'id':uid})};key=hmac.new(b'WebAppData',b'test-token',hashlib.sha256).digest();f['hash']=hmac.new(key,'\n'.join(f'{k}={v}' for k,v in sorted(f.items())).encode(),hashlib.sha256).hexdigest()
            req=urllib.request.Request(f'http://127.0.0.1:{server.server_port}'+path,data=json.dumps({'initData':urlencode(f),**body}).encode(),headers={'Content-Type':'application/json'})
            with urllib.request.urlopen(req,timeout=3) as r:return json.load(r)
        try:
            with self.assertRaises(urllib.error.HTTPError) as cm:request(33333,'/api/status')
            self.assertEqual(cm.exception.code,403)
            with self.assertRaises(urllib.error.HTTPError) as cm:request(33333,'/api/action',cmd='rate',args=['10000'])
            self.assertEqual(cm.exception.code,403)
            self.assertTrue(request(12345,'/api/status')['data']['owner'])
            self.assertEqual(request(12345,'/api/action',cmd='rate',args=['10000'])['data']['rate'],10000)
        finally:server.shutdown();server.server_close();thread.join();fixture.tearDown()
