#!/bin/bash
# Copyright (C) 2026 PierrunoYT
# SPDX-License-Identifier: GPL-3.0-or-later
# Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.
#
# Builds the Debian package, installs it, starts Alp and removes it again. CI runs this in a container of an old
# Ubuntu, as the package needs the release it was built on or a later one:
# docker run --rm --privileged -v "$PWD:/alp" -w /alp ubuntu:22.04 bash installer/linux/ci.sh

set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq build-essential ca-certificates curl dbus dpkg-dev git libdbus-1-dev libgtk-3-dev \
  libwebkit2gtk-4.1-dev pkg-config procps python3 xvfb > /dev/null
curl -fsS https://sh.rustup.rs | sh -s -- -y -q --profile minimal
. "$HOME/.cargo/env"
installer/linux/build.sh

# Alp turns on the sandbox of WebKit, which a normal user must be able to start.
useradd --create-home tester
apt-get install -y -qq ./target/installer/alp.deb > /dev/null
cat > /home/tester/try.sh <<'END'
set -euo pipefail
cd ~
# An error message also keeps Alp running, but only a working page runs this script.
mkdir page
echo "<script>fetch('loaded').then(() => location = 'test.bin')</script>" > page/index.html
echo test > page/test.bin
python3 -m http.server 8000 --bind 127.0.0.1 --directory page 2> requests.log &
sleep 3
# Without a session, Alp first waits about 30 seconds for desktop services.
xvfb-run -a dbus-run-session -- alp http://127.0.0.1:8000 &
for _ in {1..60}; do
  grep -q 'GET /loaded' requests.log && break
  sleep 1
done
cat requests.log
grep -q 'GET /loaded' requests.log
sleep 5
cmp page/test.bin ~/Downloads/test.bin
pgrep -x alp
pgrep -f '/bwrap .*WebKitWebProcess'
pkill -x alp
kill %1
END
su tester -c "bash ~/try.sh"
apt-get remove -y -qq alp > /dev/null
test ! -e /usr/bin/alp
# The files belong to root in here, but the next step outside has to read them.
chmod -R a+rX target/installer
