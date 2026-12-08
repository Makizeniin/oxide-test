#!/usr/bin/env python3
"""Local pre-login transport regression. No real accounts, network auth or saves."""
import os, pathlib, re, shutil, socket, struct, subprocess, tempfile, time, json
ROOT=pathlib.Path(__file__).resolve().parent.parent
BIN=ROOT/'target/release/game_server_test'
def mid(name):
    h=2166136261
    for c in name: h=((h^(ord(c)&255))*16777619)&0xffffffff
    return (h^(h>>16))&65535
def exact(s,n):
    b=bytearray()
    while len(b)<n:
        c=s.recv(n-len(b))
        if not c: raise EOFError('socket closed early')
        b.extend(c)
    return bytes(b)
def ping(s,t):
    raw=struct.pack('<Hdd',mid('Mirror.NetworkPingMessage'),t,t+.25)
    batch=struct.pack('<dB',t,len(raw))+raw
    s.sendall(struct.pack('>I',len(batch))+batch)
def pong(s,t):
    n=struct.unpack('>I',exact(s,4))[0]
    data=exact(s,n)
    assert len(data)==35 and data[8]==26
    assert struct.unpack_from('<H',data,9)[0]==mid('Mirror.NetworkPongMessage')
    assert struct.unpack_from('<d',data,11)[0]==t
with tempfile.TemporaryDirectory(prefix='revoked-local-test-') as d:
    base=pathlib.Path(d)
    (base/'00_SHARED_STATIC').symlink_to(ROOT/'00_SHARED_STATIC',target_is_directory=True)
    shutil.copytree(ROOT/'01_SURVIVAL_1X_7778',base/'01_SURVIVAL_1X_7778')
    db=base/'test.sqlite3';db.touch()
    env={k:v for k,v in os.environ.items() if not k.startswith(('REVOKED_','PLAYFAB_'))}
    env.update(PLAYFAB_TITLE_ID='A',PLAYFAB_SECRET_KEY='local-test-placeholder-not-a-key',REVOKED_TEST_ACCOUNTS='ABC123',REVOKED_TEST_PASS_DB=str(db),REVOKED_TEST_PORT='0',REVOKED_TEST_BIND='127.0.0.1',REVOKED_TEST_EXTERNAL='0',REVOKED_LIVE_CONFIG='0',REVOKED_ANIMAL_MOTION='0')
    clients=[]
    with (base/'runtime.log').open('wb') as log:
        child=subprocess.Popen([str(BIN),str(base)],env=env,stdout=log,stderr=log)
        try:
            deadline=time.monotonic()+15
            while time.monotonic()<deadline:
                logtext=(base/'runtime.log').read_text(errors='replace')
                m=re.search(r'Isolated Rust game test on 127\.0\.0\.1:(\d+);',logtext)
                if m:break
                if child.poll() is not None:raise RuntimeError(logtext)
                time.sleep(.05)
            else:raise RuntimeError('runtime startup timeout')
            addr=('127.0.0.1',int(m.group(1)))
            clients=[socket.create_connection(addr,timeout=5) for _ in range(80)]
            def status():
                with socket.socket(socket.AF_UNIX,socket.SOCK_STREAM) as c:
                    c.settimeout(3);c.connect(str(base/'control.sock'));c.sendall(b'status\n');result=json.loads(c.makefile('rb').readline())
                    assert result['ok'] and result['backpacks']==0, result
                    return result
            assert status()['capacity']==80
            start=time.monotonic()
            for i in range(20):
                for s in clients:ping(s,float(i))
                for s in clients:pong(s,float(i))
                assert status()["online"]==0
            print(f'PASS: 80 simultaneous TCP connections, 1600 verified ping/pong responses in {time.monotonic()-start:.3f}s')
            print('PASS: 21 control requests processed through world owner during socket load')
            # Force a transient read timeout between parts of a valid frame.
            t=777.;raw=struct.pack('<Hdd',mid('Mirror.NetworkPingMessage'),t,t+.25)
            batch=struct.pack('<dB',t,len(raw))+raw;frame=struct.pack('>I',len(batch))+batch
            clients[0].sendall(frame[:2]);time.sleep(2.3);clients[0].sendall(frame[2:]);pong(clients[0],t)
            print('PASS: fragmented frame survives a transient read timeout without losing bytes')
            # Maintain 80 independent heartbeats past the observed 25-second window.
            deadline=time.monotonic()+30
            count=0
            while time.monotonic()<deadline:
                t=1000.+count
                for sock in clients:ping(sock,t)
                for sock in clients:pong(sock,t)
                count+=1;time.sleep(1)
            print(f'PASS: 80 local pre-login connections stayed connected for 30 additional seconds, {80*count} pong responses')
            bad=clients.pop();bad.sendall(b'\xff'*4);assert bad.recv(1)==b'';bad.close()
            for s in clients:ping(s,99.)
            for s in clients:pong(s,99.)
            print('PASS: invalid frame closes only offending local connection; all 79 others still answer')
        finally:
            for s in clients:s.close()
            child.terminate()
            try:code=child.wait(timeout=10)
            except subprocess.TimeoutExpired:child.kill();child.wait();raise
            assert code==0, (base/'runtime.log').read_text(errors='replace')
            print('PASS: clean runtime shutdown')
