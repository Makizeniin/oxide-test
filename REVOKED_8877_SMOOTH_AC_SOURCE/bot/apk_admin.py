"""Single-use Telegram pairing; no static APK credentials. Session bound to current manager and linked game account."""
import json, secrets, socket, threading, time, re, hashlib
from telegram_auth import ApiError
from tg_link_access import accounts_for

class ApkAdmin:
    def __init__(self, ctl):
        self.ctl=ctl; self.codes={}; self.sessions={}; self.lock=threading.Lock()
    def purge(self):
        now=time.monotonic()
        self.codes={k:v for k,v in self.codes.items() if v[1]>now}
        self.sessions={k:v for k,v in self.sessions.items() if v[1]>now}
    def issue(self, uid):
        uid=str(uid)
        if not self.ctl.full(uid): raise ApiError('Нет доступа',403)
        with self.lock:
            self.purge();self.codes={k:v for k,v in self.codes.items() if v[0]!=uid}
            code=secrets.token_urlsafe(18);self.codes[code]=(uid,time.monotonic()+300);return code
    def login(self, code):
        if not isinstance(code,str) or not re.fullmatch(r'[A-Za-z0-9_-]{24}',code):raise ApiError('Неверный или истёкший код',401)
        with self.lock:
            self.purge();value=self.codes.pop(code,None)
            if not value or not self.ctl.full(value[0]):raise ApiError('Неверный или истёкший код',401)
            uid=value[0];self.sessions={k:v for k,v in self.sessions.items() if v[0]!=uid}; token=secrets.token_urlsafe(32);self.sessions[token]=(uid,time.monotonic()+3600)
        return {'token':token,'accounts':accounts_for(self.ctl.store,uid)}
    def user(self, token):
        if not isinstance(token,str) or len(token)!=43:raise ApiError('Войдите заново',401)
        with self.lock:self.purge();v=self.sessions.get(token)
        if not v or not self.ctl.full(v[0]):raise ApiError('Войдите заново',401)
        return v[0]
    def request(self, token, req):
        op=req.get('op');acc=req.get('account');args=req.get('args',[])
        game=isinstance(token,str) and re.fullmatch(r'g\.[0-9a-f]{64}',token) is not None
        uid=None if game else self.user(token)
        if game and (not isinstance(acc,str) or not re.fullmatch(r'[A-Za-z0-9]{1,64}',acc) or type(req.get('net_id')) is not int):raise ApiError('Некорректная игровая сессия',401)
        if op=='logout' and not game:
            with self.lock:self.sessions.pop(token,None)
            return {'message':'Вы вышли'}
        if op=='status' and not game:return self.ctl.overview(uid)
        if not game and (not isinstance(acc,str) or acc not in accounts_for(self.ctl.store,uid)):raise ApiError('Аккаунт не привязан к Telegram',403)
        if op not in {'players','tp','tphere','kick','ban','unban','mute','unmute','banlist','day','night','save','heal','give','items','fly','noclip','speed','invis','logout','kitpvp','clearcopters'} or not isinstance(args,list) or len(args)>3 or any(not isinstance(a,str) or len(a)>160 for a in args):raise ApiError('Некорректное действие',400)
        payload={'account':acc,'op':op,'args':args}
        if game:payload['game_proof']=hashlib.sha256(token[2:].encode('ascii')).hexdigest()
        if 'net_id' in req:
            n=req['net_id']
            if type(n) is not int or not 1<=n<=4294967295:raise ApiError('Некорректный игровой ID',400)
            payload['net_id']=n
        raw=json.dumps(payload,ensure_ascii=False).encode()+b'\n'
        if len(raw)>4096:raise ApiError('Слишком длинный запрос',400)
        try:
            with socket.socket(socket.AF_UNIX,socket.SOCK_STREAM) as s:
                s.settimeout(5);s.connect(str(self.ctl.root/'control.sock'));s.sendall(raw)
                with s.makefile('rb') as f:res=f.readline(65537)
            if not res or len(res)>65536:raise ValueError('Ответ не получен')
            v=json.loads(res)
        except (OSError,ValueError):raise ApiError('Нет ответа игрового сервера. Проверьте результат перед повтором.',503) from None
        if op!='players' and not game:self.ctl.store.audit(uid,'apk:'+op,'ok' if v.get('ok') else 'denied')
        if not v.get('ok'):raise ApiError(str(v.get('error','Действие не выполнено'))[:250],401 if game and op=='players' else 400)
        return v
