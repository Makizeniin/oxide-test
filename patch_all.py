import subprocess, sys

files = subprocess.check_output(
    ["find", "rust_state/src", "-name", "*.rs"],
    text=True
).strip().split("\n")

replacements = [
    ("REVOKED RUST TEST",                "Avis Survival"),
    ("[TEST] REVOKED SURVIVAL RUST 1X",  "[GLOBAL] Avis Survival 1X"),
    ("REVOKED_TEST_NAME",                "AVIS_SERVER_NAME"),
    ("REVOKED_TEST_REPORT",              "AVIS_REPORT"),
    ("REVOKED_DEV_ACCOUNTS",             "AVIS_DEV_ACCOUNTS"),
    ("REVOKED_TEST_SOCIAL",              "AVIS_SOCIAL"),
    ("REVOKED_LIVE_CONFIG",              "AVIS_LIVE_CONFIG"),
    ("REVOKED_WILDIFE_SMOOTH",           "AVIS_WILDLIFE"),
]

changed = 0
for path in files:
    try:
        text = open(path).read()
        new = text
        for old, new_val in replacements:
            new = new.replace(old, new_val)
        if new != text:
            open(path, "w").write(new)
            print(f"patched: {path}")
            changed += 1
    except Exception as e:
        print(f"skip {path}: {e}")

print(f"\nDone. Files changed: {changed}")
