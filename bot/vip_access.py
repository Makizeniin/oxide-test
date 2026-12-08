"""Pass-controlled invitations for a private Telegram supergroup or channel."""

import logging
import os
import re
import sqlite3
import threading
import time


LOG = logging.getLogger('revoked-control')
SWEEP_INTERVAL = 30
INVITE_RE = re.compile(r'https://t\.me/(?:\+|joinchat/)[A-Za-z0-9_-]+')


def parse_vip_chat(raw):
    raw = (raw or '').strip()
    if not raw:
        return None
    if not re.fullmatch(r'-[1-9][0-9]{0,15}', raw) or int(raw) <= -(2**52):
        raise ValueError('AVIS_VIP_CHAT_ID должен быть числовым ID приватной группы или канала.')
    return int(raw)


class VipAccess:
    def __init__(self, api, ctl, chat_id):
        self.api = api
        self.ctl = ctl
        self.chat_id = chat_id
        self.next_sweep = 0
        self.chat_verify_until = 0
        self.approval_lock = threading.Lock()
        if self.chat_id is not None:
            with self.ctl.store._session() as db:
                db.executescript('''
                    CREATE TABLE IF NOT EXISTS avis_vip_invites (
                        chat_id INTEGER NOT NULL, telegram_id INTEGER NOT NULL,
                        invite_link TEXT NOT NULL UNIQUE, expires INTEGER NOT NULL,
                        requested INTEGER NOT NULL DEFAULT 0,
                        PRIMARY KEY(chat_id, telegram_id));
                    CREATE TABLE IF NOT EXISTS avis_vip_members (
                        chat_id INTEGER NOT NULL, telegram_id INTEGER NOT NULL,
                        PRIMARY KEY(chat_id, telegram_id));
                ''')

    @classmethod
    def from_env(cls, api, ctl):
        try:
            chat_id = parse_vip_chat(os.environ.get('AVIS_VIP_CHAT_ID'))
        except ValueError as error:
            LOG.warning('%s', error)
            chat_id = None
        return cls(api, ctl, chat_id)

    def verify_chat(self):
        if time.monotonic() < self.chat_verify_until:
            return
        chat = self.api.call('getChat', chat_id=self.chat_id)
        if (chat.get('id') != self.chat_id or chat.get('type') not in ('supergroup', 'channel')
                or chat.get('username') or chat.get('active_usernames')):
            raise ValueError('Для VIP нужна приватная супергруппа или приватный канал.')
        bot_id = self.api.call('getMe').get('id')
        permissions = self.api.call('getChatMember', chat_id=self.chat_id, user_id=bot_id)
        if permissions.get('status') != 'administrator' or not (
                permissions.get('can_invite_users') and permissions.get('can_restrict_members')):
            raise ValueError('Боту нужны права администратора VIP-группы на приглашение и ограничение участников.')
        self.chat_verify_until = time.monotonic() + SWEEP_INTERVAL

    def member(self, uid):
        member = self.api.call('getChatMember', chat_id=self.chat_id, user_id=uid)
        status = member.get('status')
        if status == 'restricted' and member.get('is_member'):
            return 'member'
        return status

    def show_invite(self, uid):
        if self.chat_id is None:
            raise ValueError('VIP-группа пока не подключена.')
        profile = self.ctl.profile(uid)
        if not profile['can_join']:
            raise ValueError('Чтобы войти в VIP-группу, активируй проходку.')
        self.verify_chat()
        with self.ctl.store._session() as db:
            existing = db.execute('''SELECT invite_link FROM avis_vip_invites
                WHERE chat_id=? AND telegram_id=? AND expires=0''', (self.chat_id, uid)).fetchone()
            tracked = db.execute('SELECT 1 FROM avis_vip_members WHERE chat_id=? AND telegram_id=?',
                                 (self.chat_id, uid)).fetchone()
        if tracked and self.member(uid) in ('member', 'administrator', 'creator'):
            self.api.call('sendMessage', chat_id=uid, text='Ты уже в VIP-группе Avis Survival.')
            return
        if existing:
            link = existing['invite_link']
        else:
            invite = self.api.call('createChatInviteLink', chat_id=self.chat_id, name='Avis Survival VIP',
                                   creates_join_request=True)
            link = invite.get('invite_link')
            if not isinstance(link, str) or not INVITE_RE.fullmatch(link) or not invite.get('creates_join_request'):
                raise RuntimeError('Telegram не выдал приглашение с заявкой на вход.')
            with self.ctl.store._session() as db:
                db.execute('''INSERT INTO avis_vip_invites(chat_id,telegram_id,invite_link,expires) VALUES(?,?,?,?)
                    ON CONFLICT(chat_id,telegram_id) DO UPDATE SET invite_link=excluded.invite_link,
                    expires=excluded.expires,requested=0''', (self.chat_id, uid, link, 0))
        self.api.call('sendMessage', chat_id=uid, text='Твоё приглашение в VIP-группу. Открой его и подай заявку.',
                      reply_markup={'inline_keyboard': [[{'text': 'Подать заявку', 'url': link}]]})

    def answer(self, uid, accept, query_id):
        if query_id:
            self.api.call('answerChatJoinRequestQuery', chat_join_request_query_id=query_id,
                          result='approve' if accept else 'decline')
        else:
            method = 'approveChatJoinRequest' if accept else 'declineChatJoinRequest'
            self.api.call(method, chat_id=self.chat_id, user_id=uid)

    def approve(self, uid, link, query_id=None):
        with self.approval_lock:
            self.approve_current_invite(uid, link, query_id)

    def approve_current_invite(self, uid, link, query_id):
        self.verify_chat()
        # Record who we manage before calling Telegram so a lost response cannot leave untracked access.
        with self.ctl.store._session() as db:
            match = db.execute('''SELECT 1 FROM avis_vip_invites WHERE chat_id=? AND telegram_id=?
                AND invite_link=? AND (expires=0 OR expires>?) AND requested=1''',
                               (self.chat_id, uid, link, time.time())).fetchone()
            if not match:
                return
            db.execute('INSERT OR IGNORE INTO avis_vip_members VALUES(?,?)', (self.chat_id, uid))
        if not self.ctl.profile(uid)['can_join']:
            self.answer(uid, False, query_id)
            return
        try:
            self.answer(uid, True, query_id)
        except RuntimeError:
            member = self.member(uid)
            if member == 'kicked':
                with self.ctl.store._session() as db:
                    db.execute('UPDATE avis_vip_invites SET requested=0 WHERE chat_id=? AND invite_link=?',
                               (self.chat_id, link))
                return
            if member not in ('member', 'administrator', 'creator'):
                raise
        with self.ctl.store._session() as db:
            db.execute('DELETE FROM avis_vip_invites WHERE chat_id=? AND telegram_id=? AND invite_link=?',
                       (self.chat_id, uid, link))
        try:
            self.api.call('revokeChatInviteLink', chat_id=self.chat_id, invite_link=link)
        except RuntimeError:
            LOG.warning('Telegram не отозвал использованную VIP-ссылку до её истечения')

    def join_request(self, request):
        if self.chat_id is None or (request.get('chat') or {}).get('id') != self.chat_id:
            return
        sender = request.get('from') or {}
        uid = sender.get('id')
        if type(uid) is not int or not 0 < uid < 2**52 or sender.get('is_bot'):
            return
        query_id = request.get('query_id')
        link = (request.get('invite_link') or {}).get('invite_link')
        with self.ctl.store._session() as db:
            invite = db.execute('''SELECT telegram_id,expires FROM avis_vip_invites
                WHERE chat_id=? AND invite_link=?''', (self.chat_id, link)).fetchone()
        try:
            if not invite:
                if query_id:
                    self.api.call('answerChatJoinRequestQuery', chat_join_request_query_id=query_id, result='queue')
                return
            expired = invite['expires'] != 0 and invite['expires'] <= time.time()
            if invite['telegram_id'] != uid or expired or not self.ctl.profile(uid)['can_join']:
                self.answer(uid, False, query_id)
                return
            with self.ctl.store._session() as db:
                db.execute('UPDATE avis_vip_invites SET requested=1 WHERE chat_id=? AND invite_link=?',
                           (self.chat_id, link))
            self.approve(uid, link, query_id)
        except (RuntimeError, ValueError):
            LOG.warning('Telegram не обработал заявку в VIP-группу')

    def sweep(self):
        if self.chat_id is None or time.monotonic() < self.next_sweep:
            return
        self.next_sweep = time.monotonic() + SWEEP_INTERVAL
        now = time.time()
        with self.ctl.store._session() as db:
            db.execute('DELETE FROM avis_vip_invites WHERE chat_id=? AND expires>0 AND expires<=?', (self.chat_id, now))
            requests = db.execute('''SELECT telegram_id,invite_link FROM avis_vip_invites
                WHERE chat_id=? AND requested=1 ORDER BY expires LIMIT 8''', (self.chat_id,)).fetchall()
            expired = db.execute('''SELECT m.telegram_id FROM avis_vip_members m
                LEFT JOIN tg_v3_passes p ON p.telegram_id=CAST(m.telegram_id AS TEXT)
                WHERE m.chat_id=? AND (p.telegram_id IS NULL OR
                    (p.permanent=0 AND (p.expires IS NULL OR p.expires<=?)) OR
                    NOT EXISTS (SELECT 1 FROM tg_v3_links l WHERE l.telegram_id=CAST(m.telegram_id AS TEXT)))
                LIMIT 20''', (self.chat_id, now)).fetchall()
        for row in requests:
            try:
                if self.ctl.profile(row['telegram_id'])['can_join']:
                    self.approve(row['telegram_id'], row['invite_link'])
            except (RuntimeError, ValueError):
                LOG.warning('Согласование заявки в VIP-группу ещё ожидает Telegram')
        for row in expired:
            uid = row['telegram_id']
            try:
                self.verify_chat()
                member = self.member(uid)
                if member == 'member':
                    if self.ctl.profile(uid)['can_join']:
                        continue
                    # For current members Telegram removes membership without blocking a renewed invitation.
                    self.api.call('unbanChatMember', chat_id=self.chat_id, user_id=uid, only_if_banned=False)
                elif member not in ('creator', 'administrator', 'left', 'restricted', 'kicked'):
                    raise RuntimeError('Неизвестное состояние участника VIP')
                with self.ctl.store._session() as db:
                    db.execute('DELETE FROM avis_vip_members WHERE chat_id=? AND telegram_id=?', (self.chat_id, uid))
            except (RuntimeError, ValueError):
                LOG.warning('Telegram не снял истёкший доступ в VIP-группу, повторим')

    def maintain(self):
        while True:
            try:
                self.sweep()
            except sqlite3.Error:
                LOG.warning('База VIP-доступа временно недоступна')
            time.sleep(SWEEP_INTERVAL)
