"""Isolated control service for the Rust integration runtime; no production writes."""
import json, math, os, re, socket, subprocess, tempfile, threading, time, secrets, shutil
from contextlib import closing
from datetime import datetime, timezone
from pathlib import Path
import tg_link_access as access
from tg_store import TelegramStore

UNIT='revoked-17735e-game.service'
ROOT=Path(__file__).resolve().parent.parent
DEFAULT={'access':'passes','workers':7,'delegates':[],'devs':[],'wipe':None}

def atomic_json(path,data):
    fd,tmp=tempfile.mkstemp(prefix='.control-',dir=path.parent)
    try:
        with os.fdopen(fd,'w') as f:
            os.fchmod(f.fileno(),0o600);json.dump(data,f,ensure_ascii=False);f.flush();os.fsync(f.fileno())
        os.replace(tmp,path)
        d=os.open(path.parent,os.O_RDONLY)
        try:os.fsync(d)
        finally:os.close(d)
    finally:
        if os.path.exists(tmp):os.unlink(tmp)

def valid_uid(v):return bool(re.fullmatch(r'[1-9][0-9]{3,19}',str(v)))

def system(action):
    if action not in {'start','stop','restart','is-active'}:raise ValueError('Unsupported service action')
    p=subprocess.run(['systemctl','--user',action,UNIT],capture_output=True,text=True,timeout=35,check=False)
    if action=='is-active':return p.stdout.strip() or 'unknown'
    if p.returncode:raise RuntimeError('systemd: операция не выполнена; проверь журнал службы')
    return system('is-active')

class Control:
    def __init__(self,root,owner,db):
        self.root=Path(root).resolve();self.owner=str(owner);self.lock=threading.RLock()
        if not valid_uid(self.owner):raise ValueError('TG_OWNER_ID required')
        # Only the isolated copy, not an arbitrary production path.
        p=Path(db).resolve();expected=self.root/'test_access.sqlite3'
        if p!=expected or not p.is_file() or p.is_symlink():raise ValueError('Prepare isolated test_access.sqlite3 first')
        self.store=TelegramStore(p);self.wipe_tokens={}
        self.path=self.root/'solo_settings.json';self.ratepath=self.root/'01_SURVIVAL_1X_7778/server_rates.json'
    def settings(self):
        try:raw=json.loads(self.path.read_text())
        except FileNotFoundError:raw={}
        st={**DEFAULT,**raw}
        if st['access'] not in ('public','passes') or not isinstance(st['delegates'],list) or not all(valid_uid(v) for v in st['delegates']):raise ValueError('Invalid settings')
        return st
    def full(self,uid):return valid_uid(uid) and (str(uid)==self.owner or str(uid) in self.settings()['delegates'])
    def status(self):
        try:
            with socket.socket(socket.AF_UNIX,socket.SOCK_STREAM) as s:
                s.settimeout(1);s.connect(str(self.root/'control.sock'));s.sendall(b'status\n')
                with s.makefile('rb') as f: raw=f.readline(8193)
                if len(raw)>8192:raise ValueError('response too large')
                v=json.loads(raw)
                if v.get('ok'):return v
        except (OSError,ValueError):pass
        return {'ok':False,'mode':'isolated-test','state':'unavailable'}
    def profile(self,uid):
        p=access.telegram_profile(self.store,uid)
        if p.get('expires') is not None:p['expires_utc']=datetime.fromtimestamp(p['expires'],timezone.utc).isoformat()
        return p
    def overview(self,uid):
        v={'runtime':self.status(),'profile':self.profile(uid),'manager':self.full(uid),'owner':str(uid)==self.owner}
        if v['manager']:
            st=self.settings();v['settings']={'access':st['access'],'rate':json.loads(self.ratepath.read_text())['gather'],'wipe':st['wipe'],'delegates':st['delegates'] if v['owner'] else []}
        return v
    def wipe_now(self,uid,token):
        if uid!=self.owner:raise ValueError('Вайп доступен только владельцу')
        entry=self.wipe_tokens.pop(uid,None)
        if not entry or entry[0]<time.monotonic() or not secrets.compare_digest(entry[1],token):raise ValueError('Подтверждение истекло; запросите новое')
        save=self.root/'rust_test_players_v1.json'
        state=system('is-active')
        if state not in ('active','inactive','failed'):raise ValueError('Служба меняет состояние; попробуйте снова')
        if state=='active':system('stop')
        if system('is-active') not in ('inactive','failed'):raise RuntimeError('Не удалось остановить сервер')
        backup=None
        try:
            if not save.is_file() or save.is_symlink():raise ValueError('Нет корректного сохранения для вайпа')
            data=json.loads(save.read_text())
            if data.get('format')!='revoked-rust-test-players-v1' or not isinstance(data.get('players'),dict):raise ValueError('Неизвестный формат сохранения')
            extra=data.get('world_extra') or {}
            if not isinstance(extra,dict):raise ValueError('Неверное состояние мира')
            backups=self.root/'backups';backups.mkdir(mode=0o700,exist_ok=True)
            if backups.is_symlink():raise ValueError('Некорректная папка резервных копий')
            backup=backups/('wipe-'+datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%S')+'-'+secrets.token_hex(4)+'.json')
            atomic_json(backup,data)
            keep={k:v for k,v in extra.items() if k in {'moderation','roles','skin_denied','nicknames','hidden_dev','build_map','crate_edits'}}
            atomic_json(save,{'format':data['format'],'players':{},'world_extra':keep})
        except Exception:
            if state=='active':system('start')
            raise
        try:
            if state=='active':system('start')
        except Exception:
            atomic_json(save,data)
            try:system('start')
            except Exception:pass
            raise RuntimeError('Новый мир не запущен; сохранение восстановлено')
        return {'wiped':True,'backup':backup.name,'service':system('is-active')}
    def execute(self,uid,cmd,args):
        uid=str(uid)
        if not valid_uid(uid) or not isinstance(args,list) or len(args)>4 or any(not isinstance(a,str) or len(a)>128 for a in args):raise ValueError('Некорректная команда')
        with self.lock:
            if cmd=='profile' and not args:return self.profile(uid)
            if cmd=='status' and not args:return self.status()
            if cmd=='tickets' and not args:return self.store.tickets_for(uid)
            if cmd=='ticket' and len(args)==1 and args[0].strip():return {'id':self.store.new_ticket(uid,args[0].strip())}
            if cmd=='link' and len(args)==1:return {'linked':access.link_by_code(self.store,uid,args[0])}
            if cmd=='redeem' and len(args)==1:return access.redeem_referral(self.store,uid,args[0])
            if not self.full(uid):raise ValueError('Нет прав управления')
            st=self.settings()
            if cmd in ('dev','undev','devlist'):
                if uid!=self.owner:raise ValueError('Только владелец Telegram может управлять DEV')
                path=self.root/'telegram_dev_grants.json'
                try: ids=set(json.loads(path.read_text())['granted'])
                except FileNotFoundError:ids=set()
                if cmd=='devlist' and not args:return {'devs':sorted(ids)}
                if cmd not in ('dev','undev') or len(args)!=2 or args[1]!='confirm' or not re.fullmatch(r'[0-9a-fA-F]{8,32}',args[0]):raise ValueError('Укажите PlayFab ID и confirm')
                a=args[0].upper()
                (ids.add if cmd=='dev' else ids.discard)(a)
                if len(ids)>80:raise ValueError('Лимит DEV: 80')
                atomic_json(path,{'granted':sorted(ids)})
                self.store.audit(uid,cmd+':'+a,'ok')
                return {'devs':sorted(ids),'account':a,'permanent':cmd=='dev'}
            if cmd=='accounts'  and not args:
                with closing(self.store.connect()) as db:
                    return [dict(row) for row in db.execute('SELECT telegram_id,account FROM tg_v3_links ORDER BY telegram_id,account LIMIT 1000')]
            if cmd=='logs' and not args:
                p=subprocess.run(['journalctl','--user','-u',UNIT,'-n','60','--no-pager','-o','short-iso'],capture_output=True,text=True,timeout=10)
                if p.returncode:raise RuntimeError('Журнал недоступен')
                return {'lines':p.stdout[-12000:]}
            if cmd=='wipeprepare' and not args:
                if uid!=self.owner:raise ValueError('Только владелец')
                token=secrets.token_urlsafe(24);self.wipe_tokens[uid]=(time.monotonic()+60,token)
                return {'token':token,'expires_in':60}
            if cmd=='wipenow' and len(args)==1:return self.wipe_now(uid,args[0])
            if cmd=='inbox' and not args:return self.store.tickets()
            if cmd=='reply' and len(args)==2 and args[0].isdigit() and args[1].strip():
                self.store.reply_ticket(int(args[0]),args[1].strip());return {'answered':True}
            if cmd in ('on','off','restart') and args==['confirm']:
                return {'service':system({'on':'start','off':'stop','restart':'restart'}[cmd])}
            if cmd=='rate' and len(args)==1:
                n=float(args[0]);
                if not math.isfinite(n) or not .25<=n<=10000:raise ValueError('Рейт 0.25–10000')
                rates=json.loads(self.ratepath.read_text());rates['gather']=n;atomic_json(self.ratepath,rates);return {'rate':n,'applies':'До 1 секунды; текущие задания крафта сохраняют таймер'}
            if cmd=='access' and len(args)==1 and args[0] in ('passes','public'):
                st['access']=args[0];atomic_json(self.path,st);return {'access':args[0],'scope':'verified PlayFab accounts, new logins only'}
            if cmd in ('controller','uncontroller') and len(args)==2 and args[1]=='confirm':
                if uid!=self.owner or not valid_uid(args[0]) or args[0]==self.owner:raise ValueError('Только владелец меняет управляющих')
                ids=set(st['delegates']);(ids.add if cmd=='controller' else ids.discard)(args[0]);st['delegates']=sorted(ids);atomic_json(self.path,st);return {'delegates':st['delegates']}
            if cmd=='pass' and len(args)==3 and args[2]=='confirm':
                return {'expires':access.grant_account(self.store,args[0],args[1],'TG:'+uid)}
            if cmd=='unpass' and len(args)==2 and args[1]=='confirm':
                access.revoke_account(self.store,args[0],'TG:'+uid);return {'revoked':True}
            if cmd=='referral' and len(args)==3 and args[2]=='confirm':
                i,t=access.create_referral(self.store,args[0],int(args[1]),uid);return {'id':i,'code':t}
            if cmd=='wipecancel' and not args:
                st['wipe']=None;atomic_json(self.path,st);return {'wipe':None}
            if cmd=='cleanup' and args==['confirm']:
                total=count=0
                for p in (self.root/'bot').rglob('*.pyc'):
                    if p.is_file() and not p.is_symlink() and '__pycache__' in p.parts:
                        try:total+=p.stat().st_size;p.unlink();count+=1
                        except FileNotFoundError:pass
                return {'files':count,'bytes':total}
            raise ValueError('Команда недоступна или отсутствует confirm')
