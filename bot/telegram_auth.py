import hashlib,hmac,json,re,time
from urllib.parse import parse_qsl

class ApiError(Exception):
    def __init__(self, msg, status=400):
        super().__init__(msg)
        self.status = status

def verify_init_data(raw, token, max_age=86400, now=None):
    """Verify raw Telegram Mini App initData using official bot-token HMAC scheme."""
    if not isinstance(raw, str) or len(raw) > 8192 or not token:
        raise ApiError('Открой приложение через кнопку в Telegram.', 401)
    try:
        fields = parse_qsl(raw, keep_blank_values=True, strict_parsing=True)
        parsed = dict(fields)
        if len(fields) != len(parsed) or not parsed.get('hash') or not parsed.get('user'):
            raise ValueError('Missing or duplicate fields')
        signature = parsed.pop('hash')
        if not re.fullmatch(r'[0-9a-fA-F]{64}', signature):
            raise ValueError('Invalid signature')
        check = '\n'.join(f'{key}={value}' for key, value in sorted(parsed.items()))
        secret = hmac.new(b'WebAppData', token.encode('utf-8'), hashlib.sha256).digest()
        actual = hmac.new(secret, check.encode('utf-8'), hashlib.sha256).hexdigest()
        if not hmac.compare_digest(actual, signature.lower()):
            raise ValueError('Signature mismatch')
        stamp = int(parsed.get('auth_date', 0))
        current = time.time() if now is None else now
        if stamp <= 0 or stamp > current + 90 or current - stamp > max_age:
            raise ValueError('Expired authorization')
        user = json.loads(parsed['user'])
        if not isinstance(user, dict) or not isinstance(user.get('id'), int) or user['id'] < 1:
            raise ValueError('Invalid user')
        return {'id': str(user['id']), 'first_name': str(user.get('first_name',''))[:80],
                'username': str(user.get('username',''))[:80]}
    except (ValueError, TypeError, KeyError, json.JSONDecodeError):
        raise ApiError('Авторизация Telegram недействительна. Перезапусти Mini App.', 401) from None
