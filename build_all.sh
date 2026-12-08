set -e
grep -q '^    546:' build_avis.py || sed -i '/^PATCH = {/a\    546: lambda W, H: Image.open("avis_bg_winter.png").convert("RGBA").resize((W, H), Image.LANCZOS),' build_avis.py
grep -q '^    434:' build_avis.py || sed -i '/^PATCH = {/a\    434: lambda W, H: Image.open("avis_logo_434.png").convert("RGBA").resize((W, H), Image.LANCZOS),' build_avis.py
grep -nE "^    (546|434|521|507):" build_avis.py
python3 apk_avis.py
python3 fix_name3.py
python3 extract_splash.py
python3 build_avis.py
python3 - <<'EOF'
import zipfile
O=zipfile.ZipFile("REVOKED_Crystal_logo.apk")
A=zipfile.ZipFile("/tmp/avis_unsigned3.apk")
B=zipfile.ZipFile("/tmp/avis_unsigned4.apk")
skip={"res/drawable-nodpi-v4/ic_launcher.png","AndroidManifest.xml","resources.arsc","assets/bin/Data/data.unity3d"}
fix={}
for i in A.infolist():
    n=i.filename
    if n in skip or n.startswith(("res/mipmap","META-INF")): continue
    try:
        if O.getinfo(n).CRC!=i.CRC: fix[n]=O.read(n); print("вернул:",n)
    except KeyError: pass
Z=zipfile.ZipFile("/tmp/avis_unsigned5.apk","w")
for i in B.infolist():
    if i.filename.startswith("META-INF/"): continue
    Z.writestr(i, fix.get(i.filename, B.read(i.filename)), compress_type=i.compress_type)
Z.close(); print("вернул файлов:", len(fix))
EOF
zipalign -f -p 4 /tmp/avis_unsigned5.apk /tmp/avis_aligned5.apk
/usr/bin/apksigner sign --ks avis.jks --ks-key-alias avis --out avis_final8.apk /tmp/avis_aligned5.apk
/usr/bin/apksigner verify avis_final8.apk && echo SIGNED
