# Copyright (C) 2026 PierrunoYT
# SPDX-License-Identifier: GPL-3.0-or-later
# Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

"""The websites that the tests open, and the filter rules for them."""

from .system import *

RULES = f"""! Title: Test rules
||ads.{DOMAIN}^
||bad.{DOMAIN}^$document
||shop.{DOMAIN}^$removeparam=utm
##.plain
shop.{DOMAIN}#@#.banner
a.{DOMAIN}##+js(set, probe, true)
b.{DOMAIN}##+js(set, probe, true)
"""
# With all of these in place, Alp downloads nothing.
LISTS = ["ublock-filters", "ublock-badware", "ublock-privacy", "ublock-quick-fixes", "ublock-unbreak",
         "easylist", "easyprivacy", "urlhaus", "peter-lowe"]

# WebView2 learns only from the finished page which elements to hide, about 0.1 seconds after it has loaded.
HIDING = "await new Promise(done => setTimeout(done, 500));" if WINDOWS else ""

# The page shows its state in its title, which is also the title of the window.
PAGE = """<!doctype html><meta charset="utf-8"><title>loading</title>
<style>body {{ margin: 0 }} a, iframe, button {{ display: block; width: 100%; height: 300px; border: 0 }}</style>
<script>const first = String(window.probe);</script>
{content}<div class="plain">ad</div><div class="banner">news</div>
<script>
addEventListener("load", async () => {{
  {hiding}
  const plain = getComputedStyle(document.querySelector(".plain")).display;
  const banner = getComputedStyle(document.querySelector(".banner")).display;
  document.title = "{name} probe=" + first + " plain=" + plain + " ads=" + (window.loaded ?? 0) + " banner=" + banner;
}});
</script>"""

# Starts a quiet tone, or ends it.
TONE = """
  if (window.context) {
    context.close();
    document.title = "silent";
  } else {
    window.context = new AudioContext();
    const tone = context.createOscillator();
    const volume = context.createGain();
    volume.gain.value = 0.01;
    tone.connect(volume).connect(context.destination);
    tone.start();
    document.title = "playing";
  }
"""

# Plays a minute of a quiet tone from a file, and tells the server whenever it starts or pauses.
AUDIO = """
  const samples = 8000 * 60, buffer = new ArrayBuffer(44 + samples * 2), view = new DataView(buffer);
  const text = (at, letters) => [...letters].forEach((letter, index) => view.setUint8(at + index, letter.charCodeAt(0)));
  text(0, "RIFF"); view.setUint32(4, 36 + samples * 2, true); text(8, "WAVEfmt "); view.setUint32(16, 16, true);
  view.setUint16(20, 1, true); view.setUint16(22, 1, true); view.setUint32(24, 8000, true);
  view.setUint32(28, 16000, true); view.setUint16(32, 2, true); view.setUint16(34, 16, true);
  text(36, "data"); view.setUint32(40, samples * 2, true);
  for (let index = 0; index < samples; index++) view.setInt16(44 + index * 2, 300 * Math.sin(index / 6), true);
  const audio = document.createElement("audio");
  // Here, `URL` alone is the address of the document.
  audio.src = window.URL.createObjectURL(new Blob([buffer], { type: "audio/wav" }));
  audio.onplay = () => fetch("audio?is=playing");
  audio.onpause = () => fetch("audio?is=paused");
  document.body.append(audio);
  audio.play().catch(error => fetch("audio?is=" + error.name));
"""

# Asks for the camera and microphone, and tells what the page gets from them, or stops using them.
RECORD = """
  if (window.stream) {
    for (const track of stream.getTracks()) track.stop();
    document.title = "over";
  } else navigator.mediaDevices.getUserMedia({ audio: true, video: true }).then(stream => {
    window.stream = stream;
    const [track] = stream.getVideoTracks();
    const tell = () => { document.title = track.muted ? "paused" : "recording"; };
    track.onmute = track.onunmute = tell;
    tell();
  }, error => { document.title = error.name; });
"""

# Alp asks for calendars and models itself. It only does so without encryption on this computer, and knows by this
# address that it is there.
LOCAL = f"http://127.0.0.1:{PORT}"
MEETING = "https://meet.google.com/abc-defg-hij"
MODEL_KEY = "ferret-key"

requests = []
# What forms have sent, and questions to the language model.
sent = []
# How long the language model takes for the next answer, in seconds. Empty once it has answered.
delays = []
# What it says next in place of the usual answer.
answers = []


def png_file(width, height, rows):
    """A PNG file. Each row starts with a zero, and each pixel has three bytes."""
    parts = [(b"IHDR", struct.pack(">LLBBBBB", width, height, 8, 2, 0, 0, 0)), (b"IDAT", zlib.compress(rows, 1)),
             (b"IEND", b"")]
    return b"\x89PNG\r\n\x1a\n" + b"".join(
        struct.pack(">L", len(data)) + kind + data + struct.pack(">L", zlib.crc32(kind + data)) for kind, data in parts)


def url(host, path, **query):
    return f"http://{host}.{DOMAIN}:{PORT}/{path}" + (f"?{urlencode(query)}" if query else "")


class Server(BaseHTTPRequestHandler):
    def do_GET(self):
        host = self.headers["Host"].split(".")[0]
        address = urlparse(self.path)
        query = {name: values[0] for name, values in parse_qs(address.query).items()}
        requests.append((host, self.command, self.path, self.headers.get("Referer", ""), self.headers.get("Cookie", "")))
        name = address.path.strip("/")
        # The page before stays until this answers.
        time.sleep(float(query.get("late", 0)))
        if name == "redirect":
            self.send_response(302)
            self.send_header("Location", query["to"])
            self.end_headers()
            return
        if name == "calendar.ics":
            start = time.strftime("%Y%m%dT%H%M%SZ", time.gmtime(time.time() + 600))
            lines = ["BEGIN:VCALENDAR", "VERSION:2.0", "BEGIN:VEVENT", "UID:ferret-1", f"DTSTART:{start}",
                     "DURATION:PT1H", "SUMMARY:Feed the ferrets", f"LOCATION:{MEETING}", "END:VEVENT", "END:VCALENDAR"]
            self.answer("text/calendar", "\r\n".join(lines))
            return
        if name == "icon.png":
            row = b"\0" + bytes.fromhex(query["color"]) * 32
            self.answer("image/png", png_file(32, 32, row * 32))
            return
        if name == "file":
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Disposition", f'attachment; filename="{query["name"]}"')
            # Browsers wait for more of a small file before they start the download.
            content = b"data" * 10_000 if "slow" in query else b"data"
            half = len(content) // 2
            self.send_header("Content-Length", str(len(content)))
            self.end_headers()
            self.wfile.write(content[:half])
            time.sleep(float(query.get("slow", 0)))
            self.wfile.write(content[half:])
            return
        if "untitled" in query:
            self.answer("text/html", "<p>no title</p>")
            return
        content = ""
        if "link" in query:
            target = f' target="{query["target"]}"' if "target" in query else ""
            content += f'<a href="{query["link"].replace("&", "&amp;")}"{target}>link</a>'
        if "theme" in query:
            content += f'<meta name="theme-color" content="{query["theme"]}">'
        if "icon" in query:
            content += f'<link rel="icon" href="icon.png?color={query["icon"]}">'
        if "frame" in query:
            content += f'<iframe src="{query["frame"].replace("&", "&amp;")}"></iframe>'
        if "form" in query:
            target = f' target="{query["target"]}"' if "target" in query else ""
            content += (f'<form method="post" action="{query["form"].replace("&", "&amp;")}"{target}>'
                        '<input type="hidden" name="field" value="kept"><button>send</button></form>')
        if "popup" in query:
            # Tells what the popup says, and answers it.
            content += (f"<button onclick='window.open({json.dumps(query['popup'])})'>open</button>"
                        '<script>addEventListener("message", ({data, source}) => '
                        '{ fetch("heard?" + data); source.postMessage("answer", "*"); });</script>')
        if "talk" in query:
            content += ('<script>addEventListener("message", ({data}) => fetch("heard?" + data));'
                        f'opener?.postMessage("{name}", "*");</script>')
        if "fullscreen" in query:
            content += '<button onclick="document.documentElement.requestFullscreen()">fullscreen</button>'
        if "tick" in query:
            content += '<script>setInterval(() => fetch("tick?" + performance.now()), 100);</script>'
        if "cached" in query:
            content += '<script src="cached.js"></script>'
        if "forge" in query:
            # Answers in place of what lets the user choose a part of the page.
            content += ('<script>setInterval(() => { for (const name of Object.getOwnPropertyNames(window)) '
                        'if (/^alp[0-9a-f]+$/.test(name)) window[name].result = { selector: "body" }; }, 5);</script>')
        if "wait" in query:
            # Keeps the page loading while it is there already.
            content += f'<img src="picture?late={query["wait"]}">'
        if "quote" in query:
            # A click selects the second place with this text. The page tells where it has scrolled to.
            text = "<p>The red <b>ferret</b> eats a-b, c &amp; d.</p>"
            content += (f"<button onclick='getSelection().selectAllChildren(document.getElementById(\"quote\"))'>select</button>{text}"
                        f'<div style="height: 3000px"></div><p>Another one:</p><div id="quote">{text}</div>'
                        '<div style="height: 3000px"></div><script>addEventListener("load", () => '
                        'setTimeout(() => fetch("scrolled?y=" + Math.round(scrollY)), 1500));</script>')
        if "draft" in query:
            # As if the user had typed something, or a field where the test types. Some sites change its original text.
            content += {
                "hidden": '<div hidden><p contenteditable>ferret</p></div>',
                "search": '<input type="search" style="display: block; width: 100%; height: 300px" '
                          'oninput="defaultValue = value; document.title = value">',
                "emptied": '<textarea id="draft">ferret</textarea><script>draft.value = "";</script>',
                "chosen": '<select id="draft"><option>A</option><option selected>B</option></select>'
                          '<script>draft.selectedIndex = 0;</script>',
            }.get(query["draft"], '<textarea id="draft"></textarea><script>draft.value = "ferret";</script>')
        if "keep" in query:
            # Tells what the site has kept from the visit before, and by which page.
            content += (f'<script>fetch("stored?by={name}&had=" + localStorage.kept);'
                        f'localStorage.kept = "{name}";</script>')
        if "close" in query:
            content += f'<script>setTimeout(() => window.close(), {query["close"]});</script>'
        if "size" in query:
            # A page gets narrower when its content gets larger. Requests can overtake each other, so it tells when.
            content += (f'<script>const tell = () => fetch("width?of={name}&is=" + innerWidth'
                        ' + "&at=" + (performance.timeOrigin + performance.now()));'
                        # The size may change at any time, also before the page is complete.
                        'addEventListener("resize", tell); addEventListener("load", tell); tell();</script>')
        if "blur" in query:
            # Tells when the page has lost the keyboard.
            content += f'<script>addEventListener("blur", () => fetch("blurred?of={name}"));</script>'
        if "tone" in query:
            content += f"<button onclick='{TONE}'>play</button>"
        if "record" in query:
            content += f"<button onclick='{RECORD}'>record</button>"
        if "audio" in query:
            content += f"<button onclick='{AUDIO}'>play</button>"
        if "more" in query:
            # Asks for ads again and again. They tell for which page they are.
            content += (f'<script>setInterval(() => document.head.append(Object.assign(document.createElement("script"),'
                        f' {{ src: "{url("ads", "more.js", by=name)}&at=" + performance.now() }})), 300);</script>')
        for number in range(int(query.get("ads", 0))):
            content += f'<script src="{url("ads", f"{number}.js")}"></script>'
        kind = "text/html"
        body = PAGE.format(name=name, content=content, hiding=HIDING)
        if name.endswith(".js"):
            kind, body = "text/javascript", "window.loaded = (window.loaded ?? 0) + 1;"
        body = body.encode()
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        if name == "cached.js":
            self.send_header("Cache-Control", "max-age=3600")
        if "keep" in query:
            self.send_header("Set-Cookie", f"kept={name}; Max-Age=86400")
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        sent.append(self.rfile.read(int(self.headers.get("Content-Length", 0))))
        if self.path == "/v1/chat/completions":
            if delays:
                time.sleep(delays[0])
                delays.clear()
            if self.headers.get("Authorization") == f"Bearer {MODEL_KEY}":
                content = answers.pop(0) if answers else "\"Red ferret\"\nIt is short."
                answer = {"choices": [{"message": {"role": "assistant", "content": content}}]}
            else:
                answer = {"error": {"message": "wrong key"}}
            self.answer("application/json", json.dumps(answer))
            return
        self.do_GET()

    def answer(self, kind, text):
        body = text if isinstance(text, bytes) else text.encode()
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


def seen(host, text=""):
    return [request for request in requests if request[0] == host and text in request[2]]
