import json
import os
import subprocess
import threading
import time
from http.server import ThreadingHTTPServer

from tools.ci import ram_map
from tools.ci.startup_bench import Stub, chunk
from tools.research.turns import workload


def check_request(path: str, body: bytes, prompt: str) -> None:
  if path != "/v1/chat/completions":
    raise RuntimeError(f"unexpected provider endpoint: {path}")
  try:
    request = json.loads(body)
    if request["model"] != "mock-1" or request["stream"] is not True:
      raise RuntimeError("expected a streaming request for mock-1")
    for message in request["messages"]:
      if message["role"] != "user":
        continue
      content = message["content"]
      if isinstance(content, list):
        content = "".join(part["text"] for part in content if part["type"] == "text")
      if prompt in content:
        break
    else:
      raise RuntimeError("provider did not receive the full user prompt")
    tools = {
      tool["function"]["name"]: tool["function"]["parameters"]["properties"]
      for tool in request["tools"]
      if tool["type"] == "function"
    }
    if "path" not in tools.get("read", {}) or "script" not in tools.get("bash", {}):
      raise RuntimeError(
        f"expected read.path and bash.script schemas, got {list(tools)}"
      )
  except (ValueError, KeyError, TypeError) as error:
    raise RuntimeError(f"malformed provider request: {error}") from error


def measure(home: ram_map.Home) -> dict[str, float]:
  prompt = "Summarize these build results:\n" + "\n".join(
    f"package-{i:04d}: {i + 1} tests passed, 0 failures" for i in range(512)
  )
  rng = workload(home)
  parts = [f"Package {i:03d}: passed ({rng.randbytes(4).hex()}).\n" for i in range(256)]
  parts[-1] = parts[-1].rstrip()
  frames = [chunk([{"index": 0, "delta": {"role": "assistant"}}]).encode()]
  frames.extend(
    chunk([{"index": 0, "delta": {"content": text}, "finish_reason": None}]).encode()
    for text in parts
  )
  frames.append(chunk([{"index": 0, "delta": {}, "finish_reason": "stop"}]).encode())
  usage = {"prompt_tokens": 8192, "completion_tokens": 1536, "total_tokens": 9728}
  frames.extend([chunk([], usage).encode(), b"data: [DONE]\n\n"])
  length = str(sum(map(len, frames)))
  requests: list[tuple[str, bytes]] = []

  class Provider(Stub):
    def do_POST(self):
      requests.append((self.path, self.rfile.read(int(self.headers["content-length"]))))
      self.send_response(200)
      self.send_header("content-type", "text/event-stream")
      self.send_header("content-length", length)
      self.send_header("connection", "close")
      self.end_headers()
      for frame in frames:
        self.wfile.write(frame)

  with ThreadingHTTPServer(("127.0.0.1", 0), Provider) as server:
    provider = {
      "api": "openai-completions",
      "baseUrl": f"http://127.0.0.1:{server.server_port}/v1",
      "apiKey": "none",
      "models": [
        {"id": "mock-1", "name": "Mock 1", "contextWindow": 128000, "maxTokens": 4096}
      ],
    }
    with open(os.path.join(home.agent_dir, "models.json"), "w") as f:
      json.dump({"providers": {"stub": provider}}, f)
    args = [home.eukhe, "--provider", "stub", "--model", "mock-1", "-p", prompt]
    thread = threading.Thread(target=server.serve_forever, args=(0.01,), daemon=True)
    thread.start()
    try:
      start = time.perf_counter()
      result = subprocess.run(
        args,
        cwd=home.cwd,
        env=home.env,
        stdin=subprocess.DEVNULL,
        capture_output=True,
      )
      elapsed = (time.perf_counter() - start) * 1000
    finally:
      server.shutdown()
      thread.join()
  if result.returncode:
    raise RuntimeError(f"provider CLI exited {result.returncode}: {result.stderr!r}")
  if len(requests) != 1:
    raise RuntimeError(f"expected one provider request, received {len(requests)}")
  path, body = requests[0]
  check_request(path, body, prompt)
  if result.stdout != ("".join(parts) + "\n").encode():
    raise RuntimeError(f"streamed assistant output mismatch: {result.stdout[:160]!r}")
  return {"provider_ms": elapsed}
