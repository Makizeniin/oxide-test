"""Standalone Telegram long polling and authenticated loopback Mini App."""
import json, logging, os, threading, time, urllib.request, urllib.error
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from control import Control, ROOT, atomic_json
from telegram_auth import verify_init_data, ApiError
from apk_admin import ApkAdmin
from admin_menu import AdminMenu
from pass_payments import PASS_CALLBACK, PassPayments, pass_button, private_user
from vip_access import VipAccess
LOG=logging.getLogger('revoked-control')
class Telegram:
    def __init__(self,token):self.token=token
    def call(self,method,**data):
        req=urllib.request.Request('https://api.telegram.org/bot'+self.token+'/'+method,data=json.dumps(data).encode(),headers={'Content-Type':'application/json'})
        try:
            timeout = 3 if method in ('answerPreCheckoutQuery', 'answerChatJoinRequestQuery') else 35
            with urllib.request.urlopen(req,timeout=timeout) as r:v=json.load(r)
        except urllib.error.HTTPError as e:
            raise RuntimeError(f'Telegram HTTP {e.code}') from None
        except (OSError, ValueError):
            raise RuntimeError('Telegram network or JSON error') from None
        if not v.get('ok'):raise RuntimeError('Telegram API rejected request')
        return v['result']

def poll(api,ctl,apk=None,vip=None):
    path=ROOT/'bot_offset.json'
    try:offset=int(json.loads(path.read_text())['offset'])
    except FileNotFoundError:offset=0
    url=os.environ.get('TG_WEBAPP_URL','')
    if url and not url.startswith('https://'):raise ValueError('WebApp requires HTTPS')
    menu=AdminMenu(ctl)
    vip = vip if vip is not None else VipAccess.from_env(api, ctl)
    payments=PassPayments.from_env(api,ctl,vip)
    update_types = ['message', 'callback_query', 'pre_checkout_query']
    if vip.chat_id is not None:
        update_types.append('chat_join_request')
    def send(uid,panel,include_pass=False):
        text,keys=panel
        keys['inline_keyboard'].append([{'text':'Код входа в APK','callback_data':'apk_pair'}])
        if include_pass:keys['inline_keyboard'].append([pass_button('Моя проходка','status')])
        api.call('sendMessage',chat_id=uid,text=text,reply_markup=keys)
    while True:
        try:
            updates=api.call('getUpdates',offset=offset,timeout=25,allowed_updates=update_types)
            # Checkout queries expire independently of update acknowledgement.
            for update in updates:
                query=update.get('pre_checkout_query')
                if isinstance(query,dict):payments.checkout(query)
            for update in updates:
                msg=update.get('message') or {};sender=msg.get('from') or {}
                uid=private_user(msg,sender)
                receipt='successful_payment' in msg
                if receipt and uid is not None:
                    payments.successful_payment(uid,msg['successful_payment'])
                request = update.get('chat_join_request')
                if isinstance(request, dict):
                    vip.join_request(request)
                # A finished payment must be durable before the next getUpdates call acknowledges it.
                next_offset=update['update_id']+1
                atomic_json(path,{'offset':next_offset})
                offset=next_offset
                if receipt or 'pre_checkout_query' in update or isinstance(request,dict):continue
                cb=update.get('callback_query')
                if cb:
                    uid=private_user(cb.get('message') or {},cb.get('from') or {})
                    data=cb.get('data')
                    if isinstance(data,str) and data.startswith(PASS_CALLBACK) and uid is not None:
                        payments.callback(uid,cb)
                    elif apk and data=='apk_pair' and uid is not None and ctl.full(uid):
                        code=apk.issue(uid);api.call('answerCallbackQuery',callback_query_id=cb['id'],text='Код создан');api.call('sendMessage',chat_id=uid,text='Одноразовый код для ADMIN в APK (5 минут):\n'+code+'\nНе передавайте его другим людям.')
                    elif isinstance(data,str) and data.startswith('ad:') and uid is not None and ctl.full(uid):
                        try:panel=menu.dispatch(uid,data);api.call('answerCallbackQuery',callback_query_id=cb['id']);send(uid,panel)
                        except (ValueError,RuntimeError) as exc:api.call('answerCallbackQuery',callback_query_id=cb['id'],text=str(exc)[:180])
                    else:api.call('answerCallbackQuery',callback_query_id=cb['id'],text='Откройте /start')
                    continue
                if uid is None:continue
                raw=msg.get('text')
                if not isinstance(raw,str):continue
                parts=raw.strip().split();cmd=parts[0].lower() if parts else ''
                try:
                    if cmd=='/link' and len(parts)==2:
                        payments.link(uid,parts[1]);continue
                    if cmd=='/link':payments.prompt_link(uid);continue
                    if payments.accept_link_text(uid,raw.strip()):continue
                    if cmd=='/profile':api.call('sendMessage',chat_id=uid,text=json.dumps(ctl.profile(uid),ensure_ascii=False));continue
                    if cmd=='/pass' or (cmd=='/start' and parts[1:]==['pass']):
                        if cmd=='/start' or len(parts)==1:payments.show(uid)
                        elif len(parts)==2:payments.create_invoice(uid,parts[1])
                        else:raise ValueError('Откройте /pass или укажите срок, например /pass 7d.')
                        continue
                    if cmd=='/paysupport':payments.support_help(uid);continue
                    if cmd=='/help':payments.help(uid);continue
                    if not ctl.full(uid):
                        payments.home(uid);continue
                    if cmd in ('/dev','/undev') and len(parts)==2 and str(uid)==ctl.owner:
                        a=parts[1].upper();send(uid,menu.confirm(uid,cmd[1:],(a,'confirm'),('Выдать' if cmd=='/dev' else 'Отозвать')+' постоянный DEV: '+a));continue
                    if cmd=='/devlist' and str(uid)==ctl.owner:
                        ids=ctl.execute(uid,'devlist',[])['devs'];api.call('sendMessage',chat_id=uid,text='DEV: '+(', '.join(ids) or 'нет'));continue
                    panel=menu.reply(uid,raw) if cmd!='/start' else None
                    send(uid,panel or menu.home(uid),include_pass=cmd=='/start')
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
    vip=VipAccess.from_env(api,ctl)
    if vip.chat_id is not None:
        threading.Thread(target=vip.maintain,name='telegram-vip',daemon=True).start()
    def telegram_worker():
        while True:
            try:
                info=api.call('getMe');webhook=api.call('getWebhookInfo')
                if webhook.get('url'):raise RuntimeError('Telegram webhook configured; polling unavailable')
                LOG.info('Telegram bot authenticated: @%s',info.get('username','unknown'))
                poll(api,ctl,apk,vip)
            except Exception:
                LOG.warning('Telegram unavailable; retry in 15 seconds')
                time.sleep(15)
    threading.Thread(target=telegram_worker,daemon=True).start()
    LOG.info('Control WebApp on loopback; Telegram reconnects independently')
    server.serve_forever()
if __name__=='__main__':main()
