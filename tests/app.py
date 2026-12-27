# Copyright (C) 2026 PierrunoYT
# SPDX-License-Identifier: GPL-3.0-or-later
# Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

"""Uses Alp like a person, with real clicks and key presses.

    python3 tests/app.py target/release/alp [name of a test or of a file in `app_tests` ...]

The tests are in `app_tests`. Some need what the ones before in their file have left, so their order counts. Files
can run at the same time, each with its own screen and, on the same computer, its own `ALP_TEST_PORT`.

Pages come from a server in this program, and so do the filter rules. macOS needs `cliclick`, and
`/etc/hosts` must send the hosts `a.test`, `b.test`, `ads.test`, `bad.test` and `shop.test` to 127.0.0.1.
Linux needs `xdotool`, and `import` from ImageMagick for screenshots. Without a desktop, start this with
`dbus-run-session --`, or Alp waits about 30 seconds at every start. Windows needs nothing else, but the
program is `alp.exe`, and one test saves a file in your downloads and deletes it. Leave the mouse and the
keyboard alone meanwhile. Failed tests leave a screenshot in `target/app-test`.
"""

import sys

if len(sys.argv) < 2:
    sys.exit(__doc__)
# Nobody needs the compiled tests in the source code.
sys.dont_write_bytecode = True

from app_tests import ads, helpers, profile, sidebar, tabs, windows
from app_tests.driver import *


def main():
    tests_of = lambda part: {name[5:]: test for name, test in vars(part).items() if name.startswith("test_")}
    parts = {part.__name__.split(".")[-1]: tests_of(part) for part in (ads, tabs, profile, sidebar, helpers, windows)}
    tests = {name: test for part in parts.values() for name, test in part.items()}
    names = [name for wanted in sys.argv[2:] for name in parts.get(wanted, [wanted])]
    failed = []
    server = ThreadingHTTPServer(("127.0.0.1", PORT), Server)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        app.start_anew()
        for name in names or tests:
            requests.clear()
            start = time.monotonic()
            try:
                tests[name]()
                print(f"ok      {name} ({time.monotonic() - start:.0f} s)", flush=True)
            # Values that no system should give must not end all other tests.
            except (AssertionError, ValueError) as error:
                failed.append(name)
                print(f"FAILED  {name}: {error}", flush=True)
                app.screenshot(name)
                app.start_anew()
    finally:
        app.stop()
        app.end_others()
        if WINDOWS:
            wait_for("the profile is still in use", app.delete_profile, 30)
        shutil.rmtree(app.home, ignore_errors=True)
    print(f"{len(names or tests) - len(failed)} passed, {len(failed)} failed")
    sys.exit(bool(failed))


if __name__ == "__main__":
    main()
