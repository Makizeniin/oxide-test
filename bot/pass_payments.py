"""Telegram Stars checkout for Avis Survival access passes."""
import json
import logging
import os
import re
import sqlite3
import time
from datetime import datetime, timezone

from tg_link_access import TOKEN_RE, duration
from tg_store import ACCESS_PASS_KIND, MAX_PASS_STARS

LOG = logging.getLogger('revoked-control')
PASS_PAYLOAD = 'avis-pass:'
PASS_CALLBACK = 'pass:'
DURATION_LABELS = {'m': 'мин.', 'h': 'ч.', 'd': 'дн.', 'w': 'нед.', 'y': 'г.'}


def pass_button(text, action):
    return {'text': text, 'callback_data': PASS_CALLBACK + action}


def parse_pass_tiers(raw):
    if not raw or not raw.strip():
        return {}

    def unique_pairs(pairs):
        values = {}
        for key, value in pairs:
            period = key.strip().lower()
            if period in values:
                raise ValueError('В AVIS_PASS_TIERS повторяется срок')
            values[period] = value
        return values

    try:
        catalog = json.loads(raw, object_pairs_hook=unique_pairs)
    except json.JSONDecodeError:
        raise ValueError('AVIS_PASS_TIERS должен содержать JSON с тарифами') from None
    if not isinstance(catalog, dict):
        raise ValueError('AVIS_PASS_TIERS должен содержать JSON-объект «срок → Stars»')
    seconds_by_period = {}
    for period, stars in catalog.items():
        try:
            seconds = duration(period)
        except ValueError:
            seconds = None
        if seconds is None:
            raise ValueError('В AVIS_PASS_TIERS укажите конечный срок, например 7d')
        if type(stars) is not int or not 1 <= stars <= MAX_PASS_STARS:
            raise ValueError(f'Цена в AVIS_PASS_TIERS должна быть целым числом от 1 до {MAX_PASS_STARS}')
        seconds_by_period[period] = seconds
    return dict(sorted(catalog.items(), key=lambda tier: seconds_by_period[tier[0]]))


def parse_pay_support(raw):
    if not raw or not raw.strip():
        return ''
    match = re.fullmatch(r'(?:@|https://t\.me/)([A-Za-z][A-Za-z0-9_]{4,31})/?', raw.strip())
    if not match:
        raise ValueError('AVIS_PASS_SUPPORT должен указывать @имя или https://t.me/имя')
    return '@' + match[1]


def parse_apk_file_id(raw):
    raw = (raw or '').strip()
    if raw and not re.fullmatch(r'[A-Za-z0-9_-]+', raw):
        raise ValueError('В AVIS_APK_FILE_ID укажи file_id документа Telegram.')
    return raw


def private_user(message, sender):
    chat = message.get('chat') or {}
    uid = sender.get('id')
    if type(uid) is int and uid > 0 and chat.get('type') == 'private' and uid == chat.get('id') and not sender.get('is_bot'):
        return uid
    return None


def payment_fields(payment):
    payload = payment.get('invoice_payload')
    stars = payment.get('total_amount')
    if not isinstance(payload, str) or not payload.startswith(PASS_PAYLOAD):
        return None
    nonce = payload[len(PASS_PAYLOAD):]
    if not TOKEN_RE.fullmatch(nonce) or payment.get('currency') != 'XTR' or type(stars) is not int or stars <= 0:
        return None
    return nonce, stars, 'XTR'


def pass_status(profile):
    pending = profile.get('pending_seconds', 0)
    if pending > 0:
        parts = []
        for unit, label in ((86400, 'дн.'), (3600, 'ч.'), (60, 'мин.'), (1, 'сек.')):
            count, pending = divmod(pending, unit)
            if count:
                parts.append(f'{count} {label}')
        return 'Оплачено на ' + ' '.join(parts) + ' Срок начнётся после ввода кода из игры.'
    if profile.get('permanent'):
        return 'Бессрочная проходка активна.'
    if profile.get('active'):
        expires = datetime.fromtimestamp(profile['expires'], timezone.utc)
        return f'Проходка активна до {expires:%d.%m.%Y, %H:%M} UTC.'
    if profile.get('state') == 'expired':
        return 'Срок проходки истёк.'
    return 'Активной проходки нет.'


class PassPayments:
    def __init__(self, api, ctl, tiers, support, vip=None, apk_file_id=''):
        self.api = api
        self.ctl = ctl
        self.tiers = tiers
        self.support = support
        self.vip = vip
        self.apk_file_id = apk_file_id
        self.link_prompts = {}

    @classmethod
    def from_env(cls, api, ctl, vip=None):
        try:
            tiers = parse_pass_tiers(os.environ.get('AVIS_PASS_TIERS'))
        except ValueError as exc:
            LOG.warning('%s', exc)
            tiers = {}
        try:
            support = parse_pay_support(os.environ.get('AVIS_PASS_SUPPORT'))
        except ValueError as exc:
            LOG.warning('%s', exc)
            support = ''
        if tiers and not support:
            LOG.warning('Продажа проходок отключена: требуется AVIS_PASS_SUPPORT')
        try:
            apk_file_id = parse_apk_file_id(os.environ.get('AVIS_APK_FILE_ID'))
        except ValueError as exc:
            LOG.warning('%s', exc)
            apk_file_id = ''
        return cls(api, ctl, tiers, support, vip, apk_file_id)

    def send(self, uid, text, buttons=()):
        data = {'chat_id': uid, 'text': text}
        if buttons:
            data['reply_markup'] = {'inline_keyboard': buttons}
        self.api.call('sendMessage', **data)

    def home(self, uid):
        self.link_prompts.pop(uid, None)
        self.send(uid, 'Avis Survival\nКупить проходку можно здесь или командой /pass.', [
            [pass_button('Купить проходку', 'show')],
            [pass_button('Моя проходка', 'status'), pass_button('Как войти', 'help')],
        ])

    def help(self, uid):
        self.send(uid, 'Подключись к серверу Avis Survival и получи код. Вернись сюда и нажми '
                       '«Ввести код из игры». Код действует 10 минут, затем можно получить новый. '
                       'Код закрепит проходку за одним игровым аккаунтом.',
                  [[pass_button('Ввести код из игры', 'link')]])

    def status(self, uid, prefix=''):
        profile = self.ctl.profile(uid)
        buttons = []
        if self.apk_file_id and (profile['can_join'] or profile['pending_seconds']):
            buttons.append([pass_button('Скачать APK', 'download')])
        if profile.get('account'):
            prefix += f"Игровой аккаунт …{profile['account'][-4:]}\n"
        else:
            buttons.append([pass_button('Ввести код из игры', 'link')])
        if profile['can_join'] and self.vip is not None and self.vip.chat_id is not None:
            buttons.append([pass_button('VIP-группа', 'vip')])
        if not profile['permanent'] and self.tiers and self.support:
            label = 'Продлить' if profile['active'] else 'Купить проходку'
            buttons.append([pass_button(label, 'show')])
        self.send(uid, prefix + pass_status(profile), buttons)

    def send_client(self, uid):
        profile = self.ctl.profile(uid)
        if not (profile['can_join'] or profile['pending_seconds']):
            raise ValueError('APK доступен после покупки проходки.')
        if not self.apk_file_id:
            raise ValueError('Сборка появится здесь после загрузки администратором.')
        self.api.call('sendDocument', chat_id=uid, document=self.apk_file_id,
                      caption='Клиент Avis Survival. Подключись к серверу и получи код для привязки.')

    def prompt_link(self, uid):
        if self.ctl.profile(uid).get('account'):
            self.status(uid)
            return
        now = time.monotonic()
        self.link_prompts = {buyer: expires for buyer, expires in self.link_prompts.items() if expires > now}
        self.link_prompts[uid] = now + 600
        self.send(uid, 'Пришли пять символов из игры. Используй код, полученный на своём аккаунте.')

    def link(self, uid, code):
        self.ctl.execute(uid, 'link', [code])
        self.link_prompts.pop(uid, None)
        self.status(uid, 'Аккаунт привязан.\n')

    def accept_link_text(self, uid, text):
        if text.startswith('/') or self.link_prompts.get(uid, 0) <= time.monotonic():
            return False
        self.link(uid, text)
        return True

    def show(self, uid):
        profile = self.ctl.profile(uid)
        text = pass_status(profile)
        if self.tiers and self.support and not profile['permanent']:
            text += '\n\nВыберите срок проходки. Оплата в Telegram Stars.'
            buttons = []
            for period, stars in self.tiers.items():
                label = f'{period[:-1]} {DURATION_LABELS[period[-1]]} · {stars} ⭐'
                buttons.append([{'text': label, 'callback_data': f'{PASS_CALLBACK}{period}:{stars}'}])
            for start in range(0, len(buttons), 50):
                self.api.call('sendMessage', chat_id=uid, text=text,
                              reply_markup={'inline_keyboard': buttons[start:start + 50]})
            return
        if not profile['permanent']:
            text += '\n\nПокупка проходок сейчас недоступна.'
        self.api.call('sendMessage', chat_id=uid, text=text)

    def create_invoice(self, uid, period, quoted_stars=None):
        if not self.tiers or not self.support:
            raise ValueError('Покупка проходок сейчас недоступна.')
        period = period.lower()
        stars = self.tiers.get(period)
        if stars is None or (quoted_stars is not None and quoted_stars != str(stars)):
            raise ValueError('Тариф изменился или недоступен. Откройте /pass.')
        nonce = self.ctl.store.create_pass_invoice(uid, period, stars)
        label = f'{period[:-1]} {DURATION_LABELS[period[-1]]}'
        self.api.call(
            'sendInvoice', chat_id=uid, title='Проходка Avis Survival',
            description=(f'Срок {label} Разовый платёж. Для активации привяжите игровой аккаунт через /link. '
                         'Поддержка по оплате — /paysupport.'),
            payload=PASS_PAYLOAD + nonce, provider_token='', currency='XTR',
            prices=[{'label': f'Проходка · {label}', 'amount': stars}],
            start_parameter='pass',
        )

    def callback(self, uid, cb):
        self.api.call('answerCallbackQuery', callback_query_id=cb['id'])
        action = cb['data'][len(PASS_CALLBACK):]
        try:
            if action == 'show':
                self.show(uid)
                return
            if action == 'status':
                self.status(uid)
                return
            if action == 'help':
                self.help(uid)
                return
            if action == 'download':
                self.send_client(uid)
                return
            if action == 'link':
                self.prompt_link(uid)
                return
            if action == 'vip' and self.vip is not None:
                self.vip.show_invite(uid)
                return
            period, divider, quoted_stars = action.partition(':')
            if not divider:
                raise ValueError('Обновите список тарифов командой /pass.')
            self.create_invoice(uid, period, quoted_stars)
        except (ValueError, RuntimeError) as exc:
            self.api.call('sendMessage', chat_id=uid, text=str(exc)[:500])

    def support_help(self, uid):
        text = 'По вопросам оплаты обратитесь в поддержку Avis Survival'
        if self.support:
            text += f' {self.support}'
        text += '. Укажите дату и сумму платежа и приложите чек Telegram Stars.'
        self.api.call('sendMessage', chat_id=uid, text=text)

    def checkout(self, query):
        fields = payment_fields(query)
        sender = query.get('from') or {}
        uid, query_id = sender.get('id'), query.get('id')
        if not isinstance(query_id, str) or not query_id:
            return
        accepted = False
        if fields and type(uid) is int and uid > 0 and not sender.get('is_bot'):
            try:
                invoice = self.ctl.store.validate_invoice(uid, *fields)
                accepted = bool(invoice and invoice['kind'] == ACCESS_PASS_KIND)
            except (sqlite3.Error, ValueError):
                LOG.warning('Не удалось проверить счёт проходки')
        answer = {'pre_checkout_query_id': query_id, 'ok': accepted}
        if not accepted:
            answer['error_message'] = 'Счёт недействителен. Откройте /pass и запросите новый.'
        try:
            self.api.call('answerPreCheckoutQuery', **answer)
        except RuntimeError:
            LOG.warning('Telegram не принял ответ на запрос оплаты')

    def successful_payment(self, uid, receipt):
        if not isinstance(receipt, dict):
            return
        fields = payment_fields(receipt)
        charge = receipt.get('telegram_payment_charge_id')
        if not fields or not isinstance(charge, str) or not charge.strip():
            return
        nonce, stars, currency = fields
        try:
            invoice, _, created = self.ctl.store.settle_payment(uid, nonce, charge, stars, currency)
        except ValueError:
            LOG.warning('Не удалось сопоставить успешный платёж за проходку со счётом')
            self.notify(uid, 'Платёж требует проверки. Откройте /paysupport.')
            return
        if created and invoice['kind'] == ACCESS_PASS_KIND:
            buttons = [[pass_button('Ввести код из игры', 'link')]] if invoice['pending_seconds'] else [
                [pass_button('Моя проходка', 'status')]]
            if self.apk_file_id:
                buttons.insert(0, [pass_button('Скачать APK', 'download')])
            self.notify(uid, 'Оплата получена. ' + pass_status(invoice), buttons)

    def notify(self, uid, text, buttons=()):
        try:
            self.send(uid, text, buttons)
        except RuntimeError:
            LOG.warning('Telegram не доставил уведомление об оплате')
