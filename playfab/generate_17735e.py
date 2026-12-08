import ipaddress, sys
from pathlib import Path
p=Path(__file__).resolve().parent
if len(sys.argv)!=2:raise SystemExit('python3 playfab/generate_17735e.py PUBLIC_IP')
ip=str(ipaddress.IPv4Address(sys.argv[1]));(p/'REVISION_17735E.js').write_text((p/'REVISION_17735E_TEMPLATE.js').read_text().replace('REPLACE_WITH_PUBLIC_IP',ip));print('playfab/REVISION_17735E.js')
