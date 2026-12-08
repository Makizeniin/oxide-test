"""Run as root via setup_webapp.sh. Preserve existing TLS and /pass routes."""
import os,re,shutil,subprocess,tempfile,time
from pathlib import Path
DOMAIN='revokedshop.duckdns.org'
OLD=re.compile(r'(proxy_pass\s+http://(?:127\.0\.0\.1|localhost):)8765(?=[/;\s])')
NEW=re.compile(r'proxy_pass\s+http://(?:127\.0\.0\.1|localhost):18766(?=[/;\s])')
NAME=re.compile(r'(?m)^\s*server_name\s+([^;]+);')

def atomic(path,text):
    fd,tmp=tempfile.mkstemp(prefix='.revoked-',dir=path.parent)
    try:
        with os.fdopen(fd,'w') as out:out.write(text);out.flush();os.fsync(out.fileno())
        os.chmod(tmp,0o644);os.replace(tmp,path)
    finally:
        if os.path.exists(tmp):os.unlink(tmp)

def main():
    conf=subprocess.run(['nginx','-T'],capture_output=True,text=True,check=True).stdout
    paths=[Path(x).resolve() for x in re.findall(r'^# configuration file (.*):$',conf,re.M)]
    matches=[]
    for path in dict.fromkeys(paths):
        data=path.read_text()
        if any(DOMAIN in n.split() for n in NAME.findall(data)):matches.append((path,data))
    if len(matches)>1:raise SystemExit('Домен найден в нескольких файлах: измените только location / вручную.')
    if matches:
        path,old=matches[0]
        names={n for entry in NAME.findall(old) for n in entry.split()}
        if names!={DOMAIN}:raise SystemExit(f'{path}: несколько виртуальных хостов, нужна ручная настройка location /.')
        if NEW.search(old) and not OLD.search(old):print('Nginx upstream уже 18766');return
        if len(OLD.findall(old))!=1 or NEW.search(old):raise SystemExit(f'{path}: upstream неоднозначен. Настройте location / вручную.')
        # Only rewrite a plain root location, never /pass or another endpoint.
        root_location=re.compile(r'(location\s+/\s*\{[^{}]*?)(proxy_pass\s+http://(?:127\.0\.0\.1|localhost):)8765(?=[/;\s])',re.S)
        updated,n=root_location.subn(lambda m:m.group(1)+m.group(2)+'18766',old)
        if n!=1:raise SystemExit(f'{path}: location / не распознан. Ручная настройка обязательна.')
    else:
        path=Path('/etc/nginx/conf.d/revokedshop-webapp.conf');old=None
        if path.exists():raise SystemExit(f'{path} exists but not included; check nginx manually')
        cert=Path('/etc/letsencrypt/live')/DOMAIN
        if not all((cert/n).is_file() for n in ('fullchain.pem','privkey.pem')):raise SystemExit('TLS сертификат не найден; сначала восстановите сертификат домена.')
        updated=f'''server {{
    listen 80;
    server_name {DOMAIN};
    return 301 https://$host$request_uri;
}}
server {{
    listen 443 ssl;
    server_name {DOMAIN};
    ssl_certificate {cert}/fullchain.pem;
    ssl_certificate_key {cert}/privkey.pem;
    location / {{
        proxy_pass http://127.0.0.1:18766;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    }}
}}
'''
    backup=None
    if old is not None:
        backup=path.with_name(path.name+'.revoked-backup-'+str(time.time_ns()))
        shutil.copy2(path,backup)
    atomic(path,updated)
    try:
        subprocess.run(['nginx','-t'],check=True)
        subprocess.run(['systemctl','reload','nginx'],check=True)
    except Exception:
        if backup:shutil.copy2(backup,path)
        else:path.unlink()
        subprocess.run(['nginx','-t'],check=False)
        raise
    print('Nginx configured:',path)
if __name__=='__main__':main()
