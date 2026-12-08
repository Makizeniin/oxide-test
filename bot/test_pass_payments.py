import json
import os
import sqlite3
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from control import Control
from main import poll
from pass_payments import PASS_PAYLOAD, parse_pass_tiers, parse_pay_support
from tg_link_access import code_for_login

BUYER = 33333


class StopPolling(BaseException):
    pass


class FakeTelegram:
    def __init__(self, *batches):
        self.batches = iter(batches)
        self.calls = []

    def call(self, method, **data):
        self.calls.append((method, data))
        if method == 'getUpdates':
            try:
                return next(self.batches)
            except StopIteration:
                raise StopPolling from None
        return True

    def args(self, method):
        return [data for name, data in self.calls if name == method]


def message(update_id, uid=BUYER, chat_type='private', **body):
    chat_id = uid if chat_type == 'private' else -22222
    return {'update_id': update_id, 'message': {
        'from': {'id': uid}, 'chat': {'type': chat_type, 'id': chat_id}, **body,
    }}


def checkout(update_id, payload, stars, uid=BUYER):
    return {'update_id': update_id, 'pre_checkout_query': {
        'id': str(update_id), 'from': {'id': uid}, 'invoice_payload': payload,
        'total_amount': stars, 'currency': 'XTR',
    }}


class PassPaymentsTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        db = self.root / 'test_access.sqlite3'
        sqlite3.connect(db).close()
        self.ctl = Control(self.root, '12345', db)
        self.offset = self.root / 'bot_offset.json'

    def poll(self, api, **env):
        def write_offset(path, obj):
            path.write_text(json.dumps(obj), encoding='utf-8')

        with patch.dict(os.environ, env, clear=True), patch('main.ROOT', self.root), \
             patch('main.atomic_json', side_effect=write_offset), self.assertRaises(StopPolling):
            poll(api, self.ctl)

    def test_catalog_and_support_config(self):
        self.assertEqual(list(parse_pass_tiers('{"30d": 100, "7D": 20}')), ['7d', '30d'])
        for invalid in ('[]', '{"perm":12}', '{"11y":12}', '{"7d":true}', '{"7d":0}',
                        '{"7d":2147483648}', '{"7d":1.5}', '{"7d":1,"7D":2}', '{"7d":1,"7d":2}'):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                parse_pass_tiers(invalid)
        self.assertEqual(parse_pay_support('https://t.me/AvisSupport/'), '@AvisSupport')
        with self.assertRaises(ValueError):
            parse_pay_support('https://other.example/AvisSupport')

    def test_private_purchase_checkout_pending_then_link(self):
        callback = {'update_id': 4, 'callback_query': {
            'id': 'callback', 'data': 'pass:7d:25', 'from': {'id': BUYER},
            'message': {'chat': {'id': BUYER, 'type': 'private'}},
        }}
        purchase_api = FakeTelegram([
            message(1, text='/start'),
            message(2, text='/pass'),
            message(3, chat_type='group', text='/pass 7d'),
            callback,
            message(5, text='{"successful_payment": {"total_amount": 25}}'),
        ])
        self.poll(purchase_api, AVIS_PASS_TIERS='{"7d": 25}', AVIS_PASS_SUPPORT='@AvisSupport')
        self.assertEqual(json.loads(self.offset.read_text())['offset'], 6)
        self.assertIn('pre_checkout_query', purchase_api.args('getUpdates')[0]['allowed_updates'])
        self.assertIn('/pass', purchase_api.args('sendMessage')[0]['text'])
        home_rows = purchase_api.args('sendMessage')[0]['reply_markup']['inline_keyboard']
        self.assertEqual([button['text'] for row in home_rows for button in row],
                         ['Купить проходку', 'Моя проходка', 'Как войти'])
        self.assertEqual(purchase_api.args('sendMessage')[1]['reply_markup']['inline_keyboard'][0][0]['callback_data'],
                         'pass:7d:25')
        invoice, = purchase_api.args('sendInvoice')
        self.assertEqual(invoice['chat_id'], BUYER)
        self.assertEqual(invoice['currency'], 'XTR')
        self.assertEqual(invoice['provider_token'], '')
        self.assertEqual(invoice['prices'][0]['amount'], 25)
        self.assertTrue(invoice['payload'].startswith(PASS_PAYLOAD))
        self.assertFalse(self.ctl.profile(BUYER)['active'])

        payload = invoice['payload']
        receipt = {'invoice_payload': payload, 'total_amount': 25, 'currency': 'XTR',
                   'telegram_payment_charge_id': 'synthetic-charge'}
        settlement_api = FakeTelegram([
            checkout(6, payload, 24),
            checkout(7, payload, 25, uid=44444),
            checkout(8, payload, 25),
            message(9, chat_type='group', successful_payment=receipt),
            message(10, text='/paysupport'),
            message(11, successful_payment=receipt),
            message(12, successful_payment=receipt),
        ])
        self.poll(settlement_api, AVIS_PASS_SUPPORT='@AvisSupport')
        self.assertEqual(settlement_api.args('getUpdates')[0]['offset'], 6)
        answers = settlement_api.args('answerPreCheckoutQuery')
        self.assertEqual([answer['ok'] for answer in answers], [False, False, True])
        self.assertTrue(all(answer['error_message'] for answer in answers[:2]))
        notifications = [args['text'] for args in settlement_api.args('sendMessage')]
        self.assertIn('@AvisSupport', notifications[0])
        self.assertEqual(len(notifications), 2)
        self.assertIn('Оплачено на 7 дн.', notifications[1])
        self.assertEqual(json.loads(self.offset.read_text())['offset'], 13)
        profile = self.ctl.profile(BUYER)
        self.assertFalse(profile['active'])
        self.assertEqual(profile['pending_seconds'], 7 * 86400)

        code = code_for_login(self.ctl.store, 'ABCDEF0123456789')
        paid_buttons = settlement_api.args('sendMessage')[-1]['reply_markup']['inline_keyboard']
        self.assertEqual(paid_buttons[0][0]['callback_data'], 'pass:link')
        link_callback = {'update_id': 13, 'callback_query': {
            'id': 'enter-code', 'data': 'pass:link', 'from': {'id': BUYER},
            'message': {'chat': {'id': BUYER, 'type': 'private'}},
        }}
        link_api = FakeTelegram([link_callback, message(14, text=code), message(15, text='/pass')])
        self.poll(link_api)
        self.assertTrue(self.ctl.profile(BUYER)['active'])
        self.assertIn('Проходка активна до', link_api.args('sendMessage')[-1]['text'])

    def test_order_rejects_missing_support_or_stale_quote(self):
        disabled_api = FakeTelegram([message(1, text='/pass 7d')])
        self.poll(disabled_api, AVIS_PASS_TIERS='{"7d": 25}')
        self.assertFalse(disabled_api.args('sendInvoice'))
        expired_callback = {'update_id': 2, 'callback_query': {
            'id': 'stale-price', 'data': 'pass:7d:25', 'from': {'id': BUYER},
            'message': {'chat': {'id': BUYER, 'type': 'private'}},
        }}
        current_api = FakeTelegram([expired_callback, message(3, text='/pass 7d')])
        self.poll(current_api, AVIS_PASS_TIERS='{"7d": 35}', AVIS_PASS_SUPPORT='@AvisSupport')
        self.assertIn('Тариф изменился', current_api.args('sendMessage')[0]['text'])
        invoice, = current_api.args('sendInvoice')
        self.assertEqual(invoice['prices'][0]['amount'], 35)

    def test_paid_buyer_can_download_client_before_linking(self):
        def download(update_id, uid):
            return {'update_id': update_id, 'callback_query': {
                'id': str(update_id), 'data': 'pass:download', 'from': {'id': uid},
                'message': {'chat': {'id': uid, 'type': 'private'}},
            }}

        nonce = self.ctl.store.create_pass_invoice(BUYER, '7d', 25)
        receipt = {'invoice_payload': PASS_PAYLOAD + nonce, 'total_amount': 25, 'currency': 'XTR',
                   'telegram_payment_charge_id': 'synthetic-bootstrap-charge'}
        api = FakeTelegram([message(1, successful_payment=receipt), download(2, 44444), download(3, BUYER)])
        self.poll(api, AVIS_APK_FILE_ID='synthetic_document_id')
        self.assertFalse(self.ctl.profile(BUYER)['can_join'])
        confirmation = api.args('sendMessage')[0]['reply_markup']['inline_keyboard']
        self.assertEqual(confirmation[0][0]['callback_data'], 'pass:download')
        document, = api.args('sendDocument')
        self.assertEqual(document['chat_id'], BUYER)
        self.assertEqual(document['document'], 'synthetic_document_id')

    def test_database_failure_replays_receipt_after_restart(self):
        nonce = self.ctl.store.create_pass_invoice(BUYER, '7d', 25)
        receipt = {'invoice_payload': PASS_PAYLOAD + nonce, 'total_amount': 25, 'currency': 'XTR',
                   'telegram_payment_charge_id': 'synthetic-retry-charge'}
        batch = [message(8, text='/pass'), message(9, successful_payment=receipt)]
        failed_api = FakeTelegram(batch)
        with patch.object(self.ctl.store, 'settle_payment', side_effect=sqlite3.OperationalError('locked')), \
             patch('main.time.sleep', side_effect=StopPolling), self.assertLogs('revoked-control', level='WARNING'):
            self.poll(failed_api)
        self.assertEqual(json.loads(self.offset.read_text())['offset'], 9)
        self.assertEqual(self.ctl.profile(BUYER)['pending_seconds'], 0)

        retry_api = FakeTelegram([batch[1]])
        self.poll(retry_api)
        self.assertEqual(retry_api.args('getUpdates')[0]['offset'], 9)
        self.assertEqual(json.loads(self.offset.read_text())['offset'], 10)
        self.assertEqual(self.ctl.profile(BUYER)['pending_seconds'], 7 * 86400)


if __name__ == '__main__':
    unittest.main()
