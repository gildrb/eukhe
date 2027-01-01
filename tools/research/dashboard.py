import re
import subprocess
import time
from contextlib import closing
from http.client import HTTPConnection
from urllib.parse import urlsplit

from tools.ci import package_release, ram_map


def measure(home: ram_map.Home) -> dict[str, float]:
  public = package_release.ROOT / "src/apps/dashboard/ui/public"
  web = package_release.ROOT / "src/apps/dashboard/web"
  index_bytes = (web / "index.html").read_bytes()
  files = re.findall(rb'(?:src|href)="\.?/(assets/[^"?]+)"', index_bytes)
  if not any(path.endswith(b".js") for path in files):
    raise RuntimeError("dashboard has no script bundle")
  assets = {
    name: (public / name).read_bytes()
    for name in ("fonts/inter.woff2", "icon.svg", "theme.js")
  }
  assets.update((path.decode(), (web / path.decode()).read_bytes()) for path in files)
  start = time.perf_counter()
  proc = subprocess.Popen(
    [home.eukhe, "dashboard", "--no-open", "--daemon-socket", home.socket],
    cwd=home.cwd,
    env=home.env,
    stdin=subprocess.DEVNULL,
    stdout=subprocess.PIPE,
    stderr=subprocess.PIPE,
    start_new_session=True,
  )
  home.clients.append(proc)
  if proc.stdout is None:
    raise RuntimeError("no dashboard address pipe")
  url = urlsplit(proc.stdout.readline().decode().strip())
  if url.hostname != "127.0.0.1" or not url.port:
    raise RuntimeError("dashboard did not bind to loopback")
  with closing(HTTPConnection(url.hostname, url.port, timeout=5)) as http:
    http.request("GET", "/")
    index = http.getresponse()
    html = index.read()
    if (
      index.status != 200 or html != index_bytes or b"<title>eukhe</title>" not in html
    ):
      raise RuntimeError("dashboard index not served")
    tags = {}
    for name, expected in assets.items():
      http.request("GET", f"/{name}")
      response = http.getresponse()
      body = response.read()
      if response.status != 200 or not body or body != expected:
        raise RuntimeError(f"dashboard asset mismatch: {name}")
      tags[name] = response.headers["ETag"]
    loaded = time.perf_counter()
    for name, tag in tags.items():
      http.request("GET", f"/{name}", headers={"If-None-Match": tag})
      response = http.getresponse()
      if response.status != 304 or response.read():
        raise RuntimeError(f"dashboard asset cache miss: {name}")
    refreshed = time.perf_counter()
    http.request("GET", "/nonexistent.js")
    if http.getresponse().status != 404:
      raise RuntimeError("missing dashboard asset was served")
  return {
    "dashboard_ms": (loaded - start) * 1000,
    "dashboard_refresh_ms": (refreshed - loaded) * 1000,
  }
