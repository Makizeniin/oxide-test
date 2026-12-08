"""Standalone Telegram long polling and authenticated loopback Mini App."""
import json, logging, os, threading, time, urllib.request, urllib.error
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from control import Control, ROOT, atomic_json
from telegram_auth import verify_init_data, ApiError
from apk_admin import ApkAdmin
from admin_menu import AdminMenu
LOG=logging.getLogger('revoked-control')
class Telegram:
    def __init__(self,token):self.token=token
    def call(self,method,**data):
        req=urllib.request.Request('https://api.telegram.org/bot'+self.token+'/'+method,data=json.dumps(data).encode(),headers={'Content-Type':'application/json'})
        try:
            with urllib.request.urlopen(req,timeout=35) as r:v=json.load(r)
        except urllib.error.HTTPError as e:
            raise RuntimeError(f'Telegram HTTP {e.code}') from None
        except (OSError, ValueError):
            raise RuntimeError('Telegram network or JSON error') from None
        if not v.get('ok'):raise RuntimeError('Telegram API rejected request')
        return v['result']

def poll(api,ctl,apk=None):
    path=ROOT/'bot_offset.json'
    try:offset=int(json.loads(path.read_text())['offset'])
    except FileNotFoundError:offset=0
    url=os.environ.get('TG_WEBAPP_URL','')
    if url and not url.startswith('https://'):raise ValueError('WebApp requires HTTPS')
    menu=AdminMenu(ctl)
    def send(uid,panel):
        text,keys=panel
        keys['inline_keyboard'].append([{'text':'Код входа в APK','callback_data':'apk_pair'}])
        api.call('sendMessage',chat_id=uid,text=text,reply_markup=keys)
    while True:
        try:
            for update in api.call('getUpdates',offset=offset,timeout=25,allowed_updates=['message','callback_query']):
                offset=update['update_id']+1;atomic_json(path,{'offset':offset})
                cb=update.get('callback_query')
                if cb:
                    sender=cb.get('from') or {}; chat=(cb.get('message') or {}).get('chat') or {}; uid=sender.get('id')
                    if apk and cb.get('data')=='apk_pair' and chat.get('type')=='private' and uid==chat.get('id') and not sender.get('is_bot') and ctl.full(uid):
                        code=apk.issue(uid);api.call('answerCallbackQuery',callback_query_id=cb['id'],text='Код создан');api.call('sendMessage',chat_id=uid,text='Одноразовый код для ADMIN в APK (5 минут):\n'+code+'\nНе передавайте его другим людям.')
                    elif str(cb.get('data','')).startswith('ad:') and chat.get('type')=='private' and uid==chat.get('id') and not sender.get('is_bot') and ctl.full(uid):
                        try:panel=menu.dispatch(uid,cb['data']);api.call('answerCallbackQuery',callback_query_id=cb['id']);send(uid,panel)
                        except (ValueError,RuntimeError) as exc:api.call('answerCallbackQuery',callback_query_id=cb['id'],text=str(exc)[:180])
                    else:api.call('answerCallbackQuery',callback_query_id=cb['id'],text='Откройте /start')
                    continue
                msg=update.get('message') or {};sender=msg.get('from') or {};chat=msg.get('chat') or {}
                uid=sender.get('id')
                if chat.get('type')!='private' or sender.get('is_bot') or uid!=chat.get('id'):continue
                raw=msg.get('text')
                if not isinstance(raw,str):continue
                parts=raw.strip().split();cmd=parts[0].lower() if parts else ''
                try:
                    if cmd=='/link' and len(parts)==2:
                        ctl.execute(uid,'link',parts[1:]);api.call('sendMessage',chat_id=uid,text='Аккаунт привязан. Проверь проходку.');continue
                    if cmd=='/profile':api.call('sendMessage',chat_id=uid,text=json.dumps(ctl.profile(uid),ensure_ascii=False));continue
                    if not ctl.full(uid):
                        api.call('sendMessage',chat_id=uid,text='Avis Survival • /link КОД — привязка, /profile — проходка');continue
                    if cmd in ('/dev','/undev') and len(parts)==2 and str(uid)==ctl.owner:
                        a=parts[1].upper();send(uid,menu.confirm(uid,cmd[1:],(a,'confirm'),('Выдать' if cmd=='/dev' else 'Отозвать')+' постоянный DEV: '+a));continue
                    if cmd=='/devlist' and str(uid)==ctl.owner:
                        ids=ctl.execute(uid,'devlist',[])['devs'];api.call('sendMessage',chat_id=uid,text='DEV: '+(', '.join(ids) or 'нет'));continue
                    panel=menu.reply(uid,raw) if cmd!='/start' else None
                    send(uid,panel or menu.home(uid))
                except (ValueError,RuntimeError) as exc:api.call('sendMessage',chat_id=uid,text=str(exc)[:500])
        except Exception:
            LOG.warning('Telegram polling failed; retrying');time.sleep(5)

def http(ctl,token,port,apk=None):
    apk=apk or ApkAdmin(ctl)
    class Handler(BaseHTTPRequestHandler):
        def log_message(self,*a):pass
        def send_json(self,v,status=200):
            b=json.dumps(v,ensure_ascii=False).encode();self.send_response(status);self.send_header('Content-Type','application/json; charset=utf-8');self.send_header('Cache-Control','no-store');self.send_header('Content-Length',str(len(b)));self.end_headers();self.wfile.write(b)
        def do_GET(self):
            if self.path=='/healthz':self.send_json({'ok':True});return
            if self.path not in ('/','/apk-admin'):self.send_error(404);return
            b=(ROOT/('bot/apk_admin.html' if self.path=='/apk-admin' else 'bot/index.html')).read_bytes();self.send_response(200);self.send_header('Content-Type','text/html; charset=utf-8');self.send_header('Content-Length',str(len(b)));self.send_header('Cache-Control','no-store');self.end_headers();self.wfile.write(b)
        def do_POST(self):
            if self.path not in ('/api/status','/api/action','/api/apk/login','/api/apk/action'):self.send_error(404);return
            try:
                self.connection.settimeout(5);length=int(self.headers.get('Content-Length','0'))
                if not 0<length<=12000:raise ValueError('Invalid request size')
                req=json.loads(self.rfile.read(length))
                if not isinstance(req,dict):raise ValueError('Invalid request')
                if self.path.startswith('/api/apk/'):
                    if self.headers.get('Content-Type','').split(';')[0]!='application/json':raise ApiError('Invalid content type',415)
                    if self.path=='/api/apk/login':v=apk.login(req.get('code'))
                    else:
                        header=self.headers.get('Authorization','');v=apk.request(header[7:] if header.startswith('Bearer ') else '',req)
                    self.send_json({'ok':True,'data':v});return
                user=verify_init_data(req.get('initData'),token,max_age=3600)
                if not ctl.full(user['id']):raise ApiError('Доступ только администрации',403)
                if self.path=='/api/status':v=ctl.overview(user['id'])
                else:v=ctl.execute(user['id'],req['cmd'],req.get('args',[]))
                self.send_json({'ok':True,'data':v})
            except ApiError as e:self.send_json({'ok':False,'error':str(e)},e.status)
            except (ValueError,KeyError,TypeError,RuntimeError) as e:self.send_json({'ok':False,'error':str(e)[:300]},400)
            except Exception:LOG.warning('WebApp operation failed');self.send_json({'ok':False,'error':'Операция не выполнена'},500)
    server=ThreadingHTTPServer(('127.0.0.1',port),Handler);server.daemon_threads=True;return server

def main():
    logging.basicConfig(level=logging.INFO);token=os.environ['TG_BOT_TOKEN'];owner=os.environ['TG_OWNER_ID']
    ctl=Control(ROOT,owner,ROOT/'test_access.sqlite3');api=Telegram(token)
    apk=ApkAdmin(ctl);server=http(ctl,token,int(os.environ.get('REVOKED_WEB_PORT','18766')),apk)
    def telegram_worker():
        while True:
            try:
                info=api.call('getMe');webhook=api.call('getWebhookInfo')
                if webhook.get('url'):raise RuntimeError('Telegram webhook configured; polling unavailable')
                LOG.info('Telegram bot authenticated: @%s',info.get('username','unknown'))
                poll(api,ctl,apk)
            except Exception:
                LOG.warning('Telegram unavailable; retry in 15 seconds')
                time.sleep(15)
    threading.Thread(target=telegram_worker,daemon=True).start()
    LOG.info('Control WebApp on loopback; Telegram reconnects independently')
    server.serve_forever()
if __name__=='__main__':main()
