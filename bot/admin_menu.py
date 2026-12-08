"""Private, role-checked Telegram inline controls. No shell or raw commands."""
import os, secrets, time
from contextlib import closing
from control import valid_uid

class AdminMenu:
    def __init__(self, ctl):
        self.ctl=ctl; self.sessions={}; self.pending={}
    def allowed(self,uid):return self.ctl.full(uid)
    def panel(self,uid,title,rows,back=True):
        # Each render invalidates earlier buttons, including confirmations.
        nonce=secrets.token_hex(8); actions={}; keyboard=[]
        for row in rows+([[('‹ Главное меню',('home',))]] if back else []):
            line=[]
            for label,action in row:
                if action[0]=='url':line.append({'text':label,'web_app':{'url':action[1]}});continue
                key=str(len(actions));actions[key]=action
                line.append({'text':label,'callback_data':f'ad:{nonce}:{key}'})
            keyboard.append(line)
        now=time.monotonic();self.sessions={k:v for k,v in self.sessions.items() if v[0]>now};self.sessions[str(uid)]=(now+900,nonce,actions)
        return title,{'inline_keyboard':keyboard}
    def home(self,uid,notice=''):
        if not self.allowed(uid):raise ValueError('Нет прав управления')
        self.pending.pop(str(uid),None)
        v=self.ctl.overview(uid);r=v['runtime'];s=v['settings'];online=f"{r.get('online',0)}/{r.get('capacity','?')}" if r.get('ok') else 'Недоступен'
        title=f"Avis Survival  •  ПУЛЬТ\n━━━━━━━━━━━━━━\n{'🟢 Сервер доступен' if r.get('ok') else '🔴 Сервер недоступен'}\n👥 Онлайн: {online}\n⚡ Рейт: ×{s['rate']}\n🔐 Доступ: {'По проходкам' if s['access']=='passes' else 'Открытый'}\n⏱ Аптайм: {int(r.get('uptime_seconds',0))//60} мин."
        rows=[[('🔄 Обновить',('home',)),('🖥 Сервер',('server',))],[('⚙ Настройки',('settings',)),('🎫 Проходки',('accounts',0))],[('📩 Обращения',('tickets',)),('🧹 Обслуживание',('maintenance',))]]
        if v['owner']:rows.append([('👑 Управляющие',('delegates',0)),('DEV',('devmenu',))])
        url=os.environ.get('TG_WEBAPP_URL','')
        if url.startswith('https://'):rows.append([('🌐 Открыть WebApp',('url',url))])
        return self.panel(uid,title+('\n\n'+notice if notice else ''),rows,False)
    def confirm(self,uid,cmd,args,label):
        return self.panel(uid,'Подтверждение\n━━━━━━━━━━━━━━\n'+label,[[('✓ Подтвердить',('execute',cmd,tuple(args))),('✕ Отмена',('home',))]])
    def accounts(self,uid,page,delegates=False):
        if delegates and str(uid)!=self.ctl.owner:raise ValueError('Только владелец')
        with closing(self.ctl.store.connect()) as db:
            rows=db.execute('SELECT telegram_id,account FROM tg_v3_links ORDER BY telegram_id,account LIMIT 9 OFFSET ?', (page*8,)).fetchall()
        buttons=[[('По Telegram ID',('delegate_input',))]] if delegates else []
        for row in rows[:8]:
            a,t=row['account'],row['telegram_id'];buttons.append([(f'{a} · TG {t}',('delegate',t) if delegates else ('account',a))])
        nav=[];key='delegates' if delegates else 'accounts'
        if page:nav.append(('‹ Назад', (key,page-1)))
        if len(rows)>8:nav.append(('Далее ›',(key,page+1)))
        if nav:buttons.append(nav)
        return self.panel(uid,('👑 Управляющие' if delegates else '🎫 Выбери привязанный аккаунт')+f'\nСтраница {page+1}'+('\nНет привязанных аккаунтов' if not rows else ''),buttons)
    def delegate_account(self, uid, target):
        if str(uid) != self.ctl.owner:
            raise ValueError('Только владелец')
        return self.panel(uid, f'👑 Telegram {target}', [[
            ('Назначить', ('confirm', 'controller', (target, 'confirm'), f'Назначить управляющего {target}?')),
            ('Отозвать', ('confirm', 'uncontroller', (target, 'confirm'), f'Отозвать управление {target}?')),
        ]])
    def dispatch(self,uid,data):
        if not self.allowed(uid):raise ValueError('Нет прав управления')
        v=self.sessions.get(str(uid));parts=data.split(':')
        if len(parts)!=3 or parts[0]!='ad' or not v or v[0]<time.monotonic() or parts[1]!=v[1] or parts[2] not in v[2]:raise ValueError('Меню устарело. Открой /start.')
        a=v[2][parts[2]];self.sessions.pop(str(uid),None);k=a[0]
        if k=='home':return self.home(uid)
        if k=='devmenu':
            if str(uid)!=self.ctl.owner:raise ValueError('Только владелец')
            ids=self.ctl.execute(uid,'devlist',[])['devs']
            return self.panel(uid,'Постоянные DEV: '+(', '.join(ids) or 'нет')+'\nНапиши /dev PLAYFAB_ID или /undev PLAYFAB_ID. Подтверди кнопкой.',[])
        if k=='server':return self.panel(uid,'🖥 Управление сервером',[[('▶ Запустить',('confirm','on',('confirm',),'Запустить игровой сервер?'))],[('🔄 Перезапустить',('confirm','restart',('confirm',),'Перезапустить игровой сервер?'))],[('⏹ Остановить',('confirm','off',('confirm',),'Остановить игровой сервер? Бот продолжит работу.'))]])
        if k=='settings':return self.panel(uid,'⚙ Игровые настройки\nВыбери рейт или режим доступа.',[[('×1',('execute','rate',('1',))),('×3',('execute','rate',('3',))),('×5',('execute','rate',('5',)))],[('×10',('execute','rate',('10',))),('×20',('execute','rate',('20',)))],[('🔒 По проходкам',('confirm','access',('passes',),'Включить проходки?')),('🔓 Открыть',('confirm','access',('public',),'Открыть вход проверенным аккаунтам PlayFab?'))]])
        if k in ('accounts','delegates'):return self.accounts(uid,a[1],k=='delegates')
        if k=='account':
            account=a[1];return self.panel(uid,'🎫 '+account,[[('7 дней',('confirm','pass',(account,'7d','confirm'),'Выдать 7 дней: '+account)),('14 дней',('confirm','pass',(account,'14d','confirm'),'Выдать 14 дней: '+account)),('30 дней',('confirm','pass',(account,'30d','confirm'),'Выдать 30 дней: '+account))],[('Навсегда',('confirm','pass',(account,'perm','confirm'),'Выдать бессрочную проходку: '+account))],[('Отозвать',('confirm','unpass',(account,'confirm'),'Отозвать проходку: '+account))]])
        if k=='delegate':
            return self.delegate_account(uid,a[1])
        if k=='delegate_input':
            if str(uid)!=self.ctl.owner:raise ValueError('Только владелец')
            self.pending[str(uid)]=(time.monotonic()+300,'delegate',None)
            return self.panel(uid,'Введи числовой Telegram ID управляющего.',[])
        if k=='maintenance':return self.panel(uid,'🧹 Обслуживание\nОчистка только Python-кэша, без удаления мира или баз.',[[('Очистить кэш',('confirm','cleanup',('confirm',),'Удалить Python-кэш?'))],[('Отменить расписание вайпа',('confirm','wipecancel',(),'Отменить запись расписания вайпа?'))]])
        if k=='tickets':
            tickets=self.ctl.execute(uid,'inbox',[]);return self.panel(uid,'📩 Новые обращения: '+str(len(tickets)),[[(f"#{t['id']} · {str(t['message'])[:45]}",('ticket',t['id']))] for t in tickets])
        if k=='ticket':
            t=next((t for t in self.ctl.execute(uid,'inbox',[]) if t['id']==a[1]),None)
            if t is None:return self.home(uid,'Обращение уже закрыто')
            return self.panel(uid,f"📩 #{t['id']}\n{str(t['message'])[:1500]}",[[('Ответить',('reply',t['id']))]])
        if k=='reply':
            self.pending[str(uid)]=(time.monotonic()+300,'ticket',a[1]);return self.panel(uid,'Напиши текст ответа (до 128 символов).',[])
        if k=='confirm':return self.confirm(uid,a[1],a[2],a[3])
        if k=='execute':
            self.ctl.execute(uid,a[1],list(a[2]));return self.home(uid,'✓ Операция выполнена')
        raise ValueError('Неизвестное действие')
    def reply(self,uid,text):
        p=self.pending.pop(str(uid),None)
        if not p or p[0]<time.monotonic():return None
        if not self.allowed(uid):raise ValueError('Нет прав управления')
        if p[1]=='delegate':
            target=text.strip()
            if not valid_uid(target) or target==self.ctl.owner:
                raise ValueError('Введи числовой Telegram ID другого аккаунта.')
            return self.delegate_account(uid,target)
        if not text.strip() or len(text)>128:raise ValueError('Ответ должен содержать 1–128 символов')
        self.ctl.execute(uid,'reply',[str(p[2]),text]);return self.home(uid,'✓ Ответ сохранён')
