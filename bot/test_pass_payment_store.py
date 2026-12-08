from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import sqlite3
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import tg_link_access as access
from tg_store import TelegramStore


class PassPaymentStoreTests(unittest.TestCase):
    uid = '12345'
    account = '0123456789ABCDEF'
    start = 1_800_000_000
    day = 86400

    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.db = Path(directory.name) / 'telegram.sqlite3'
        self.store = TelegramStore(self.db)

    def invoice(self, period='7d', stars=70, now=None):
        with patch('tg_store.time.time', return_value=self.start if now is None else now):
            return self.store.create_pass_invoice(self.uid, period, stars)

    def settle(self, nonce, charge_id='test-charge', stars=70, now=None):
        with patch('tg_store.time.time', return_value=self.start if now is None else now):
            return self.store.settle_payment(self.uid, nonce, charge_id, stars, 'XTR')

    def link(self, account=None, now=None):
        account = account or self.account
        now = self.start if now is None else now
        code = access.code_for_login(self.store, account, now=now)
        self.assertEqual(access.link_by_code(self.store, self.uid, code, now=now), account)

    def test_prepaid_purchases_accumulate_and_start_on_first_link(self):
        first = self.invoice()
        second = self.invoice('30d', 270, self.start + 4)
        info, grant_id, created = self.settle(first)
        self.assertIsNone(grant_id)
        self.assertTrue(created)
        self.assertEqual(info['state'], 'pending')
        self.assertEqual(info['pending_seconds'], 7 * self.day)
        self.assertIsNone(info['expires'])
        self.assertFalse(self.settle(first)[2])
        self.settle(second, 'second-charge', 270, self.start + 4)

        link_time = self.start + 40 * self.day
        self.store = TelegramStore(self.db)
        profile = access.telegram_profile(self.store, self.uid, now=link_time)
        self.assertEqual(profile['pending_seconds'], 37 * self.day)
        self.assertFalse(profile['can_join'])
        self.assertEqual(access.status(self.store, self.account, now=link_time), ('unlinked', None))

        self.link(now=link_time)
        second_account = '0011223344556677'
        second_code = access.code_for_login(self.store, second_account, now=link_time + self.day)
        with self.assertRaisesRegex(ValueError, 'уже привязан'):
            access.link_by_code(self.store, self.uid, second_code, now=link_time + self.day)
        expiry = link_time + 37 * self.day
        self.assertEqual(access.status(self.store, self.account, now=link_time + self.day), ('active', expiry))
        self.assertEqual(access.status(self.store, second_account, now=link_time + self.day), ('unlinked', None))
        self.assertEqual(access.link_by_code(self.store, '77777', second_code, now=link_time + self.day), second_account)
        self.assertEqual(access.status(self.store, second_account, now=link_time + self.day), ('pending', None))
        info, _, created = self.settle(first, now=link_time + self.day)
        self.assertFalse(created)
        self.assertEqual(info['pending_seconds'], 0)
        self.assertEqual(info['expires'], expiry)

    def test_legacy_second_link_has_no_pass_and_paid_primary_cannot_be_unlinked(self):
        self.link()
        self.settle(self.invoice())
        alias = '0011223344556677'
        with self.store._session() as db:
            db.execute('INSERT INTO tg_v3_links VALUES (?,?,?)', (self.uid, alias, self.start + 1))
        self.assertEqual(access.accounts_for(self.store, self.uid), [self.account])
        self.assertEqual(access.status(self.store, alias, now=self.start + 2), ('other_account', None))
        self.assertEqual(access.unlink(self.store, self.uid, 'owner', now=self.start + 2), alias)
        with self.assertRaisesRegex(ValueError, 'нельзя переносить'):
            access.unlink(self.store, self.uid, 'owner', now=self.start + 2)
        self.assertTrue(access.telegram_profile(self.store, self.uid, now=self.start + 2)['can_join'])

    def test_linked_purchase_renews_from_later_of_now_and_expiry(self):
        self.link()
        first, _, _ = self.settle(self.invoice())
        self.assertEqual(first['expires'], self.start + 7 * self.day)

        renewal_at = self.start + self.day
        second = self.invoice(now=renewal_at)
        renewal, _, _ = self.settle(second, 'second-charge', now=renewal_at)
        self.assertEqual(renewal['expires'], self.start + 14 * self.day)

        expired_at = self.start + 20 * self.day
        third = self.invoice(now=expired_at)
        restarted, _, _ = self.settle(third, 'third-charge', now=expired_at)
        self.assertEqual(restarted['expires'], expired_at + 7 * self.day)

    def test_buyer_amount_currency_and_charge_have_to_match(self):
        invoice = self.invoice()
        with patch('tg_store.time.time', return_value=self.start):
            self.assertEqual(self.store.validate_invoice(self.uid, invoice, 70, 'XTR')['kind'], 'access_pass')
            for uid, stars, currency in [('98765', 70, 'XTR'), (self.uid, 71, 'XTR'), (self.uid, 70, 'USD')]:
                self.assertIsNone(self.store.validate_invoice(uid, invoice, stars, currency))
                with self.assertRaises(ValueError):
                    self.store.settle_payment(uid, invoice, 'bad-charge', stars, currency)
        self.assertTrue(self.settle(invoice)[2])
        with self.assertRaises(ValueError):
            self.settle(invoice, 'different-charge')
        with self.assertRaises(ValueError):
            self.settle(self.invoice(now=self.start + 4))

    def test_purchase_confirmed_after_permanent_grant_keeps_permanent_access(self):
        self.link()
        nonce = self.invoice()
        access.grant_account(self.store, self.account, 'perm', 'admin', now=self.start + 4)
        with self.assertRaisesRegex(ValueError, 'бессрочная'):
            self.invoice(now=self.start + 4)
        with patch('tg_store.time.time', return_value=self.start + 4):
            self.assertIsNone(self.store.validate_invoice(self.uid, nonce, 70, 'XTR'))
        paid, _, created = self.settle(nonce, now=self.start + 5)
        self.assertTrue(created)
        self.assertTrue(paid['permanent'])
        self.assertIsNone(paid['expires'])
        self.assertFalse(self.settle(nonce, now=self.start + 5)[2])
        self.assertEqual(access.status(self.store, self.account, now=self.start + self.day), ('active', None))

    def test_duplicate_callbacks_concurrently_apply_only_one_extension(self):
        self.link()
        nonce = self.invoice()
        with patch('tg_store.time.time', return_value=self.start):
            with ThreadPoolExecutor(max_workers=4) as workers:
                results = list(workers.map(
                    lambda _: self.store.settle_payment(self.uid, nonce, 'same-charge', 70, 'XTR'), range(4)))
        self.assertEqual(sum(created for _, _, created in results), 1)
        self.assertEqual(access.status(self.store, self.account, now=self.start), ('active', self.start + 7 * self.day))

    def test_failed_credit_rolls_back_receipt_and_can_be_retried(self):
        self.link()
        nonce = self.invoice()
        with self.store._session() as db:
            db.execute("CREATE TRIGGER reject_credit BEFORE INSERT ON tg_v3_passes BEGIN SELECT RAISE(ABORT,'retry'); END")
        with self.assertRaisesRegex(sqlite3.IntegrityError, 'retry'):
            self.settle(nonce)
        with self.store._session() as db:
            self.assertIsNone(db.execute('SELECT charge_id FROM invoices WHERE nonce=?', (nonce,)).fetchone()[0])
            db.execute('DROP TRIGGER reject_credit')
        late_time = self.start + 2 * self.day
        with patch('tg_store.time.time', return_value=late_time):
            self.assertIsNone(self.store.validate_invoice(self.uid, nonce, 70, 'XTR'))
        paid, _, created = self.settle(nonce, now=late_time)
        self.assertTrue(created)
        self.assertEqual(paid['expires'], late_time + 7 * self.day)

    def test_existing_grant_and_wallet_invoices_keep_their_settlement(self):
        self.link()
        with patch('tg_store.time.time', return_value=self.start):
            wallet_invoice = self.store.invoice(self.uid, self.account, 'wallet', 70, 'bot_coins', '', 100)
        with patch('tg_store.time.time', return_value=self.start + 4):
            donate_invoice = self.store.invoice(self.uid, self.account, 'quarry', 70, 'donate', 'quarry', 1)
        wallet, grant_id, created = self.settle(wallet_invoice, 'wallet-charge')
        self.assertEqual(wallet['kind'], 'bot_coins')
        self.assertIsNone(grant_id)
        self.assertTrue(created)
        self.assertEqual(self.store.wallet(self.uid)['balance'], 120)
        _, grant_id, created = self.settle(donate_invoice, 'donate-charge', now=self.start + 4)
        self.assertEqual([(row['id'], row['value']) for row in self.store.pending(self.account)], [(grant_id, 'quarry')])
        self.assertTrue(created)
        self.assertFalse(self.settle(donate_invoice, 'donate-charge', now=self.start + 4)[2])

    def test_existing_database_keeps_v3_state_when_adding_prepaid_table(self):
        self.link()
        original_expiry = access.grant_account(self.store, self.account, '7d', 'admin', now=self.start)
        with self.store._session() as db:
            db.execute('DROP TABLE tg_v3_prepaid_passes')
            db.execute('DROP INDEX idx_tg_v3_links_uid')
            db.execute('ALTER TABLE tg_v3_links RENAME TO fixture_links')
            db.execute('CREATE TABLE tg_v3_links (telegram_id TEXT PRIMARY KEY, account TEXT NOT NULL UNIQUE, linked_at REAL NOT NULL)')
            db.execute('INSERT INTO tg_v3_links SELECT * FROM fixture_links')
            db.execute('DROP TABLE fixture_links')

        self.store = TelegramStore(self.db)
        self.assertEqual(access.status(self.store, self.account, now=self.start), ('active', original_expiry))
        paid, _, _ = self.settle(self.invoice())
        self.assertEqual(paid['expires'], original_expiry + 7 * self.day)


if __name__ == '__main__':
    unittest.main()
