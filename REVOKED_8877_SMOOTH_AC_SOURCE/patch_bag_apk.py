#!/usr/bin/env python3
# BAG_KINEMATIC: Backpack prefab Rigidbody -> m_IsKinematic = 1
# Usage: python3 patch_bag_apk.py in.apk out_unsigned.apk
# Unity 2021.3.28f1, sharedassets0.assets, Rigidbody pathID 7212, byte 25.
import sys, struct, zipfile, io

ENTRY = 'assets/bin/Data/data.unity3d'
BLK = 387                 # block that holds the Rigidbody
BLK_OFF = 86088           # Rigidbody start inside that block's uncompressed data
RB_OLD = bytes.fromhex('00000000' '3f0e000000000000' '0000803f' '00000000' '00000000'
                       '01000000' '00000000' '02000000')
KIN = 25                  # m_UseGravity=24, m_IsKinematic=25


def lz4(src, usize):
    dst = bytearray(); i = 0; n = len(src)
    while i < n:
        t = src[i]; i += 1; l = t >> 4
        if l == 15:
            while True:
                b = src[i]; i += 1; l += b
                if b != 255: break
        dst += src[i:i + l]; i += l
        if i >= n: break
        off = src[i] | (src[i + 1] << 8); i += 2; m = t & 15
        if m == 15:
            while True:
                b = src[i]; i += 1; m += b
                if b != 255: break
        m += 4; st = len(dst) - off
        if off >= m: dst += dst[st:st + m]
        else:
            for k in range(m): dst.append(dst[st + k])
    assert len(dst) == usize, 'lz4 size mismatch'
    return bytes(dst)


def cstr(d, o):
    e = d.index(b'\0', o); return d[o:e], e + 1


def parse_bundle(d):
    assert d[:8] == b'UnityFS\0', 'not UnityFS'
    o = 8; ver = struct.unpack('>I', d[o:o + 4])[0]; o += 4
    pv, o = cstr(d, o); uv, o = cstr(d, o)
    size, cbi, ubi, flags = struct.unpack('>QIII', d[o:o + 20]); o += 20
    hdr_end = (o + 15) & ~15 if ver >= 7 else o
    assert flags & 0x80, 'blockinfo not at end (unexpected layout)'
    bo = len(d) - cbi
    raw = d[bo:bo + cbi]
    comp = flags & 0x3f
    assert comp in (0, 2, 3)
    bi = raw if comp == 0 else lz4(raw, ubi)
    p = 16; bc = struct.unpack('>i', bi[p:p + 4])[0]; p += 4
    blocks = []
    for _ in range(bc):
        blocks.append(list(struct.unpack('>IIH', bi[p:p + 10]))); p += 10
    rest = bi[p:]              # node table, kept byte-for-byte
    return dict(ver=ver, pv=pv, uv=uv, flags=flags, hdr_end=hdr_end, bhash=bi[:16],
                blocks=blocks, rest=rest, bo=bo)


def block_pos(b):
    c0 = b['hdr_end']
    for i in range(BLK): c0 += b['blocks'][i][1]
    return c0


def patch_bundle(d):
    b = parse_bundle(d)
    u, c, f = b['blocks'][BLK]
    c0 = block_pos(b)
    chunk = d[c0:c0 + c]
    data = bytearray(chunk if (f & 0x3f) == 0 else lz4(chunk, u))
    cur = bytes(data[BLK_OFF:BLK_OFF + 36])
    if cur[KIN] == 1 and cur[:KIN] + b'\0' + cur[KIN + 1:] == RB_OLD:
        return None   # already patched
    assert cur == RB_OLD, 'Rigidbody bytes do not match - wrong APK/version, aborting'
    data[BLK_OFF + KIN] = 1
    nb = dict(b); nb['blocks'] = [x[:] for x in b['blocks']]
    nb['blocks'][BLK] = [u, u, f & ~0x3f]
    bi = bytearray(b['bhash']) + struct.pack('>i', len(nb['blocks']))
    for uu, cc, ff in nb['blocks']: bi += struct.pack('>IIH', uu, cc, ff)
    bi += b['rest']
    hdr = (b'UnityFS\0' + struct.pack('>I', b['ver']) + b['pv'] + b'\0' + b['uv'] + b'\0')
    body_old = d[b['hdr_end']:b['bo']]
    new_body = body_old[:c0 - b['hdr_end']] + bytes(data) + body_old[c0 - b['hdr_end'] + c:]
    flags = (b['flags'] & ~0x3f)            # block info stored uncompressed
    total = b['hdr_end'] + len(new_body) + len(bi)
    h = hdr + struct.pack('>QIII', total, len(bi), len(bi), flags)
    h += b'\0' * (b['hdr_end'] - len(h))
    return h + new_body + bytes(bi)


def read_kin(d):
    b = parse_bundle(d); u, c, f = b['blocks'][BLK]; c0 = block_pos(b)
    chunk = d[c0:c0 + c]
    data = chunk if (f & 0x3f) == 0 else lz4(chunk, u)
    return data[BLK_OFF + KIN]


def main(src, dst):
    zin = zipfile.ZipFile(src)
    d = zin.read(ENTRY)
    new = patch_bundle(d)
    if new is None:
        print('already patched, nothing to do'); sys.exit(0)
    assert read_kin(new) == 1
    print('bundle patched: %d -> %d bytes' % (len(d), len(new)))
    out = zipfile.ZipFile(dst, 'w')
    for zi in zin.infolist():
        n = zi.filename
        if n.startswith('META-INF/') and n.upper().endswith(('.MF', '.SF', '.RSA', '.DSA', '.EC')):
            continue
        data = new if n == ENTRY else zin.read(n)
        ni = zipfile.ZipInfo(n, zi.date_time)
        ni.compress_type = zi.compress_type
        ni.external_attr = zi.external_attr
        ni.create_system = zi.create_system
        ni.extra = b''
        if ni.compress_type == zipfile.ZIP_STORED:      # 4-byte align like zipalign
            hs = 30 + len(n.encode('utf-8'))
            pad = (-(out.fp.tell() + hs)) % 4
            if pad:
                L = pad + 4                              # extra field = id(2)+len(2)+zeros
                ni.extra = struct.pack('<HH', 0xD935, L - 4) + b'\0' * (L - 4)
        out.writestr(ni, data)
    out.close()
    # verify
    z = zipfile.ZipFile(dst)
    assert z.testzip() is None
    assert read_kin(z.read(ENTRY)) == 1
    print('OK, written', dst, '(unsigned - sign it next)')


if __name__ == '__main__':
    main(sys.argv[1], sys.argv[2])
