#!/bin/bash
# Copyright (C) 2026 PierrunoYT
# SPDX-License-Identifier: GPL-3.0-or-later
# Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.
#
# Runs a part of CI on a Windows machine of instabox.sh, which has no ready jobs for Windows as it has for the others:
# bash .github/windows/run.sh check|package|app
#
# The machine starts from a snapshot with the tools of `setup.ps1` and is deleted at the end. Needs the CLI
# `instabox` with INSTABOX_API_KEY. `app` needs Alp-Setup.exe in the current folder. `package` writes it there.

set -euo pipefail
part=$1
snapshot=alp-windows-1
box=alp-$part-${GITHUB_RUN_ID:-$$}-${GITHUB_RUN_ATTEMPT:-1}
home=/c/Users/dev
trap 'instabox rm --yes "$box" > /dev/null 2>&1 || true' EXIT

on_box() { instabox exec "$box" --timeout 120 -- "$1"; }

# It also goes if this job gets killed.
instabox create --name "$box" --snapshot "$snapshot" --delete-after 3h --auto-suspend 0 --secrets none --no-vault \
  --ready-timeout 10m > /dev/null
git -c core.autocrlf=false archive --format=tar.gz -o alp.tgz HEAD
instabox push "$box" alp.tgz "$home/alp.tgz" > /dev/null
on_box "mkdir -p /c/alp && tar -xzf ~/alp.tgz -C /c/alp"
if [ "$part" = app ]; then instabox push "$box" Alp-Setup.exe /c/alp/Alp-Setup.exe > /dev/null; fi

# Programs that SSH starts have no desktop, but Alp needs one. A task runs on that of the user.
on_box "powershell -ExecutionPolicy Bypass -File C:/alp/.github/windows/start.ps1 $part"
shown=0
for _ in $(seq 1 540); do
  sleep 10
  # A short failure of the network must not end the job.
  text=$(on_box "tail -c +$((shown + 1)) ~/job.log | head -c 200000; printf x" 2> /dev/null) || continue
  text=${text%x}
  printf '%s' "$text"
  shown=$((shown + $(printf '%s' "$text" | wc -c)))
  code=$(on_box "cat ~/job.code 2> /dev/null || true" 2> /dev/null | tr -dc 0-9) || continue
  [ -n "$code" ] && [ -z "$text" ] && break
done
if [ "${code:-}" != 0 ]; then
  if [ "$part" = app ]; then instabox pull "$box" /c/alp/target/app-test ./target/app-test > /dev/null || true; fi
  echo "::error::Windows ended with ${code:-no answer}."
  exit 1
fi
if [ "$part" = package ]; then instabox pull "$box" /c/alp/target/installer/Alp-Setup.exe Alp-Setup.exe > /dev/null; fi
