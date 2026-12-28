# Alp: notes for coding agents

Alp is a web browser for Windows, macOS and Linux. The window, tabs and controls are Rust (`tao` and
`wry`); pages are displayed by Microsoft Edge WebView2, WKWebView or WebKitGTK 4.1. The app is called
Alp, the crate `alp-browser` and the executable `alp` (`alp.exe` on Windows).

Never rename the repository, the browser profile or the registry keys once there is a release. Installed copies look
for updates at the address of the repository and do not follow a redirect, and tabs, logins and the choice of the
default browser would get lost.

WebView2 has its own field for finding text in a page. On macOS and Linux it is in the toolbar. On macOS,
location requests are refused without asking.

## Commands

```sh
cargo run --release
cargo test
cargo clippy --all-targets
```

Clippy must be free of warnings on every system, since each one compiles its own module.
`.github/workflows/ci.yml` runs clippy and the tests on all three after each push. It also builds the
packages, installs them and starts Alp. Then `tests/app.py` uses it with real clicks and key presses. The
jobs with an `instabox` runner use paid machines of instabox.sh. If one stays queued, `instabox ci` tells why. For
Windows, `.github/windows/run.sh` starts a machine there from the snapshot that `setup.ps1` describes, and `job.ps1`
runs on it. The key for this, the secret `INSTABOX_API_KEY`, ends after 90 days. Three jobs stay on GitHub: the
signature for macOS because of its certificate, the use of the app on macOS because the Macs of instabox take no
pictures of the screen, and the package on Ubuntu 24.04 because instabox has no AppArmor.
`tests/app.py` also runs over SSH on a Mac that is rented there, but first look at its screen: a question of macOS
in front of Alp catches the clicks.

On Windows, a release build fails with "access denied" while `alp.exe` is running: ask the user to close
it, never end the process yourself.

## Source

| File | Contents |
|---|---|
|`src/main.rs`|The start of Alp, `App` with all state, and `UserEvent`|
|`src/app/`|What `App` does, by topic: commands, events, layout, tabs, spaces and more|
|`src/launch.rs`|What Alp is started with, and starting it once more for another window|
|`src/command.rs`|What the user can ask for: `Command`|
|`src/tab.rs`, `src/factory.rs`|A tab and its page, and making them|
|`src/shell.rs`|What the toolbar and the command bar get to show|
|`src/platform/`|One module per system for what `wry` does not cover: shortcuts, popups, fullscreen. Each has its parts in a folder of the same name|
|`src/address.rs`|Deciding between an address and a search|
|`src/calculator.rs`|Sums in the address bar and the command bar|
|`src/session.rs`|Keeping the open tabs for the next start|
|`src/routes.rs`|In which space links of other programs open|
|`src/searches.rs`|Searching on a site|
|`src/shortcuts.rs`|Keyboard shortcuts of the user|
|`src/anywhere.rs`|The shortcut that opens a small window from any program|
|`src/archive.rs`|Tabs that were put away, for the archive, and those of windows that crash|
|`src/boosts.rs`|What the user changed about the look of websites|
|`src/bookmarks.rs`|Bookmarks|
|`src/history.rs`|Visited pages, and suggestions for the address bar|
|`src/icons.rs`|The icons of websites|
|`src/links.rs`|Links as Markdown|
|`src/trackers.rs`|Copying addresses without what only tracks|
|`src/quote.rs`, `src/quote.js`, `src/selection.js`|Links to the selected text of a page|
|`src/placement.rs`|Keeping the size and place of the window|
|`src/settings.rs`|Settings, except for those of the ad blocker|
|`src/version.rs`, `src/update.rs`|Looking for a new version, and installing it|
|`src/tint.rs`|The colors of a toolbar that looks like the website|
|`src/zoom.rs`|Keeping the size of each site|
|`src/downloads.rs`|The list of downloads|
|`src/handover.rs`|Handing addresses to the main window|
|`src/profile.rs`|What the files in the browser profile share|
|`src/reopen.rs`|What to open again after WebView2 crashed|
|`src/split.rs`|How pages share the window|
|`src/selection.rs`|Which tabs the user has selected together|
|`src/text.rs`|Text that others have written|
|`src/undo.rs`|Undoing the closing and moving of tabs|
|`src/media.rs`, `src/media.js`|Controls for tabs that play something|
|`src/recording.rs`|The sign for the camera and microphone, on macOS and Linux|
|`src/capture.rs`, `src/capture.js`|Pictures of pages|
|`src/sleep.js`, `src/used.js`|What speaks against letting a page sleep, for `src/app/sleep.rs`|
|`src/live.rs`|Folders with the pull requests of somebody on GitHub|
|`src/cards.rs`|Cards about the tab that the mouse rests on. `src/shell/cards.js` asks for them, and the webview of the command bar shows them|
|`src/calendar.rs`, `src/calendar.html`, `src/calendar.js`|The next event in the sidebar. `node tests/calendar.js` tests the last one|
|`src/extensions.rs`, `src/extensions.html`|Browser extensions on Windows|
|`src/import.rs`, `src/sqlite.rs`|Taking over what is in other browsers|
|`src/sync.rs`, `src/devices.rs`|Sharing with other devices: which change wins and encryption, and what they share|
|`src/share.rs`|Spaces, folders and split views as a text for others|
|`src/ai.rs`, `src/ai.html`|Questions to a language model|
|`src/library.rs`|The lists of captures and of all tabs|
|`src/naming.rs`|Better names for downloads from the language model|
|`src/notes.rs`, `src/notes.html`|Notes. The page is a part of `shell.html`|
|`src/summaries.rs`|What is behind a link, from the language model|
|`src/start.rs`|Building the start page|
|`src/welcome.rs`, `src/welcome.html`|Setting Alp up at its first start. The page is a part of `shell.html`|
|`src/shell.html`, `src/shell/`|Tab strip or sidebar, toolbar and lists. `shell.rs` puts the parts together|
|`src/command_bar.html`|Command bar, in a webview of its own|
|`src/start.html`|Start page, loaded as a `data:` address|
|`src/blocker.rs`, `src/directives.rs`|Ad blocker: settings and filter lists|
|`src/engine.rs`, `src/page.js`, `src/policy.js`, `src/watcher.js`, `src/picker.js`|What the ad blocker runs inside pages|
|`assets/ublock/`|Scripts of uBlock Origin, converted for the `adblock` crate|
| `build.rs` | Renders `assets/logo.svg` to the icon of each system |
|`tests/app.py`, `tests/app_tests/`|Uses the running app. New tests go into the file for their topic|
|`installer/`| Windows installer, macOS disk image and Debian package |

The toolbar is its own webview. It sends a `Command` as JSON to Rust, and Rust answers by calling
`window.render(state)`. Rust owns all state. Bookmarks, history and suggestions belong to the toolbar too, so
that websites cannot reach them. It is in front of the pages and becomes higher to show them.

## Rules that are easy to break

- **Never give page webviews an IPC handler.** Only the toolbar and the command bar may send commands, which are
  Alp's own pages and never load another one. Anything a website
  can call could control the browser. The ad blocker asks pages instead, as `next_names` and `update_picker`
  do, and treats the answers as untrusted.
- **Run what Alp asks a page with `platform::run_script`.** The page cannot see or change it there. Only pass
  `as_click` for what needs a click, as the page could otherwise open popups without one.
- **Never create or drop a webview inside a WebView2 callback.** It can deadlock. Send a `UserEvent`
  and do the work in the event loop.
- **Never act on what a language model answers**, other than showing it as text, or naming and sorting tabs when the
  user asks for that or has turned it on for pinned ones. If the user has turned that on, it can also give a file that
  Alp has just downloaded another name. `naming.rs` makes sure that this is only a name, in the same folder, with the
  same ending, and that the user can undo it. Pages can contain instructions for it.
- **Never install an update without a click of the user, or one that is not verified.** `update.rs` compares the SHA-256
  that GitHub names, and on macOS, `update_macos.rs` only takes apps signed by the same team as the running one. The names
  of the packages in a release must stay as they are, as installed copies look for them.
- **Always complete the deferral of a new-window request**, also on errors. The opening page is blocked
  until then.
- **Open popups with `SetNewWindow`**, not by loading their URL in a new tab. Sign-in popups need
  `window.opener`.
- **Keep `BROWSER_ARGS`.** The defaults in `wry` turn SmartScreen off.
- **Keep the toolbar and the command bar in `OWN_PROFILE`.** Extensions run in the profiles of the pages, and one
  could otherwise control the browser.
- **Create every tab with the toolbar's WebView2 environment**, so that all tabs share cookies. Only spaces with
  their own logins have others: a profile on Windows, a data store on macOS, and a `WebContext` on Linux. Popups must
  have those of their opener.
- **Never use the number of a space again.** The logins of a deleted one may still be on the disk, and are found by
  that number. Only undoing how a space became a folder brings the same space back, with its logins. These therefore
  stay until the next start.
- **Nothing about a private window may reach the disk**, unless the user keeps it on purpose, such as a
  bookmark. It is a process of its own, started with `--private`. Whatever saves something must check
  `App::private`. If its tabs cannot be private, it must not open. Do not use `with_incognito` on macOS and
  Linux: it gives each tab its own cookies.
- **Each window is a process of its own, and all share the browser profile.** Only the one that holds the lock of
  `SessionFile` keeps its tabs, spaces and extensions. Lock a file with `profile::lock` before reading what is about to
  be changed. `reload_settings` takes over what another window has changed.
- **Close a tab that moves to another window only when that has opened it.** `update_moving` waits for this.
- **On macOS, any window of Alp can get the links of other programs**, also a private one. `open_links` passes them on.
- **Drop `App` before the process exits**, so that WebView2 can save cookies, and private data on Linux goes.
- **Never load `javascript:` addresses typed by the user.** They are searched instead.
- **The scripts of the ad blocker must be in place before a page loads.** WebView2 adds them asynchronously,
  which is too late for the first page of a tab, so `TabBlocker::prepare` waits for them. Do not hold back
  page requests with a deferral of `WebResourceRequested` instead: the tab then hangs.
- **On Windows, only DevTools can stop the first request of a popup.** `WebResourceRequested` misses it if the popup
  has no opener, as after Ctrl+click, and `NavigationStarting` comes too late. `TabBlocker::prepare_popup` therefore
  uses `Fetch`. It must answer every request that pauses, or the tab hangs.
- **WebKit accepts at most 150,000 rules at once**, fewer than the lists have. `convert` splits them, and
  repeats the exceptions, which only work within a part. The names in its store contain the version of the
  rules, as all running copies share it. Do not compile new ones before the last have finished:
  `Blocker::installing` tells.
- **On macOS, a popup needs its own `WKUserContentController`.** It would otherwise share the rules and
  scripts of the page that opens it. On Linux, it always shares them, so `Content` keeps track of the pages. If the
  user allows ads on only one of them, both get the `shared` rules, which leave out the allowed sites.
- **On macOS and Linux, load addresses with `TabFactory::load`.** Right after the start, WebKit has not loaded the
  rules yet, so the first pages wait for `FilterChanged`, but no longer than `MAX_HOLD`.
- **On macOS, unhandled keys must skip tao's view.** `FocusObserver` in `macos/observers.rs` arranges this. Without
  it, Home and End type control characters.
- **On Linux, turn the sandbox on before the first page loads.** WebKitGTK leaves it off by default and
  aborts when it is changed later. Never fall back to running without it.
- **On Linux, a closed page is reported by `destroy`, not `close`.** `wry` destroys the page first.
- **On Windows, answer every `SaveFileSecurityCheckStarting`.** Alp hides the window of WebView2 where the user
  could keep a program. Without an answer, the download never ends, and its file goes when Alp closes.
- **On Windows, keep the check of each request fast.** Every request of a page waits for it, on the thread
  that also draws the window. WebKit gets the whole list of ads instead and checks by itself.
- `SHELL_HEIGHT` in `main.rs` must equal the heights of `#strip` and `#bar` in `shell/style.css` together, and
  `BOOKMARKS_BAR_HEIGHT` that of `#favorites`. `--toolbar` there has the same sums.

## Testing the app

Unit tests do not cover the window. After changing tabs, popups, shortcuts, focus or fullscreen, run
the app and try the change. `tests/app.py` covers the ad blocker, the history around it, moving and muting tabs,
switching to them from the address bar, choosing the search engine, private windows, the sidebar with its spaces, the
command bar, split view, previews, the archive, small windows, boosts, the calendar, notes and the language model. Its
first lines say what
it needs. It clicks at fixed places, so update it when the toolbar changes. It moves the mouse and types, so do
not run it on Windows while the user works on the same PC.

- Do not touch the user's profile: set `LOCALAPPDATA` on Windows or `XDG_DATA_HOME` on Linux to a
  temporary folder. On macOS, `cargo run` has its own profile, separate from the installed app.
- On Windows, set `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333` to
  inspect the toolbar and the pages through the DevTools protocol.
- Shortcuts need real key presses. Check that Alp is the foreground window before sending any.
- Close every instance you started. One left running keeps the profile open and makes restart tests
  meaningless.

## Commits

Commit every new feature or change separately, then push it.

- One feature, fix or change per commit, together with its tests, `CHANGELOG.md` entry and
  documentation.
- Before committing code, `cargo test` and `cargo clippy --all-targets` must pass.
- Write a short subject that says what the commit does, such as `Add bookmarks` or
  `Fix focus after closing a tab`.
- Commit only your own changes. Leave other uncommitted work alone.
- Push after each commit. If the push is rejected, pull and resolve the conflict. Never force-push.
- Never commit secrets, browser profiles or anything in `target/`.

## Releases

**Alp is released as an installer, a disk image and a Debian package, not as a zip.** Do not add a zip
or portable build. All of them must include `LICENSE`, `LICENSE-EXCEPTION.md` and
`THIRD-PARTY-LICENSES.txt`.

`.github/workflows/release.yml` publishes a release when a version tag is pushed. It takes the packages that CI
has built and tested on `main` for that commit. Only release when the user asks for it:

1. Set the version in `Cargo.toml` and `Cargo.lock`, and the date in `CHANGELOG.md`. Commit and push.
2. Wait until CI has passed for that commit.
3. Tag it and push the tag: `git tag v0.1.0`, then `git push origin v0.1.0`.

Never move or reuse the tag of a published release. Publish a new version instead.

On Windows, `powershell -ExecutionPolicy Bypass -File installer/build.ps1` builds the installer. It needs
Inno Setup 6.3 or later. The result is `target/installer/Alp-Setup.exe`.

- Never change `AppId` in `installer/alp.iss`. Updates would install a second copy.
- It installs for the current user to `%LOCALAPPDATA%\Programs\Alp`. `%LOCALAPPDATA%\Alp` is the
  browser profile: never install to it, and never delete it when uninstalling.
- Keep `+crt-static` in `.cargo/config.toml`. Without it, Alp does not start on PCs that lack the
  Visual C++ Redistributable.
- After changing the installer, test installing, updating while Alp is running, and uninstalling.

On macOS, `installer/macos/build.sh` builds `target/installer/Alp.dmg`.

- Never change `CFBundleIdentifier` in `Info.plist`. WebKit names the browser profile after it.
- `build.sh` signs without a certificate. For pushes to `main`, CI runs `installer/macos/sign.sh`, which signs the app
  with a Developer ID and lets Apple notarize it. The secrets for that are in the environment `signing` on GitHub, which
  only `main` can use. Never use them on machines of others, such as those of instabox.
- The certificate ends on 27 January 2028, and Apple's agreements sometimes have to be accepted anew.

On Linux, `installer/linux/build.sh` builds `target/installer/alp.deb`. Build it on the oldest release
it should run on.

Publish the matching source code with every release, as the GPL requires.

## Licensing

- Alp is GPL-3.0-or-later with an additional permission for WebView2. The copyright holder is
  PierrunoYT.
- Start every new source file with the same three-line notice as the existing ones.
- Only add dependencies whose license is compatible with GPL-3.0.
- Update `THIRD-PARTY-LICENSES.txt` whenever a dependency is added, removed or updated. List what this
  prints for `x86_64-pc-windows-msvc`, `aarch64-apple-darwin` and `x86_64-unknown-linux-gnu`, with each
  component's copyright lines:

  ```sh
  cargo tree --target <target> -e normal,no-proc-macro --prefix none -f "{p} {l}"
  ```

- `assets/ublock/resources.json` comes from uBlock Origin 1.78.2. To update it, download the source code of a
  release, run `node assets/ublock/convert.mjs <folder>`, and change the version here and in
  `THIRD-PARTY-LICENSES.txt`.

## Documentation

- Record changes that users notice in `CHANGELOG.md`, in plain language.
- Update `README.md` when features, shortcuts or requirements change.
- Describe Alp as "built in Rust". Do not claim that it has a Rust browser engine.
