"""Create a consistent SQLite snapshot; never modify or replace original DB."""
import os, sqlite3, sys, tempfile
from pathlib import Path
ROOT=Path(__file__).resolve().parent.parent

def copy_db(source,dest):
    source=Path(source).resolve(strict=True);dest=Path(dest)
    if not source.is_file() or dest.exists() or dest.is_symlink():raise ValueError('Source must exist; destination must not exist')
    fd,name=tempfile.mkstemp(prefix='.access-',dir=dest.parent);os.close(fd)
    try:
        src=sqlite3.connect(source.as_uri()+'?mode=ro',uri=True,timeout=10)
        target=sqlite3.connect(name)
        try:
            src.backup(target)
            if target.execute('PRAGMA quick_check').fetchall()!=[('ok',)]:raise ValueError('Snapshot failed quick_check')
            target.execute('PRAGMA journal_mode=DELETE')
        finally:target.close();src.close()
        os.chmod(name,0o600)
        with open(name,'rb') as f:os.fsync(f.fileno())
        os.link(name,dest) # atomic, will not overwrite even under concurrent invocation
    finally:
        if os.path.exists(name):os.unlink(name)

if __name__=='__main__':
    if len(sys.argv)!=2:raise SystemExit('Usage: python3 bot/copy_access.py /path/to/production/telegram_grants.sqlite3')
    copy_db(sys.argv[1],ROOT/'test_access.sqlite3')
    print('Created isolated SQLite snapshot; original not changed.')
