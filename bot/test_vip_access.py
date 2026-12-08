import os
import sqlite3
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

from control import Control
from main import poll
from test_pass_payments import FakeTelegram, StopPolling, message
from tg_link_access import code_for_login, grant_account, link_by_code, revoke_account
from vip_access import VipAccess, parse_vip_chat


CHAT_ID = -1001234567890
BUYER = 33333
GUEST = 44444
BOT = 11111
ACCOUNT = 'ABCDEF1234567890'
INVITE = 'https://t.me/+synthetic_vip_test'


def join_request(uid, chat_id=CHAT_ID, link=INVITE):
    return {'from': {'id': uid}, 'chat': {'id': chat_id}, 'invite_link': {'invite_link': link}}


class FakeVipTelegram(FakeTelegram):
    def __init__(self, *batches):
        super().__init__(*batches)
        self.members = {GUEST: 'administrator'}
        self.public = False
        self.can_remove = True
        self.lose_approval_response = False

    def call(self, method, **data):
        result = super().call(method, **data)
        if method == 'getUpdates':
            return result
        if method == 'getChat':
            return {'id': CHAT_ID, 'type': 'supergroup', 'username': 'public' if self.public else None}
        if method == 'getMe':
            return {'id': BOT}
        if method == 'getChatMember':
            if data['user_id'] == BOT:
                return {'status': 'administrator', 'can_invite_users': True, 'can_restrict_members': self.can_remove}
            return {'status': self.members.get(data['user_id'], 'left')}
        if method == 'createChatInviteLink':
            return {'invite_link': INVITE, 'creates_join_request': True}
        if method == 'approveChatJoinRequest':
            self.members[data['user_id']] = 'member'
            if self.lose_approval_response:
                raise RuntimeError('synthetic response lost')
        if method == 'unbanChatMember':
            self.members[data['user_id']] = 'left'
        return True


class VipAccessTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        db = self.root / 'test_access.sqlite3'
        sqlite3.connect(db).close()
        self.ctl = Control(self.root, '12345', db)
        self.api = FakeVipTelegram()
        self.vip = VipAccess(self.api, self.ctl, CHAT_ID)

    def activate(self):
        code = code_for_login(self.ctl.store, ACCOUNT)
        link_by_code(self.ctl.store, BUYER, code)
        grant_account(self.ctl.store, ACCOUNT, '7d', 'test')

    def test_vip_chat_must_be_private_and_access_requires_an_active_link(self):
        self.assertEqual(parse_vip_chat(str(CHAT_ID)), CHAT_ID)
        for invalid in ('@public', '33333', '-9007199254740999'):
            with self.assertRaises(ValueError):
                parse_vip_chat(invalid)
        with self.assertRaisesRegex(ValueError, 'активируй проходку'):
            self.vip.show_invite(BUYER)
        self.assertFalse(self.api.args('createChatInviteLink'))
        self.activate()
        self.api.public = True
        with self.assertRaisesRegex(ValueError, 'приватная'):
            self.vip.show_invite(BUYER)
        self.api.public = False
        self.api.can_remove = False
        with self.assertRaisesRegex(ValueError, 'права администратора'):
            self.vip.show_invite(BUYER)
        self.assertFalse(self.api.args('createChatInviteLink'))

    def test_forwarded_invite_cannot_admit_another_user_and_is_used_once(self):
        self.activate()
        self.vip.show_invite(BUYER)
        self.vip.show_invite(BUYER)
        invite, = self.api.args('createChatInviteLink')
        self.assertTrue(invite['creates_join_request'])
        self.assertNotIn('expire_date', invite)
        with patch('vip_access.time.time', return_value=time.time() + 3600):
            self.vip.sweep()
            self.vip.show_invite(BUYER)
        self.assertEqual(len(self.api.args('createChatInviteLink')), 1)
        self.vip.join_request(join_request(GUEST, chat_id=-1111))
        self.assertFalse(self.api.args('declineChatJoinRequest'))
        self.vip.join_request(join_request(GUEST))
        self.assertEqual(self.api.args('declineChatJoinRequest'), [{'chat_id': CHAT_ID, 'user_id': GUEST}])
        self.assertFalse(self.api.args('approveChatJoinRequest'))
        self.vip.join_request(join_request(BUYER))
        self.vip.join_request(join_request(BUYER))
        self.assertEqual(self.api.args('approveChatJoinRequest'), [{'chat_id': CHAT_ID, 'user_id': BUYER}])
        self.assertEqual(self.api.args('revokeChatInviteLink'), [{'chat_id': CHAT_ID, 'invite_link': INVITE}])
        self.vip.show_invite(BUYER)
        self.assertEqual(len(self.api.args('createChatInviteLink')), 1)

    def test_revocation_removes_only_managed_member_even_after_lost_approval_response(self):
        self.activate()
        self.vip.show_invite(BUYER)
        self.api.lose_approval_response = True
        self.vip.join_request(join_request(BUYER))
        self.assertTrue(self.api.args('revokeChatInviteLink'))
        self.vip.sweep()
        self.assertFalse(self.api.args('unbanChatMember'))
        revoke_account(self.ctl.store, ACCOUNT, 'test')
        self.vip.next_sweep = 0
        self.vip.sweep()
        call, = self.api.args('unbanChatMember')
        self.assertEqual(call['user_id'], BUYER)
        self.assertFalse(call['only_if_banned'])
        self.assertEqual(self.api.members[GUEST], 'administrator')
        self.vip.next_sweep = 0
        self.vip.sweep()
        self.assertEqual(len(self.api.args('unbanChatMember')), 1)

    def test_expiry_scan_keeps_an_existing_moderator_ban(self):
        self.activate()
        self.vip.show_invite(BUYER)
        self.vip.join_request(join_request(BUYER))
        revoke_account(self.ctl.store, ACCOUNT, 'test')
        self.api.members[BUYER] = 'kicked'
        self.vip.sweep()
        self.assertFalse(self.api.args('unbanChatMember'))
        self.assertEqual(self.api.members[BUYER], 'kicked')

    def test_expired_pass_cannot_be_used_through_an_existing_invitation(self):
        self.activate()
        self.vip.show_invite(BUYER)
        revoke_account(self.ctl.store, ACCOUNT, 'test')
        self.vip.join_request(join_request(BUYER))
        self.assertFalse(self.api.args('approveChatJoinRequest'))
        self.assertEqual(self.api.args('declineChatJoinRequest')[0]['user_id'], BUYER)
        grant_account(self.ctl.store, ACCOUNT, '7d', 'test')
        self.vip.join_request(join_request(BUYER))
        self.assertEqual(self.api.args('approveChatJoinRequest')[0]['user_id'], BUYER)

    def test_private_bot_exposes_vip_and_processes_join_requests(self):
        self.activate()
        def callback(update_id, action):
            return {'update_id': update_id, 'callback_query': {'id': str(update_id), 'data': action,
                    'from': {'id': BUYER}, 'message': {'chat': {'type': 'private', 'id': BUYER}}}}
        api = FakeVipTelegram([message(1, text='/start'), callback(2, 'pass:status'), callback(3, 'pass:vip'),
                               {'update_id': 4, 'chat_join_request': join_request(BUYER)}])
        with patch('main.ROOT', self.root), patch('main.atomic_json'), patch.dict(
                os.environ, {'AVIS_VIP_CHAT_ID': str(CHAT_ID)}, clear=True), self.assertRaises(StopPolling):
            poll(api, self.ctl)
        self.assertIn('chat_join_request', api.args('getUpdates')[0]['allowed_updates'])
        status = api.args('sendMessage')[1]
        self.assertEqual(status['reply_markup']['inline_keyboard'][0][0]['callback_data'], 'pass:vip')
        self.assertEqual(api.args('approveChatJoinRequest')[0]['user_id'], BUYER)
