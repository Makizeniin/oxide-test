#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
exec bash install.sh
cd /workspaces/oxide-test/REVOKED_8877_SMOOTH_AC_SOURCE && grep "HELI y=" server.log | tail -8