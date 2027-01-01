#!/usr/bin/env python3
"""
Local Flutter Web preview server + same-origin Hub v2 reverse proxy + QuickBox VLESS bridge.
Serves mobile-flutter/build/web on 127.0.0.1:8765 and proxies:
  - /_hub_proxy?url=...               -> direct to LAN/OpenVPN Hub (ignores system proxy)
  - /_hub_proxy?url=...&via=quickbox  -> through active local QuickBox VLESS+Reality proxy
  - /_quickbox/connect                -> starts local sing-box (or reuses Desktop QuickBox 127.0.0.1:10808)
  - /_quickbox/disconnect             -> stops local sing-box tunnel
  - /_quickbox/status                 -> returns tunnel state
"""
import atexit
import http.server
import json
import os
import shutil
import socket
import socketserver
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8765
WEB_DIR = os.path.abspath(
    sys.argv[2] if len(sys.argv) > 2 else os.path.join(os.path.dirname(__file__), "build", "web")
)

DIRECT_OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}))

_qb_lock = threading.Lock()
_qb_proc = None
_qb_cfg_path = None
_qb_port = None
_qb_engine = ""


def _port_open(host, port, timeout=0.25):
    try:
        with socket.create_connection((host, port), timeout=timeout):
            return True
    except OSError:
        return False


def _find_singbox_bin():
    candidates = [
        os.environ.get("QUICKBOX_SINGBOX_BIN", ""),
        os.path.join(os.path.dirname(__file__), "bin", "sing-box.exe"),
        os.path.join(os.path.dirname(__file__), "bin", "sing-box"),
        shutil.which("sing-box") or "",
    ]
    for path in candidates:
        if path and os.path.isfile(path):
            return path
    return None


def _stop_quickbox_locked():
    global _qb_proc, _qb_cfg_path, _qb_port, _qb_engine
    if _qb_proc is not None:
        try:
            _qb_proc.terminate()
            _qb_proc.wait(timeout=2)
        except Exception:
            try:
                _qb_proc.kill()
            except Exception:
                pass
        _qb_proc = None
    if _qb_cfg_path and os.path.exists(_qb_cfg_path):
        try:
            os.remove(_qb_cfg_path)
        except OSError:
            pass
    _qb_cfg_path = None
    _qb_port = None
    _qb_engine = ""


atexit.register(lambda: _stop_quickbox_locked())


def _start_quickbox(cfg_obj, preferred_port=17890):
    global _qb_proc, _qb_cfg_path, _qb_port, _qb_engine
    with _qb_lock:
        _stop_quickbox_locked()
        sb_bin = _find_singbox_bin()
        if sb_bin:
            fd, cfg_path = tempfile.mkstemp(prefix="qa_quickbox_", suffix=".json")
            with os.fdopen(fd, "w", encoding="utf-8") as f:
                json.dump(cfg_obj, f, indent=2)
            creationflags = 0x08000000 if os.name == "nt" else 0
            proc = subprocess.Popen(
                [sb_bin, "run", "-c", cfg_path],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                creationflags=creationflags,
            )
            _qb_proc = proc
            _qb_cfg_path = cfg_path
            for _ in range(30):
                if proc.poll() is not None:
                    break
                if _port_open("127.0.0.1", preferred_port):
                    _qb_port = preferred_port
                    _qb_engine = "local-singbox"
                    return {
                        "ok": True,
                        "port": preferred_port,
                        "engine": _qb_engine,
                        "message": f"本地 sing-box 已启动（127.0.0.1:{preferred_port}）",
                    }
                time.sleep(0.1)
            _stop_quickbox_locked()
            return {"ok": False, "error": "本地 sing-box 启动失败，请检查 VLESS 参数"}

        # Fallback: detect already-running Desktop QuickBox proxy on 127.0.0.1:10808
        if _port_open("127.0.0.1", 10808):
            _qb_port = 10808
            _qb_engine = "desktop-quickbox"
            return {
                "ok": True,
                "port": 10808,
                "engine": _qb_engine,
                "message": "已复用本机桌面 QuickBox 加密通道（127.0.0.1:10808）",
            }

        return {
            "ok": False,
            "error": "未找到 sing-box 可执行文件且桌面 QuickBox(10808)未运行；请将 sing-box 放到 mobile-flutter/bin/ 或先开启桌面 QuickBox",
        }


class PreviewHandler(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=WEB_DIR, **kwargs)

    def log_message(self, format, *args):
        pass

    def _send_json(self, code, payload):
        raw = json.dumps(payload, ensure_ascii=False).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(raw)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(raw)

    def _is_proxy_req(self):
        return self.path.startswith("/_hub_proxy?")

    def _handle_proxy(self, method):
        parsed = urllib.parse.urlparse(self.path)
        qs = urllib.parse.parse_qs(parsed.query)
        target = (qs.get("url") or [""])[0]
        via = (qs.get("via") or [""])[0]
        if not target.startswith(("http://", "https://")):
            return self._send_json(400, {"error": "invalid proxy target"})

        content_len = int(self.headers.get("Content-Length") or "0")
        body = self.rfile.read(content_len) if content_len > 0 else None

        fwd_headers = {}
        for h in ("Authorization", "Content-Type", "Range", "X-Hub-Room", "X-Hub-Filename"):
            v = self.headers.get(h)
            if v:
                fwd_headers[h] = v

        opener = DIRECT_OPENER
        if via == "quickbox":
            with _qb_lock:
                port = _qb_port
            if port is None and _port_open("127.0.0.1", 10808):
                port = 10808
            if port is None:
                return self._send_json(502, {"error": "QuickBox 加密通道未启动"})
            proxy_url = f"http://127.0.0.1:{port}"
            opener = urllib.request.build_opener(
                urllib.request.ProxyHandler({"http": proxy_url, "https": proxy_url})
            )

        req = urllib.request.Request(target, data=body, headers=fwd_headers, method=method)
        try:
            with opener.open(req, timeout=20) as resp:
                self.send_response(resp.status)
                for k, v in resp.headers.items():
                    if k.lower() in ("content-type", "content-length", "content-range", "accept-ranges"):
                        self.send_header(k, v)
                self.send_header("Cache-Control", "no-store")
                self.end_headers()
                while True:
                    chunk = resp.read(65536)
                    if not chunk:
                        break
                    self.wfile.write(chunk)
        except urllib.error.HTTPError as err:
            self.send_response(err.code)
            ct = err.headers.get("Content-Type") if err.headers else None
            if ct:
                self.send_header("Content-Type", ct)
            self.end_headers()
            try:
                self.wfile.write(err.read())
            except Exception:
                pass
        except Exception as exc:
            self._send_json(502, {"error": f"无法连接目标 Hub 服务器：{exc}"})

    def do_GET(self):
        if self._is_proxy_req():
            return self._handle_proxy("GET")
        if self.path == "/_quickbox/status":
            with _qb_lock:
                return self._send_json(
                    200,
                    {"ok": _qb_port is not None, "port": _qb_port, "engine": _qb_engine},
                )
        return super().do_GET()

    def do_POST(self):
        if self._is_proxy_req():
            return self._handle_proxy("POST")
        if self.path == "/_quickbox/connect":
            length = int(self.headers.get("Content-Length") or "0")
            raw = self.rfile.read(length) if length > 0 else b"{}"
            try:
                payload = json.loads(raw.decode("utf-8"))
            except Exception:
                return self._send_json(400, {"ok": False, "error": "invalid json"})
            res = _start_quickbox(
                payload.get("config") or {},
                int(payload.get("port") or 17890),
            )
            return self._send_json(200 if res.get("ok") else 500, res)
        if self.path == "/_quickbox/disconnect":
            with _qb_lock:
                _stop_quickbox_locked()
            return self._send_json(200, {"ok": True})
        self.send_response(405)
        self.end_headers()

    def do_PUT(self):
        if self._is_proxy_req():
            return self._handle_proxy("PUT")
        self.send_response(405)
        self.end_headers()

    def do_OPTIONS(self):
        self.send_response(204)
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Access-Control-Allow-Headers", "Authorization, Content-Type, Range")
        self.send_header("Access-Control-Allow-Methods", "GET, POST, PUT, OPTIONS")
        self.end_headers()


class ThreadingHTTPServer(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    allow_reuse_address = True


if __name__ == "__main__":
    with ThreadingHTTPServer(("127.0.0.1", PORT), PreviewHandler) as httpd:
        print(f"QuickAgent Flutter preview running at http://127.0.0.1:{PORT} (dir={WEB_DIR})", flush=True)
        httpd.serve_forever()
