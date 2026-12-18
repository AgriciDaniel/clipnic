#!/usr/bin/env python3
"""Zero-dependency visual and hygiene verification gate for Design Brain UI builds.

Captures desktop (1440x900) and mobile (390x844) headless Chromium screenshots
using an isolated ephemeral profile and Chrome DevTools Protocol (CDP) over
localhost (stdlib only). Fails on uncaught JS exceptions, console.error calls,
HTTP 4xx/5xx page responses, failed subresources, empty DOM, or timeouts, and
optionally scans a source directory for em/en dashes and raw inline <svg> tags.
"""

from __future__ import annotations

import argparse
import base64
import functools
import http.server
import json
import os
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any

SOURCE_EXTS = {".html", ".htm", ".css", ".js", ".jsx", ".ts", ".tsx", ".mjs", ".cjs"}
DASH_ONLY_EXTS = {".json"}
SVG_TAG_RE = re.compile(r"<svg(?:\s|>|/)", re.I)
SVG_BLOCK_RE = re.compile(r"<svg\b([^>]*)>(.*?)</svg>", re.I | re.S)
SVG_PRIMITIVE_RE = re.compile(r"<(?:path|rect|circle|ellipse|polygon|polyline|line)\b", re.I)
SVG_VIEWBOX_RE = re.compile(r"""viewBox\s*=\s*["']\s*[+-]?[\d.]+\s+[+-]?[\d.]+\s+([+-]?[\d.]+)\s+([+-]?[\d.]+)\s*["']""", re.I)
SVG_DIM_W_RE = re.compile(r"""\bwidth\s*=\s*["']?\s*\{?\s*([\d.]+)""", re.I)
SVG_DIM_H_RE = re.compile(r"""\bheight\s*=\s*["']?\s*\{?\s*([\d.]+)""", re.I)
SVG_ROLE_IMG_RE = re.compile(r"""\brole\s*=\s*["']img["']""", re.I)
SVG_CHART_HINT_RE = re.compile(r"(?:chart|plot|graph|sparkline|recharts|visx|axis|data-point|data-value|data-series|trend|metric)", re.I)
SVG_WORDMARK_HINT_RE = re.compile(r"(?:logo|wordmark|brandmark|brand-mark)", re.I)
COMMENT_BLOCK_RE = re.compile(r"/\*.*?\*/|<!--.*?-->", re.S)
COMMENT_LINE_RE = re.compile(r"(?m)(^|[\s;{}()\[\]])//[^\n]*")

# Advisory taste signal thresholds ("uncalibrated defaults").
# Reported under report["taste_signals"] as warnings that do NOT change the exit
# code unless --strict-taste is passed. Recalibrate per archetype after baseline runs.
TASTE_THRESHOLDS_LABEL = "uncalibrated defaults"
TASTE_THRESHOLDS: dict[str, dict[str, Any]] = {
    "bordered_boxes": {
        "max_fold": 12,
        "max_page": 40,
        "note": "Visibly bordered boxes (4-side visible border) in first viewport and on the full page.",
    },
    "bordered_nesting_depth": {
        "max_depth": 2,
        "note": "Maximum nesting depth of visibly bordered ancestor containers.",
    },
    "outlined_pill_controls_fold": {
        "max_count": 8,
        "note": "Outlined or pill buttons, tabs, chips, and badges visible in the first viewport.",
    },
    "type_scale": {
        "min_ratio": 4.0,
        "max_distinct_sizes": 8,
        "note": "Largest visible text size divided by body font-size, and count of distinct font sizes.",
    },
    "mono_char_share": {
        "max_share": 0.20,
        "min_total_chars": 20,
        "note": "Share of visible non-whitespace text characters rendered in a monospace family.",
    },
    "small_text_13px_share": {
        "max_share": 0.60,
        "min_total_chars": 20,
        "note": "Share of visible non-whitespace text characters rendered at 13px or smaller.",
    },
    "distinct_bg_tones": {
        "max_count": 8,
        "note": "Number of distinct quantized visible background tones on the page.",
    },
    "hero_media_coverage": {
        "min_raster_video_share": 0.05,
        "max_canvas_only_share": 0.15,
        "note": "First-viewport area covered by real raster/video media vs canvas vs none; warns when canvas dominates without real imagery.",
    },
    "status_colored_elements": {
        "max_share": 0.12,
        "min_count": 4,
        "note": "Visible elements styled with saturated red, amber, or green hues relative to total visible elements.",
    },
    "repeated_section_skeletons": {
        "max_consecutive": 1,
        "note": "Longest consecutive run of top-level sections sharing the same child-tag structure.",
    },
}


def find_chromium() -> str | None:
    """Locate a Chromium/Chrome binary without touching user browser profiles."""
    for name in ("chromium", "chromium-browser", "google-chrome"):
        found = shutil.which(name)
        if found:
            return found
    cache = Path.home() / ".cache" / "ms-playwright"
    if cache.is_dir():
        candidates = sorted(cache.glob("chromium-*/chrome-linux*/chrome"), reverse=True)
        for cand in candidates:
            if cand.is_file():
                return str(cand)
    return None


def _blank_preserve_newlines(match: re.Match[str]) -> str:
    return re.sub(r"[^\n]", " ", match.group(0))


def _strip_comments(text: str, suffix: str) -> str:
    cleaned = COMMENT_BLOCK_RE.sub(_blank_preserve_newlines, text)
    if suffix in {".js", ".jsx", ".ts", ".tsx", ".mjs", ".cjs"}:
        cleaned = COMMENT_LINE_RE.sub(
            lambda m: m.group(1) + " " * (len(m.group(0)) - len(m.group(1))),
            cleaned,
        )
    return cleaned


def _is_allowed_inline_svg(attrs: str, body: str) -> bool:
    """Allow small icons (<=48x48), simple geometric wordmarks, and role='img' data charts per SLOP-BANLIST."""
    primitives = len(SVG_PRIMITIVE_RE.findall(body))
    vb = SVG_VIEWBOX_RE.search(attrs)
    w = float(vb.group(1)) if vb else None
    h = float(vb.group(2)) if vb else None
    if w is None or h is None:
        mw = SVG_DIM_W_RE.search(attrs)
        mh = SVG_DIM_H_RE.search(attrs)
        if mw and mh:
            w, h = float(mw.group(1)), float(mh.group(1))

    # 1. Small icon (e.g. 16x16, 20x20, 24x24, up to 48x48 with simple icon paths).
    if w is not None and h is not None and w <= 48 and h <= 48 and primitives <= 8:
        return True

    # 2. Simple geometric wordmark / brand logo mark (<= 6 primitives, explicitly labeled).
    combined = f"{attrs}\n{body}"
    if primitives <= 6 and SVG_WORDMARK_HINT_RE.search(attrs):
        return True

    # 3. Real data chart: role="img" with chart/data cue plus text/data marks (not box-mockup wireframes).
    if SVG_ROLE_IMG_RE.search(attrs) and SVG_CHART_HINT_RE.search(combined):
        has_data_marks = bool(re.search(r"<text\b|data-(?:value|point|series)|<polyline\b|<line\b", body, re.I))
        rect_count = len(re.findall(r"<rect\b", body, re.I))
        if has_data_marks and (rect_count == 0 or bool(re.search(r"<text\b|data-(?:value|point|series)", body, re.I))):
            return True

    return False


def _clipart_svg_lines(code_only: str) -> list[int]:
    """Return sorted unique 1-based line numbers of inline <svg> tags that look like clipart."""
    lines: set[int] = set()
    blocks = list(SVG_BLOCK_RE.finditer(code_only))
    for match in blocks:
        if not _is_allowed_inline_svg(match.group(1), match.group(2)):
            lines.add(code_only.count("\n", 0, match.start()) + 1)
    remainder = SVG_BLOCK_RE.sub(_blank_preserve_newlines, code_only)
    for match in SVG_TAG_RE.finditer(remainder):
        lines.add(remainder.count("\n", 0, match.start()) + 1)
    return sorted(lines)


def scan_source_hygiene(src_dir: Path, *, allow_svg: bool = False) -> dict[str, Any]:
    """Scan UI source files for em/en dashes and hand-drawn inline <svg> clipart (reporting file:line)."""
    em_hits: list[str] = []
    en_hits: list[str] = []
    svg_hits: list[str] = []
    files_scanned = 0
    for path in sorted(src_dir.rglob("*")):
        if not path.is_file():
            continue
        suffix = path.suffix.lower()
        if suffix not in SOURCE_EXTS and suffix not in DASH_ONLY_EXTS:
            continue
        if any(part in {"node_modules", "dist", ".git", "__pycache__"} for part in path.parts):
            continue
        files_scanned += 1
        rel = path.relative_to(src_dir).as_posix()
        text = path.read_text(encoding="utf-8", errors="ignore")
        for lineno, line in enumerate(text.splitlines(), start=1):
            if "\u2014" in line:
                em_hits.append(f"{rel}:{lineno}")
            if "\u2013" in line:
                en_hits.append(f"{rel}:{lineno}")
        if not allow_svg and suffix in SOURCE_EXTS:
            code_only = _strip_comments(text, suffix)
            for lineno in _clipart_svg_lines(code_only):
                svg_hits.append(f"{rel}:{lineno}")
    return {
        "files_scanned": files_scanned,
        "em_dash_files": em_hits,
        "en_dash_files": en_hits,
        "raw_svg_files": svg_hits,
        "ok": not em_hits and not en_hits and (allow_svg or not svg_hits),
    }


class _QuietHandler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, format: str, *args: object) -> None:  # noqa: A002
        return


def _start_static_server(directory: Path) -> tuple[http.server.ThreadingHTTPServer, int]:
    handler = functools.partial(_QuietHandler, directory=str(directory))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    port = server.server_address[1]
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, port


class _CDPClient:
    """Minimal RFC 6455 WebSocket client for localhost Chrome DevTools Protocol."""

    def __init__(self, ws_url: str, deadline: float) -> None:
        parsed = urllib.parse.urlparse(ws_url)
        host = parsed.hostname or "127.0.0.1"
        port = parsed.port or 80
        path = parsed.path or "/"
        if parsed.query:
            path = f"{path}?{parsed.query}"
        rem = max(0.1, deadline - time.monotonic())
        self._sock = socket.create_connection((host, port), timeout=rem)
        self._buf = bytearray()
        self._msg_id = 0
        self.events: list[dict[str, Any]] = []
        self._handshake(host, port, path, deadline)

    def _handshake(self, host: str, port: int, path: str, deadline: float) -> None:
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        req = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {host}:{port}\r\n"
            "Upgrade: websocket\r\n"
            "Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            "Sec-WebSocket-Version: 13\r\n\r\n"
        ).encode("ascii")
        self._sock.sendall(req)
        while b"\r\n\r\n" not in self._buf:
            self._recv_more(deadline)
        idx = self._buf.index(b"\r\n\r\n")
        header = bytes(self._buf[:idx]).decode("latin1")
        del self._buf[: idx + 4]
        if " 101 " not in header.splitlines()[0]:
            raise RuntimeError(f"CDP WebSocket upgrade failed: {header.splitlines()[0]}")

    def _recv_more(self, deadline: float) -> None:
        rem = deadline - time.monotonic()
        if rem <= 0:
            raise TimeoutError("CDP timeout")
        self._sock.settimeout(rem)
        try:
            chunk = self._sock.recv(65536)
        except socket.timeout as exc:
            raise TimeoutError("CDP timeout") from exc
        if not chunk:
            raise EOFError("CDP connection closed")
        self._buf.extend(chunk)

    def _read_exact(self, n: int, deadline: float) -> bytes:
        while len(self._buf) < n:
            self._recv_more(deadline)
        out = bytes(self._buf[:n])
        del self._buf[:n]
        return out

    def _send_frame(self, opcode: int, payload: bytes) -> None:
        mask = os.urandom(4)
        length = len(payload)
        head = bytearray([0x80 | opcode])
        if length < 126:
            head.append(0x80 | length)
        elif length < 65536:
            head.append(0x80 | 126)
            head.extend(struct.pack("!H", length))
        else:
            head.append(0x80 | 127)
            head.extend(struct.pack("!Q", length))
        masked = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
        self._sock.sendall(bytes(head) + mask + masked)

    def _recv_message(self, deadline: float) -> dict[str, Any] | None:
        chunks: list[bytes] = []
        while True:
            b1, b2 = self._read_exact(2, deadline)
            fin = bool(b1 & 0x80)
            opcode = b1 & 0x0F
            masked = bool(b2 & 0x80)
            length = b2 & 0x7F
            if length == 126:
                length = struct.unpack("!H", self._read_exact(2, deadline))[0]
            elif length == 127:
                length = struct.unpack("!Q", self._read_exact(8, deadline))[0]
            mask = self._read_exact(4, deadline) if masked else b""
            data = self._read_exact(length, deadline)
            if masked:
                data = bytes(b ^ mask[i % 4] for i, b in enumerate(data))
            if opcode == 0x8:
                return None
            if opcode == 0x9:
                self._send_frame(0xA, data)
                continue
            if opcode == 0xA:
                continue
            chunks.append(data)
            if fin:
                break
        return json.loads(b"".join(chunks).decode("utf-8"))

    def call(self, method: str, params: dict[str, Any] | None, deadline: float) -> dict[str, Any]:
        self._msg_id += 1
        cid = self._msg_id
        payload = json.dumps({"id": cid, "method": method, "params": params or {}}).encode("utf-8")
        self._send_frame(0x1, payload)
        while True:
            msg = self._recv_message(deadline)
            if msg is None:
                raise EOFError("CDP socket closed while awaiting response")
            if msg.get("id") == cid:
                if "error" in msg:
                    raise RuntimeError(f"CDP {method} error: {msg['error']}")
                return msg.get("result") or {}
            if "method" in msg:
                self.events.append(msg)

    def wait_for_event(self, method: str, deadline: float) -> dict[str, Any] | None:
        for ev in self.events:
            if ev.get("method") == method:
                return ev
        while time.monotonic() < deadline:
            try:
                msg = self._recv_message(deadline)
            except TimeoutError:
                return None
            if msg is None:
                return None
            if "method" in msg:
                self.events.append(msg)
                if msg.get("method") == method:
                    return msg
        return None

    def drain(self, seconds: float, hard_deadline: float) -> None:
        until = min(time.monotonic() + max(0.0, seconds), hard_deadline)
        while time.monotonic() < until:
            try:
                msg = self._recv_message(until)
            except (TimeoutError, EOFError):
                break
            if msg is None:
                break
            if "method" in msg:
                self.events.append(msg)

    def close(self) -> None:
        try:
            self._sock.close()
        except OSError:
            pass


def _is_favicon_url(url: str) -> bool:
    try:
        path = urllib.parse.urlparse(url).path
    except ValueError:
        return False
    return path.rstrip("/").endswith("/favicon.ico") or path == "/favicon.ico"


def _format_console_args(args: list[dict[str, Any]]) -> str:
    parts: list[str] = []
    for arg in args:
        if "value" in arg:
            parts.append(str(arg["value"]))
        elif "description" in arg:
            parts.append(str(arg["description"]))
        elif "type" in arg:
            parts.append(f"<{arg['type']}>")
    return " ".join(parts).strip() or "console.error"


def _wait_devtools_port(proc: subprocess.Popen[str], profile: Path, deadline: float) -> int:
    port_file = profile / "DevToolsActivePort"
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            stderr = proc.stderr.read() if proc.stderr else ""
            raise RuntimeError(f"chromium exited early (rc={proc.returncode}): {stderr.strip()[:200]}")
        if port_file.is_file():
            lines = port_file.read_text(encoding="utf-8", errors="ignore").splitlines()
            if lines and lines[0].strip().isdigit():
                return int(lines[0].strip())
        time.sleep(0.05)
    raise TimeoutError("timed out waiting for Chromium DevTools port")


def _find_page_ws(port: int, deadline: float) -> str:
    url = f"http://127.0.0.1:{port}/json/list"
    while time.monotonic() < deadline:
        try:
            rem = max(0.2, deadline - time.monotonic())
            with urllib.request.urlopen(url, timeout=rem) as resp:  # noqa: S310
                targets = json.loads(resp.read().decode("utf-8"))
            for t in targets:
                if t.get("type") == "page" and t.get("webSocketDebuggerUrl"):
                    return str(t["webSocketDebuggerUrl"])
        except (urllib.error.URLError, ValueError, OSError):
            pass
        time.sleep(0.05)
    raise TimeoutError("timed out waiting for Chromium page target")


def _stop_proc(proc: subprocess.Popen[str]) -> None:
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                pass
    for stream in (proc.stdout, proc.stderr):
        if stream is not None:
            try:
                stream.close()
            except OSError:
                pass


DOM_CHECK_JS = """(() => {
  const body = document.body;
  if (!body) return { empty: true, text_len: 0, visual_count: 0, broken_images: [] };
  const text = (body.innerText || "").trim();
  let visuals = 0;
  for (const el of body.querySelectorAll("canvas, img, video, svg, iframe")) {
    const r = el.getBoundingClientRect();
    if (r.width > 0 && r.height > 0) visuals += 1;
  }
  const broken = [];
  for (const img of body.querySelectorAll("img")) {
    if (img.complete && img.naturalWidth === 0) {
      broken.push(img.getAttribute("src") || img.src || "<img without src>");
    }
  }
  return {
    empty: text.length === 0 && visuals === 0,
    text_len: text.length,
    visual_count: visuals,
    broken_images: broken
  };
})()"""

TASTE_SIGNALS_JS = r"""(() => {
  const body = document.body;
  const vw = window.innerWidth || 1440;
  const clipnic = window.innerHeight || 900;
  if (!body) return null;

  const _colorCtx = (() => {
    try {
      const c = document.createElement("canvas");
      c.width = 1;
      c.height = 1;
      return c.getContext("2d", { willReadFrequently: true });
    } catch {
      return null;
    }
  })();
  const _colorCache = new Map();
  function parseColor(raw) {
    if (!raw || raw === "transparent" || raw === "none") return null;
    if (_colorCache.has(raw)) return _colorCache.get(raw);
    let out = null;
    const m = raw.match(/^rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:[,/\s]+([\d.]+%?))?\s*\)$/i);
    if (m) {
      let a = 1;
      if (m[4] !== undefined) {
        a = m[4].endsWith("%") ? parseFloat(m[4]) / 100 : parseFloat(m[4]);
      }
      out = {
        r: Math.max(0, Math.min(255, Math.round(parseFloat(m[1])))),
        g: Math.max(0, Math.min(255, Math.round(parseFloat(m[2])))),
        b: Math.max(0, Math.min(255, Math.round(parseFloat(m[3])))),
        a: Number.isFinite(a) ? Math.max(0, Math.min(1, a)) : 1,
      };
    } else if (_colorCtx) {
      try {
        _colorCtx.clearRect(0, 0, 1, 1);
        _colorCtx.fillStyle = "rgba(0,0,0,0)";
        _colorCtx.fillStyle = raw;
        _colorCtx.fillRect(0, 0, 1, 1);
        const d = _colorCtx.getImageData(0, 0, 1, 1).data;
        out = { r: d[0], g: d[1], b: d[2], a: d[3] / 255 };
      } catch {
        out = null;
      }
    }
    _colorCache.set(raw, out);
    return out;
  }

  function composite(fg, bg) {
    if (!fg) return bg;
    if (fg.a >= 0.99) return { r: fg.r, g: fg.g, b: fg.b, a: 1 };
    const a = fg.a;
    return {
      r: Math.round(fg.r * a + bg.r * (1 - a)),
      g: Math.round(fg.g * a + bg.g * (1 - a)),
      b: Math.round(fg.b * a + bg.b * (1 - a)),
      a: 1,
    };
  }

  function quantizeHex(c) {
    const q = (v) => Math.max(0, Math.min(255, Math.round(v / 8) * 8));
    const hex = (v) => v.toString(16).padStart(2, "0");
    return "#" + hex(q(c.r)) + hex(q(c.g)) + hex(q(c.b));
  }

  function colorDiff(a, b) {
    return Math.abs(a.r - b.r) + Math.abs(a.g - b.g) + Math.abs(a.b - b.b);
  }

  function rgbToHsl(r, g, b) {
    const rn = r / 255, gn = g / 255, bn = b / 255;
    const max = Math.max(rn, gn, bn), min = Math.min(rn, gn, bn);
    const l = (max + min) / 2;
    let h = 0, s = 0;
    if (max !== min) {
      const d = max - min;
      s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
      if (max === rn) h = ((gn - bn) / d + (gn < bn ? 6 : 0)) * 60;
      else if (max === gn) h = ((bn - rn) / d + 2) * 60;
      else h = ((rn - gn) / d + 4) * 60;
    }
    return { h, s, l };
  }

  function classifyStatusHue(c) {
    if (!c || c.a < 0.35) return null;
    const { h, s, l } = rgbToHsl(c.r, c.g, c.b);
    if (s < 0.35 || l < 0.14 || l > 0.86) return null;
    if (h <= 18 || h >= 342) return "red";
    if (h > 18 && h <= 58) return "amber";
    if (h >= 85 && h <= 165) return "green";
    return null;
  }

  function classListOf(el) {
    if (!el || !el.classList) return [];
    return Array.from(el.classList).filter((c) => c && c.length <= 64);
  }

  function shortSelector(el) {
    if (!el || el.nodeType !== 1) return "";
    const seg = (node) => {
      const tag = (node.tagName || "").toLowerCase();
      if (node.id) return `${tag}#${node.id}`;
      const cls = classListOf(node).slice(0, 2);
      let s = tag + (cls.length ? "." + cls.join(".") : "");
      const parent = node.parentElement;
      if (parent && !cls.length && tag !== "body" && tag !== "main" && tag !== "html") {
        let idx = 1;
        let same = 0;
        for (const ch of parent.children) {
          if (ch.tagName === node.tagName) {
            same += 1;
            if (ch === node) idx = same;
          }
        }
        if (same > 1) s += `:nth-of-type(${idx})`;
      }
      return s;
    };
    const parts = [];
    let cur = el;
    let steps = 0;
    while (cur && cur.nodeType === 1 && steps < 3) {
      parts.unshift(seg(cur));
      if (cur.id || cur.tagName === "BODY" || cur.tagName === "HTML") break;
      cur = cur.parentElement;
      steps += 1;
    }
    return parts.join(" > ");
  }

  function driverOf(el, detail) {
    const tag = (el.tagName || "").toLowerCase();
    const rawText = (el.innerText || el.textContent || "").replace(/\s+/g, " ").trim();
    let parentId = "";
    let p = el.parentElement;
    let hops = 0;
    while (p && p !== body && hops < 3) {
      if (p.id) {
        parentId = p.id;
        break;
      }
      p = p.parentElement;
      hops += 1;
    }
    return {
      selector: shortSelector(el),
      tag,
      id: el.id || "",
      parent_id: parentId,
      classes: classListOf(el).slice(0, 6),
      text: rawText.slice(0, 48),
      detail: detail || "",
    };
  }

  function effectiveZIndex(el) {
    let cur = el;
    while (cur && cur !== body) {
      const cs = getComputedStyle(cur);
      if (cs.position !== "static") {
        const z = parseInt(cs.zIndex, 10);
        if (Number.isFinite(z)) return z;
      }
      cur = cur.parentElement;
    }
    return 0;
  }

  function isVisible(el, cs, rect) {
    if (!cs || cs.display === "none" || cs.visibility === "hidden") return false;
    if (parseFloat(cs.opacity || "1") <= 0.01) return false;
    if (rect.width < 0.5 || rect.height < 0.5) return false;
    if (cs.clip === "rect(0px, 0px, 0px, 0px)" && rect.width <= 2 && rect.height <= 2) return false;
    return true;
  }

  function inFold(r) {
    return r.bottom > 0 && r.top < clipnic && r.right > 0 && r.left < vw;
  }

  const BORDER_SIDES = ["Top", "Right", "Bottom", "Left"];
  function visibleBorderSideInfo(cs) {
    let sides = 0;
    let firstColor = null;
    for (const side of BORDER_SIDES) {
      const style = cs[`border${side}Style`];
      const width = parseFloat(cs[`border${side}Width`] || "0");
      if (style && style !== "none" && style !== "hidden" && width >= 0.5) {
        const col = parseColor(cs[`border${side}Color`]);
        if (col && col.a >= 0.05) {
          sides += 1;
          if (!firstColor) firstColor = col;
        }
      }
    }
    return { sides, firstColor };
  }

  // Resolve root background tone for compositing.
  const white = { r: 255, g: 255, b: 255, a: 1 };
  const htmlBg = parseColor(getComputedStyle(document.documentElement).backgroundColor);
  const bodyCs = getComputedStyle(body);
  const bodyBg = parseColor(bodyCs.backgroundColor);
  const rootBg = composite(bodyBg, composite(htmlBg, white));
  const bodyFontPx = parseFloat(bodyCs.fontSize) || 16;

  // Walk all elements once to collect layout, borders, controls, backgrounds, status colors.
  const allEls = Array.from(body.querySelectorAll("*"));
  const borderedSet = new Set();
  const borderedFold = [];
  const borderedPage = [];
  const controlSet = new Set();
  const controlsFold = [];
  const bgTones = new Map();
  const rootHex = quantizeHex(rootBg);
  bgTones.set(rootHex, { area: vw * clipnic, el: body, hex: rootHex });

  let statusCount = 0;
  let totalVisibleEls = 0;
  const statusByHue = { red: 0, amber: 0, green: 0 };
  const statusDrivers = [];
  const mediaRects = [];
  const mediaDrivers = [];
  let domOrder = 0;

  for (const el of allEls) {
    domOrder += 1;
    const tag = (el.tagName || "").toUpperCase();
    if (tag === "SCRIPT" || tag === "STYLE" || tag === "NOSCRIPT" || tag === "TEMPLATE") continue;
    // Treat inline SVG as a single element, not its inner geometry primitives.
    if (el.namespaceURI === "http://www.w3.org/2000/svg" && tag !== "SVG") continue;

    const cs = getComputedStyle(el);
    const r = el.getBoundingClientRect();
    if (!isVisible(el, cs, r)) continue;

    totalVisibleEls += 1;
    const fold = inFold(r);
    const { sides, firstColor } = visibleBorderSideInfo(cs);
    const isBorderedBox = sides >= 4 && r.width >= 12 && r.height >= 12;

    if (isBorderedBox) {
      borderedSet.add(el);
      borderedPage.push({ el, r, fold });
      if (fold) borderedFold.push({ el, r });
    }

    // Distinct background tones.
    const bg = parseColor(cs.backgroundColor);
    if (bg && bg.a >= 0.05 && r.width >= 8 && r.height >= 8) {
      const comp = composite(bg, rootBg);
      const hex = quantizeHex(comp);
      const area = r.width * r.height;
      const existing = bgTones.get(hex);
      if (!existing || area > existing.area) {
        bgTones.set(hex, { area, el, hex });
      }
    }

    // Outlined or pill buttons and chips in first viewport.
    if (fold && r.width >= 16 && r.height >= 14 && r.height <= 64 && r.width <= 420) {
      let insideControl = false;
      let p = el.parentElement;
      while (p && p !== body) {
        if (controlSet.has(p)) {
          insideControl = true;
          break;
        }
        p = p.parentElement;
      }
      if (!insideControl) {
        const radii = [
          parseFloat(cs.borderTopLeftRadius || "0"),
          parseFloat(cs.borderTopRightRadius || "0"),
          parseFloat(cs.borderBottomRightRadius || "0"),
          parseFloat(cs.borderBottomLeftRadius || "0"),
        ];
        const minR = Math.min(...radii);
        const compBg = bg && bg.a >= 0.12 ? composite(bg, rootBg) : null;
        const hasDistinctBg = Boolean(compBg && colorDiff(compBg, rootBg) >= 12);
        const isPill = minR >= Math.min(r.height * 0.45, 14) && (isBorderedBox || hasDistinctBg);
        const role = (el.getAttribute("role") || "").toLowerCase();
        const inputType = (el.getAttribute("type") || "").toLowerCase();
        const isControlTag =
          tag === "BUTTON" ||
          tag === "SELECT" ||
          (tag === "INPUT" && !["hidden", "checkbox", "radio", "range"].includes(inputType)) ||
          role === "button" ||
          role === "tab" ||
          role === "switch";
        const parentRole = ((el.parentElement && el.parentElement.getAttribute("role")) || "").toLowerCase();
        const inBorderedGroup = Boolean(
          el.parentElement &&
          borderedSet.has(el.parentElement) &&
          (parentRole === "group" || parentRole === "tablist" || parentRole === "toolbar" || /segmented|btn-group|tabs/i.test(classListOf(el.parentElement).join(" ")))
        );
        const isOutlinedCtrl = isBorderedBox || (isControlTag && inBorderedGroup);
        const isLinkCtrl = tag === "A" && (isBorderedBox || isPill);
        const clsStr = classListOf(el).join(" ");
        const txtLen = (el.innerText || el.textContent || "").trim().length;
        const isChip =
          !isControlTag &&
          !isLinkCtrl &&
          r.height <= 42 &&
          r.width <= 320 &&
          el.childElementCount <= 3 &&
          txtLen >= 1 &&
          txtLen <= 40 &&
          (isPill || (isBorderedBox && /(chip|badge|pill|tag|status|facet|kbd)/i.test(clsStr)));

        if ((isControlTag && (isOutlinedCtrl || isPill)) || isLinkCtrl || isChip) {
          controlSet.add(el);
          const kind = isOutlinedCtrl && isPill ? "outlined+pill" : isPill ? "pill" : "outlined";
          controlsFold.push({ el, kind });
        }
      }
    }

    // Status-colored elements (red, amber, green by hue).
    let hasDirectText = false;
    for (const node of el.childNodes) {
      if (node.nodeType === 3 && (node.nodeValue || "").trim().length > 0) {
        hasDirectText = true;
        break;
      }
    }
    let matchedHue = null;
    let matchedProp = "";
    if (bg && bg.a >= 0.35) {
      const h = classifyStatusHue(bg);
      if (h) {
        matchedHue = h;
        matchedProp = "background";
      }
    }
    if (!matchedHue && firstColor) {
      const h = classifyStatusHue(firstColor);
      if (h) {
        matchedHue = h;
        matchedProp = "border";
      }
    }
    if (!matchedHue && (hasDirectText || tag === "INPUT" || tag === "SELECT" || tag === "SVG")) {
      const fg = parseColor(cs.color);
      const h = classifyStatusHue(fg);
      if (h) {
        matchedHue = h;
        matchedProp = "color";
      }
    }
    if (matchedHue) {
      statusCount += 1;
      statusByHue[matchedHue] += 1;
      if (statusDrivers.length < 10) {
        statusDrivers.push(driverOf(el, `${matchedHue} (${matchedProp})`));
      }
    }

    // Hero media coverage in first viewport (paint-order aware by z-index + DOM order).
    if (fold && r.width > 48 && r.height > 48) {
      const clipped = {
        x0: Math.max(0, r.left),
        y0: Math.max(0, r.top),
        x1: Math.min(vw, r.right),
        y1: Math.min(clipnic, r.bottom),
        z: effectiveZIndex(el),
        order: domOrder,
      };
      if (clipped.x1 > clipped.x0 && clipped.y1 > clipped.y0) {
        if (tag === "CANVAS") {
          mediaRects.push({ ...clipped, kind: "canvas" });
          mediaDrivers.push({ z: clipped.z, order: domOrder, drv: driverOf(el, `canvas ${Math.round(r.width)}x${Math.round(r.height)}`) });
        } else if (tag === "VIDEO") {
          mediaRects.push({ ...clipped, kind: "raster" });
          mediaDrivers.push({ z: clipped.z, order: domOrder, drv: driverOf(el, `video ${Math.round(r.width)}x${Math.round(r.height)}`) });
        } else if (tag === "IMG") {
          const src = (el.getAttribute("src") || el.currentSrc || "").trim().toLowerCase();
          if (el.naturalWidth > 0 && el.naturalHeight > 0 && !src.startsWith("data:image/svg")) {
            mediaRects.push({ ...clipped, kind: "raster" });
            mediaDrivers.push({ z: clipped.z, order: domOrder, drv: driverOf(el, `img ${Math.round(r.width)}x${Math.round(r.height)}`) });
          }
        } else if (cs.backgroundImage && cs.backgroundImage !== "none" && /url\(/i.test(cs.backgroundImage) && !/data:image\/svg/i.test(cs.backgroundImage)) {
          mediaRects.push({ ...clipped, kind: "raster" });
          mediaDrivers.push({ z: clipped.z, order: domOrder, drv: driverOf(el, `bg-image ${Math.round(r.width)}x${Math.round(r.height)}`) });
        }
      }
    }
  }

  // Bordered nesting depth.
  let maxBorderDepth = 0;
  const depthItems = [];
  for (const item of borderedPage) {
    let depth = 1;
    let p = item.el.parentElement;
    while (p && p !== body) {
      if (borderedSet.has(p)) depth += 1;
      p = p.parentElement;
    }
    if (depth > maxBorderDepth) maxBorderDepth = depth;
    depthItems.push({ el: item.el, depth });
  }
  depthItems.sort((a, b) => b.depth - a.depth);
  const depthDrivers = depthItems
    .filter((d) => d.depth >= Math.max(2, maxBorderDepth))
    .slice(0, 8)
    .map((d) => driverOf(d.el, `depth=${d.depth}`));

  // Typography walk: type scale, distinct sizes, monospace char share, <=13px share.
  const MONO_RE = /\b(mono|monospace|ui-monospace|jetbrains|fira\s*code|ibm\s*plex\s*mono|source\s*code|courier|consolas|menlo|monaco|dejavu\s*sans\s*mono|liberation\s*mono|sfmono|inconsolata|roboto\s*mono|space\s*mono|geist\s*mono|berkeley\s*mono)\b/i;
  let totalChars = 0;
  let monoChars = 0;
  let smallChars = 0;
  let totalTextNodes = 0;
  let smallTextNodes = 0;
  let largestPx = 0;
  let largestEl = null;
  const sizeSamples = new Map();
  const monoByEl = new Map();
  const smallByEl = new Map();

  const walker = document.createTreeWalker(body, NodeFilter.SHOW_TEXT);
  let tnode;
  while ((tnode = walker.nextNode())) {
    const cleaned = (tnode.nodeValue || "").replace(/\s+/g, "");
    if (!cleaned.length) continue;
    const el = tnode.parentElement;
    if (!el) continue;
    const tag = (el.tagName || "").toUpperCase();
    if (tag === "SCRIPT" || tag === "STYLE" || tag === "NOSCRIPT" || tag === "TEMPLATE") continue;
    const cs = getComputedStyle(el);
    const r = el.getBoundingClientRect();
    if (!isVisible(el, cs, r)) continue;

    const chars = cleaned.length;
    const fs = parseFloat(cs.fontSize) || bodyFontPx;
    const roundedFs = Math.round(fs);
    totalChars += chars;
    totalTextNodes += 1;

    if (fs > largestPx) {
      largestPx = fs;
      largestEl = el;
    }
    if (!sizeSamples.has(roundedFs)) {
      sizeSamples.set(roundedFs, el);
    }
    if (MONO_RE.test(cs.fontFamily || "")) {
      monoChars += chars;
      const prev = monoByEl.get(el) || { chars: 0, family: cs.fontFamily || "monospace" };
      prev.chars += chars;
      monoByEl.set(el, prev);
    }
    if (fs <= 13.05) {
      smallChars += chars;
      smallTextNodes += 1;
      const prev = smallByEl.get(el) || { chars: 0, fs };
      prev.chars += chars;
      smallByEl.set(el, prev);
    }
  }

  const distinctSizes = Array.from(sizeSamples.keys()).sort((a, b) => b - a);
  const typeScaleDrivers = [];
  if (largestEl) {
    typeScaleDrivers.push(driverOf(largestEl, `largest=${largestPx.toFixed(1)}px (body=${bodyFontPx.toFixed(1)}px)`));
  }
  for (const sz of distinctSizes) {
    const sample = sizeSamples.get(sz);
    if (sample && sample !== largestEl && typeScaleDrivers.length < 8) {
      typeScaleDrivers.push(driverOf(sample, `fontSize=${sz}px`));
    }
  }

  const monoDrivers = Array.from(monoByEl.entries())
    .sort((a, b) => b[1].chars - a[1].chars)
    .slice(0, 8)
    .map(([el, info]) => driverOf(el, `${info.chars} chars (${info.family.split(",")[0].replace(/['"]/g, "").trim()})`));

  const smallDrivers = Array.from(smallByEl.entries())
    .sort((a, b) => b[1].chars - a[1].chars)
    .slice(0, 8)
    .map(([el, info]) => driverOf(el, `${info.fs.toFixed(1)}px, ${info.chars} chars`));

  // First-viewport media grid coverage (60x40 exact non-overlapping topmost layer).
  const gx = 60, gy = 40;
  let rasterCells = 0, canvasCells = 0, noneCells = 0;
  for (let iy = 0; iy < gy; iy++) {
    const py = ((iy + 0.5) / gy) * clipnic;
    for (let ix = 0; ix < gx; ix++) {
      const px = ((ix + 0.5) / gx) * vw;
      let winner = null;
      for (const mr of mediaRects) {
        if (px >= mr.x0 && px <= mr.x1 && py >= mr.y0 && py <= mr.y1) {
          if (!winner || mr.z > winner.z || (mr.z === winner.z && mr.order > winner.order)) {
            winner = mr;
          }
        }
      }
      if (!winner) noneCells += 1;
      else if (winner.kind === "raster") rasterCells += 1;
      else canvasCells += 1;
    }
  }
  const totalCells = gx * gy;
  mediaDrivers.sort((a, b) => (b.z - a.z) || (b.order - a.order));

  // Repeated section skeletons.
  function visibleElementChildren(node) {
    const out = [];
    for (const ch of node.children) {
      const tag = (ch.tagName || "").toUpperCase();
      if (tag === "SCRIPT" || tag === "STYLE" || tag === "NOSCRIPT" || tag === "TEMPLATE") continue;
      const cs = getComputedStyle(ch);
      const r = ch.getBoundingClientRect();
      if (isVisible(ch, cs, r)) out.push(ch);
    }
    return out;
  }

  function buildSkeleton(sec) {
    let cur = sec;
    let unwraps = 0;
    while (unwraps < 2) {
      const kids = visibleElementChildren(cur);
      if (kids.length === 1 && (kids[0].tagName || "").toUpperCase() === "DIV") {
        cur = kids[0];
        unwraps += 1;
      } else {
        break;
      }
    }
    const kids = visibleElementChildren(cur);
    if (!kids.length) return "";
    return kids.slice(0, 6).map((kid) => {
      const tag = (kid.tagName || "").toUpperCase();
      if (tag === "DIV" || tag === "HEADER") {
        const sub = visibleElementChildren(kid);
        if (!sub.length) return tag;
        if (sub.length >= 3 && sub.every((s) => s.tagName === sub[0].tagName)) {
          return `${tag}(${sub[0].tagName}*)`;
        }
        return `${tag}(${sub.slice(0, 4).map((s) => s.tagName).join("+")})`;
      }
      return tag;
    }).join(" + ");
  }

  let sections = Array.from(body.querySelectorAll("section")).filter((sec) => {
    const p = sec.parentElement;
    if (p && p.closest("section")) return false;
    const cs = getComputedStyle(sec);
    const r = sec.getBoundingClientRect();
    return isVisible(sec, cs, r) && r.height >= 40 && r.width >= 200;
  });
  if (sections.length < 2) {
    const container = body.querySelector("main") || body;
    sections = visibleElementChildren(container).filter((el) => {
      const tag = (el.tagName || "").toUpperCase();
      if (!["SECTION", "ARTICLE", "DIV", "ASIDE", "HEADER", "FOOTER"].includes(tag)) return false;
      const r = el.getBoundingClientRect();
      return r.height >= 40 && r.width >= 200;
    });
  }

  const sectionRecords = sections
    .map((el) => ({ el, skeleton: buildSkeleton(el) }))
    .filter((s) => s.skeleton.length > 0);

  let maxConsecutive = sectionRecords.length > 0 ? 1 : 0;
  let repeatedPairs = 0;
  const repeatedRuns = [];
  let runStart = 0;
  for (let i = 1; i <= sectionRecords.length; i++) {
    const same = i < sectionRecords.length && sectionRecords[i].skeleton === sectionRecords[runStart].skeleton;
    if (!same) {
      const runLen = i - runStart;
      if (runLen > maxConsecutive) maxConsecutive = runLen;
      if (runLen >= 2) {
        repeatedPairs += runLen - 1;
        repeatedRuns.push({
          skeleton: sectionRecords[runStart].skeleton,
          length: runLen,
          items: sectionRecords.slice(runStart, i),
        });
      }
      runStart = i;
    }
  }
  const sectionDrivers = [];
  for (const run of repeatedRuns) {
    for (const item of run.items) {
      if (sectionDrivers.length < 10) {
        sectionDrivers.push(driverOf(item.el, `skeleton='${run.skeleton}' (run=${run.length})`));
      }
    }
  }

  const borderedDriverList = (borderedFold.length ? borderedFold : borderedPage)
    .slice(0, 10)
    .map((b) => driverOf(b.el, `${b.fold === false ? "page" : "fold"} ${Math.round(b.r.width)}x${Math.round(b.r.height)}`));

  const bgDrivers = Array.from(bgTones.values())
    .sort((a, b) => b.area - a.area)
    .slice(0, 10)
    .map((t) => driverOf(t.el, `bg=${t.hex}`));

  return {
    viewport: `${vw}x${clipnic}`,
    bordered_boxes: {
      fold: borderedFold.length,
      page: borderedPage.length,
      drivers: borderedDriverList,
    },
    bordered_nesting_depth: {
      max_depth: maxBorderDepth,
      drivers: depthDrivers,
    },
    outlined_pill_controls_fold: {
      count: controlsFold.length,
      drivers: controlsFold.slice(0, 10).map((c) => driverOf(c.el, c.kind)),
    },
    type_scale: {
      largest_px: Math.round(largestPx * 10) / 10,
      body_px: Math.round(bodyFontPx * 10) / 10,
      ratio: bodyFontPx > 0 && largestPx > 0 ? Math.round((largestPx / bodyFontPx) * 100) / 100 : 0,
      distinct_sizes: distinctSizes.length,
      sizes_px: distinctSizes,
      total_chars: totalChars,
      drivers: typeScaleDrivers,
    },
    mono_char_share: {
      mono_chars: monoChars,
      total_chars: totalChars,
      share: totalChars > 0 ? Math.round((monoChars / totalChars) * 10000) / 10000 : 0,
      drivers: monoDrivers,
    },
    small_text_13px_share: {
      small_chars: smallChars,
      total_chars: totalChars,
      share: totalChars > 0 ? Math.round((smallChars / totalChars) * 10000) / 10000 : 0,
      small_nodes: smallTextNodes,
      total_nodes: totalTextNodes,
      node_share: totalTextNodes > 0 ? Math.round((smallTextNodes / totalTextNodes) * 10000) / 10000 : 0,
      drivers: smallDrivers,
    },
    distinct_bg_tones: {
      count: bgTones.size,
      tones: Array.from(bgTones.values()).sort((a, b) => b.area - a.area).map((t) => t.hex).slice(0, 20),
      drivers: bgDrivers,
    },
    hero_media_coverage: {
      raster_video_share: Math.round((rasterCells / totalCells) * 10000) / 10000,
      canvas_share: Math.round((canvasCells / totalCells) * 10000) / 10000,
      none_share: Math.round((noneCells / totalCells) * 10000) / 10000,
      drivers: mediaDrivers.slice(0, 8).map((m) => m.drv),
    },
    status_colored_elements: {
      count: statusCount,
      total: totalVisibleEls,
      share: totalVisibleEls > 0 ? Math.round((statusCount / totalVisibleEls) * 10000) / 10000 : 0,
      by_hue: statusByHue,
      drivers: statusDrivers,
    },
    repeated_section_skeletons: {
      max_consecutive: maxConsecutive,
      repeated_pairs: repeatedPairs,
      section_count: sectionRecords.length,
      skeletons: sectionRecords.slice(0, 16).map((s) => ({
        selector: shortSelector(s.el),
        skeleton: s.skeleton,
      })),
      drivers: sectionDrivers,
    },
  };
})()"""


class _SourceLocator:
    """Best-effort mapper from DOM driver descriptors to source file:line."""

    def __init__(self, src_root: Path | None) -> None:
        self._markup: list[tuple[str, list[str]]] = []
        self._styles: list[tuple[str, list[str]]] = []
        if src_root is None:
            return
        if src_root.is_file():
            files = [src_root]
            base = src_root.parent
        elif src_root.is_dir():
            files = sorted(src_root.rglob("*"))
            base = src_root
        else:
            return
        for path in files:
            if not path.is_file():
                continue
            if any(part in {"node_modules", "dist", ".git", "__pycache__"} for part in path.parts):
                continue
            suffix = path.suffix.lower()
            if suffix not in SOURCE_EXTS:
                continue
            rel = path.relative_to(base).as_posix()
            lines = path.read_text(encoding="utf-8", errors="ignore").splitlines()
            if suffix == ".css":
                self._styles.append((rel, lines))
            else:
                self._markup.append((rel, lines))

    def locate(self, driver: dict[str, Any]) -> str | None:
        if not self._markup and not self._styles:
            return None
        el_id = str(driver.get("id") or "").strip()
        parent_id = str(driver.get("parent_id") or "").strip()
        classes = [str(c).strip() for c in (driver.get("classes") or []) if str(c).strip()]
        tag = str(driver.get("tag") or "").strip().lower()
        text = str(driver.get("text") or "").strip()
        text_probe = text[:24].strip() if len(text) >= 4 else ""

        # 1. Exact id attribute in markup / JSX / JS.
        if el_id:
            id_pat = re.compile(rf"""\bid\s*=\s*["']{re.escape(el_id)}["']""")
            for rel, lines in self._markup:
                for idx, line in enumerate(lines, start=1):
                    if id_pat.search(line):
                        return f"{rel}:{idx}"

        # 1b. If parent has an exact id, search within the local block (next 25 lines) first.
        if parent_id:
            pid_pat = re.compile(rf"""\bid\s*=\s*["']{re.escape(parent_id)}["']""")
            for rel, lines in self._markup:
                for idx, line in enumerate(lines, start=1):
                    if pid_pat.search(line):
                        end = min(len(lines), idx + 25)
                        for sub_idx in range(idx, end + 1):
                            sub_line = lines[sub_idx - 1]
                            if classes and any(re.search(rf"""(?<![\w-]){re.escape(c)}(?![\w-])""", sub_line) for c in classes):
                                return f"{rel}:{sub_idx}"
                            if text_probe and text_probe in sub_line:
                                return f"{rel}:{sub_idx}"
                        return f"{rel}:{idx}"

        # 2. Class tokens in markup / JSX (prefer lines matching the most classes, and near text).
        if classes:
            ranked_classes = sorted(classes, key=len, reverse=True)
            best_hit: tuple[int, str] | None = None
            for rel, lines in self._markup:
                for idx, line in enumerate(lines, start=1):
                    if "class" not in line and "className" not in line:
                        continue
                    score = 0
                    for cls in ranked_classes:
                        if re.search(rf"""(?<![\w-]){re.escape(cls)}(?![\w-])""", line):
                            score += 2
                    if score == 0:
                        continue
                    if tag and re.search(rf"<{re.escape(tag)}\b", line, re.I):
                        score += 2
                    if text_probe:
                        window = " ".join(lines[max(0, idx - 1) : min(len(lines), idx + 2)])
                        if text_probe in window:
                            score += 4
                    if best_hit is None or score > best_hit[0]:
                        best_hit = (score, f"{rel}:{idx}")
            if best_hit is not None:
                return best_hit[1]

        # 3. Tag + text probe in markup / JSX.
        if text_probe:
            for rel, lines in self._markup:
                for idx, line in enumerate(lines, start=1):
                    if text_probe in line:
                        if not tag or re.search(rf"<{re.escape(tag)}\b", line, re.I):
                            return f"{rel}:{idx}"
            for rel, lines in self._markup:
                for idx, line in enumerate(lines, start=1):
                    if text_probe in line:
                        return f"{rel}:{idx}"

        # 4. Tag fallback for structural landmarks (body, canvas, main, header, footer).
        if tag in {"body", "main", "header", "footer", "canvas", "video"}:
            tag_pat = re.compile(rf"<{re.escape(tag)}\b", re.I)
            for rel, lines in self._markup:
                for idx, line in enumerate(lines, start=1):
                    if tag_pat.search(line):
                        return f"{rel}:{idx}"

        # 5. CSS selector fallback for dynamically generated elements.
        if el_id:
            pat = re.compile(rf"#{re.escape(el_id)}(?![\w-])")
            for rel, lines in self._styles:
                for idx, line in enumerate(lines, start=1):
                    if pat.search(line):
                        return f"{rel}:{idx}"
        for cls in sorted(classes, key=len, reverse=True):
            pat = re.compile(rf"\.{re.escape(cls)}(?![\w-])")
            for rel, lines in self._styles:
                for idx, line in enumerate(lines, start=1):
                    if pat.search(line):
                        return f"{rel}:{idx}"
        return None


def _format_drivers(raw_drivers: list[dict[str, Any]], locator: _SourceLocator) -> list[dict[str, Any]]:
    formatted: list[dict[str, Any]] = []
    for item in raw_drivers:
        entry: dict[str, Any] = {
            "selector": str(item.get("selector") or ""),
            "source": locator.locate(item),
        }
        detail = str(item.get("detail") or "").strip()
        if detail:
            entry["detail"] = detail
        formatted.append(entry)
    return formatted


def evaluate_taste_signals(
    raw: dict[str, Any] | None,
    *,
    src_root: Path | None = None,
    strict: bool = False,
) -> dict[str, Any] | None:
    """Evaluate raw CDP taste measurements against TASTE_THRESHOLDS (advisory unless strict)."""
    if not isinstance(raw, dict):
        return None
    locator = _SourceLocator(src_root)
    signals: dict[str, dict[str, Any]] = {}
    warnings: list[str] = []

    def add_signal(
        name: str,
        *,
        warn: bool,
        value: Any,
        threshold: dict[str, Any],
        message: str,
        raw_drivers: list[dict[str, Any]],
    ) -> None:
        signals[name] = {
            "status": "warn" if warn else "ok",
            "value": value,
            "threshold": threshold,
            "message": message,
            "drivers": _format_drivers(raw_drivers, locator),
        }
        if warn:
            warnings.append(f"{name}: {message}")

    # 1. Bordered boxes (first viewport and full page).
    bb = raw.get("bordered_boxes") or {}
    t_bb = TASTE_THRESHOLDS["bordered_boxes"]
    bb_fold = int(bb.get("fold", 0))
    bb_page = int(bb.get("page", 0))
    add_signal(
        "bordered_boxes",
        warn=(bb_fold > t_bb["max_fold"] or bb_page > t_bb["max_page"]),
        value={"fold": bb_fold, "page": bb_page},
        threshold={"max_fold": t_bb["max_fold"], "max_page": t_bb["max_page"]},
        message=f"fold={bb_fold} (max {t_bb['max_fold']}), page={bb_page} (max {t_bb['max_page']})",
        raw_drivers=bb.get("drivers") or [],
    )

    # 2. Nesting depth of bordered containers.
    bd = raw.get("bordered_nesting_depth") or {}
    t_bd = TASTE_THRESHOLDS["bordered_nesting_depth"]
    max_depth = int(bd.get("max_depth", 0))
    add_signal(
        "bordered_nesting_depth",
        warn=(max_depth > t_bd["max_depth"]),
        value={"max_depth": max_depth},
        threshold={"max_depth": t_bd["max_depth"]},
        message=f"max_depth={max_depth} (max {t_bd['max_depth']})",
        raw_drivers=bd.get("drivers") or [],
    )

    # 3. Outlined or pill buttons and chips in first viewport.
    oc = raw.get("outlined_pill_controls_fold") or {}
    t_oc = TASTE_THRESHOLDS["outlined_pill_controls_fold"]
    oc_count = int(oc.get("count", 0))
    add_signal(
        "outlined_pill_controls_fold",
        warn=(oc_count > t_oc["max_count"]),
        value={"count": oc_count},
        threshold={"max_count": t_oc["max_count"]},
        message=f"count={oc_count} (max {t_oc['max_count']})",
        raw_drivers=oc.get("drivers") or [],
    )

    # 4. Type scale ratio and distinct font sizes.
    ts = raw.get("type_scale") or {}
    t_ts = TASTE_THRESHOLDS["type_scale"]
    ratio = float(ts.get("ratio", 0.0))
    largest_px = float(ts.get("largest_px", 0.0))
    body_px = float(ts.get("body_px", 16.0))
    distinct_sizes = int(ts.get("distinct_sizes", 0))
    ts_total_chars = int(ts.get("total_chars", 0))
    ts_warn = (ts_total_chars > 0 and ratio < t_ts["min_ratio"]) or (distinct_sizes > t_ts["max_distinct_sizes"])
    add_signal(
        "type_scale",
        warn=ts_warn,
        value={
            "ratio": ratio,
            "largest_px": largest_px,
            "body_px": body_px,
            "distinct_sizes": distinct_sizes,
            "sizes_px": ts.get("sizes_px") or [],
        },
        threshold={"min_ratio": t_ts["min_ratio"], "max_distinct_sizes": t_ts["max_distinct_sizes"]},
        message=(
            f"ratio={ratio:.2f}x ({largest_px:.1f}px/{body_px:.1f}px, min {t_ts['min_ratio']:.1f}x), "
            f"distinct_sizes={distinct_sizes} (max {t_ts['max_distinct_sizes']})"
        ),
        raw_drivers=ts.get("drivers") or [],
    )

    # 5. Monospace character share.
    ms = raw.get("mono_char_share") or {}
    t_ms = TASTE_THRESHOLDS["mono_char_share"]
    ms_share = float(ms.get("share", 0.0))
    ms_mono = int(ms.get("mono_chars", 0))
    ms_total = int(ms.get("total_chars", 0))
    add_signal(
        "mono_char_share",
        warn=(ms_total >= t_ms["min_total_chars"] and ms_share > t_ms["max_share"]),
        value={"share": ms_share, "mono_chars": ms_mono, "total_chars": ms_total},
        threshold={"max_share": t_ms["max_share"], "min_total_chars": t_ms["min_total_chars"]},
        message=f"share={ms_share * 100:.1f}% ({ms_mono}/{ms_total} chars, max {t_ms['max_share'] * 100:.0f}%)",
        raw_drivers=ms.get("drivers") or [],
    )

    # 6. Share of text at 13px or smaller.
    st = raw.get("small_text_13px_share") or {}
    t_st = TASTE_THRESHOLDS["small_text_13px_share"]
    st_share = float(st.get("share", 0.0))
    st_small = int(st.get("small_chars", 0))
    st_total = int(st.get("total_chars", 0))
    add_signal(
        "small_text_13px_share",
        warn=(st_total >= t_st["min_total_chars"] and st_share > t_st["max_share"]),
        value={
            "share": st_share,
            "small_chars": st_small,
            "total_chars": st_total,
            "small_nodes": int(st.get("small_nodes", 0)),
            "total_nodes": int(st.get("total_nodes", 0)),
            "node_share": float(st.get("node_share", 0.0)),
        },
        threshold={"max_share": t_st["max_share"], "min_total_chars": t_st["min_total_chars"]},
        message=f"share={st_share * 100:.1f}% ({st_small}/{st_total} chars, max {t_st['max_share'] * 100:.0f}%)",
        raw_drivers=st.get("drivers") or [],
    )

    # 7. Distinct background tones.
    bg = raw.get("distinct_bg_tones") or {}
    t_bg = TASTE_THRESHOLDS["distinct_bg_tones"]
    bg_count = int(bg.get("count", 0))
    add_signal(
        "distinct_bg_tones",
        warn=(bg_count > t_bg["max_count"]),
        value={"count": bg_count, "tones": bg.get("tones") or []},
        threshold={"max_count": t_bg["max_count"]},
        message=f"count={bg_count} (max {t_bg['max_count']})",
        raw_drivers=bg.get("drivers") or [],
    )

    # 8. First-viewport media coverage (real raster/video vs canvas vs none).
    hm = raw.get("hero_media_coverage") or {}
    t_hm = TASTE_THRESHOLDS["hero_media_coverage"]
    hm_raster = float(hm.get("raster_video_share", 0.0))
    hm_canvas = float(hm.get("canvas_share", 0.0))
    hm_none = float(hm.get("none_share", 1.0))
    hm_warn = hm_canvas >= t_hm["max_canvas_only_share"] and hm_raster < t_hm["min_raster_video_share"]
    add_signal(
        "hero_media_coverage",
        warn=hm_warn,
        value={
            "raster_video_share": hm_raster,
            "canvas_share": hm_canvas,
            "none_share": hm_none,
        },
        threshold={
            "min_raster_video_share": t_hm["min_raster_video_share"],
            "max_canvas_only_share": t_hm["max_canvas_only_share"],
        },
        message=(
            f"raster_video={hm_raster * 100:.1f}%, canvas={hm_canvas * 100:.1f}%, "
            f"none={hm_none * 100:.1f}%"
            + (" (canvas-only hero media)" if hm_warn else "")
        ),
        raw_drivers=hm.get("drivers") or [],
    )

    # 9. Status-colored elements (reds, ambers, greens by hue) relative to total.
    sc = raw.get("status_colored_elements") or {}
    t_sc = TASTE_THRESHOLDS["status_colored_elements"]
    sc_count = int(sc.get("count", 0))
    sc_total = int(sc.get("total", 0))
    sc_share = float(sc.get("share", 0.0))
    sc_hues = sc.get("by_hue") or {"red": 0, "amber": 0, "green": 0}
    add_signal(
        "status_colored_elements",
        warn=(sc_count >= t_sc["min_count"] and sc_share > t_sc["max_share"]),
        value={"count": sc_count, "total": sc_total, "share": sc_share, "by_hue": sc_hues},
        threshold={"max_share": t_sc["max_share"], "min_count": t_sc["min_count"]},
        message=(
            f"count={sc_count}/{sc_total} ({sc_share * 100:.1f}%, max {t_sc['max_share'] * 100:.0f}%, "
            f"red={sc_hues.get('red', 0)} amber={sc_hues.get('amber', 0)} green={sc_hues.get('green', 0)})"
        ),
        raw_drivers=sc.get("drivers") or [],
    )

    # 10. Repeated consecutive section skeletons.
    rs = raw.get("repeated_section_skeletons") or {}
    t_rs = TASTE_THRESHOLDS["repeated_section_skeletons"]
    rs_max = int(rs.get("max_consecutive", 0))
    rs_pairs = int(rs.get("repeated_pairs", 0))
    add_signal(
        "repeated_section_skeletons",
        warn=(rs_max > t_rs["max_consecutive"]),
        value={
            "max_consecutive": rs_max,
            "repeated_pairs": rs_pairs,
            "section_count": int(rs.get("section_count", 0)),
            "skeletons": rs.get("skeletons") or [],
        },
        threshold={"max_consecutive": t_rs["max_consecutive"]},
        message=f"max_consecutive={rs_max} (max {t_rs['max_consecutive']}), repeated_pairs={rs_pairs}",
        raw_drivers=rs.get("drivers") or [],
    )

    return {
        "advisory": not strict,
        "strict": strict,
        "thresholds_label": TASTE_THRESHOLDS_LABEL,
        "viewport": str(raw.get("viewport") or "1440x900"),
        "ok": len(warnings) == 0,
        "warning_count": len(warnings),
        "warnings": warnings,
        "signals": signals,
    }


def _capture_viewport(
    chrome: str,
    target_url: str,
    shot: Path,
    profile: Path,
    *,
    label: str,
    width: int,
    height: int,
    budget_ms: int,
    timeout_sec: int,
    hide_scrollbars: bool = False,
    device_scale_factor: float = 1.0,
) -> dict[str, Any]:
    if shot.exists():
        shot.unlink()
    deadline = time.monotonic() + timeout_sec
    cmd = [
        chrome,
        "--headless=new",
        "--remote-debugging-port=0",
        "--enable-webgl",
        "--ignore-gpu-blocklist",
        "--no-first-run",
        "--no-default-browser-check",
        f"--user-data-dir={profile}",
        f"--window-size={width},{height}",
    ]
    if hide_scrollbars:
        cmd.append("--hide-scrollbars")
    cmd.append("about:blank")
    console_errors: list[str] = []
    http_errors: list[str] = []
    failed_resources: list[str] = []
    dom_errors: list[str] = []
    taste_raw: dict[str, Any] | None = None
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    cdp: _CDPClient | None = None
    try:
        port = _wait_devtools_port(proc, profile, deadline)
        ws_url = _find_page_ws(port, deadline)
        cdp = _CDPClient(ws_url, deadline)
        cdp.call("Page.enable", {}, deadline)
        cdp.call("Runtime.enable", {}, deadline)
        cdp.call("Network.enable", {}, deadline)
        cdp.call("Log.enable", {}, deadline)
        cdp.call(
            "Emulation.setDeviceMetricsOverride",
            {
                "width": width,
                "height": height,
                "deviceScaleFactor": device_scale_factor,
                "mobile": label == "mobile",
            },
            deadline,
        )
        if hide_scrollbars:
            cdp.call("Emulation.setScrollbarsHidden", {"hidden": True}, deadline)
        nav = cdp.call("Page.navigate", {"url": target_url}, deadline)
        if nav.get("errorText"):
            http_errors.append(f"[{label}] navigation failed: {nav['errorText']}")
        main_frame_id = nav.get("frameId")
        cdp.wait_for_event("Page.loadEventFired", deadline)
        settle_sec = min(max(budget_ms, 0) / 1000.0, 1.0)
        cdp.drain(settle_sec, deadline)

        req_urls: dict[str, str] = {}
        req_types: dict[str, str] = {}
        for ev in cdp.events:
            m = ev.get("method")
            p = ev.get("params") or {}
            if m == "Network.requestWillBeSent":
                rid = str(p.get("requestId", ""))
                req_urls[rid] = str((p.get("request") or {}).get("url", ""))
                req_types[rid] = str(p.get("type", ""))
            elif m == "Runtime.exceptionThrown":
                details = p.get("exceptionDetails") or {}
                exc_obj = details.get("exception") or {}
                desc = exc_obj.get("description") or details.get("text") or "Uncaught exception"
                console_errors.append(f"[{label}] exception: {str(desc).splitlines()[0]}")
            elif m == "Runtime.consoleAPICalled" and p.get("type") == "error":
                msg = _format_console_args(p.get("args") or [])
                console_errors.append(f"[{label}] console.error: {msg}")
            elif m == "Log.entryAdded":
                entry = p.get("entry") or {}
                if entry.get("level") == "error":
                    url = str(entry.get("url") or "")
                    if not _is_favicon_url(url):
                        text = str(entry.get("text") or "browser error")
                        console_errors.append(f"[{label}] log.error: {text}")
            elif m == "Network.responseReceived":
                resp = p.get("response") or {}
                status = int(resp.get("status") or 0)
                url = str(resp.get("url") or "")
                rtype = str(p.get("type") or "")
                if status >= 400:
                    if rtype == "Document" and p.get("frameId") == main_frame_id:
                        http_errors.append(f"[{label}] HTTP {status} for {url}")
                    elif not _is_favicon_url(url):
                        failed_resources.append(f"[{label}] HTTP {status} ({rtype or 'resource'}): {url}")
            elif m == "Network.loadingFailed":
                if p.get("canceled"):
                    continue
                rid = str(p.get("requestId", ""))
                url = req_urls.get(rid, "")
                rtype = str(p.get("type") or req_types.get(rid, ""))
                if not _is_favicon_url(url):
                    err = str(p.get("errorText") or "loadingFailed")
                    if rtype == "Document":
                        http_errors.append(f"[{label}] document load failed: {err} ({url})")
                    else:
                        failed_resources.append(f"[{label}] failed resource ({rtype or 'resource'}): {err} ({url})")

        dom_eval = cdp.call(
            "Runtime.evaluate",
            {"expression": DOM_CHECK_JS, "returnByValue": True},
            deadline,
        )
        dom_val = (dom_eval.get("result") or {}).get("value") or {}
        if isinstance(dom_val, dict):
            if dom_val.get("empty"):
                dom_errors.append(f"[{label}] empty DOM (no visible text or rendered media)")
            for src in dom_val.get("broken_images") or []:
                entry_msg = f"[{label}] broken image: {src}"
                if entry_msg not in failed_resources:
                    failed_resources.append(entry_msg)

        if label == "desktop":
            try:
                taste_eval = cdp.call(
                    "Runtime.evaluate",
                    {"expression": TASTE_SIGNALS_JS, "returnByValue": True},
                    deadline,
                )
                val = (taste_eval.get("result") or {}).get("value")
                if isinstance(val, dict):
                    taste_raw = val
            except Exception:  # noqa: BLE001
                taste_raw = None

        snap = cdp.call("Page.captureScreenshot", {"format": "png"}, deadline)
        data = snap.get("data")
        if data:
            shot.write_bytes(base64.b64decode(data))
        else:
            console_errors.append(f"[{label}] screenshot capture returned empty data")
    except (TimeoutError, subprocess.TimeoutExpired):
        console_errors.append(f"[{label}] chromium timed out after {timeout_sec}s")
    except Exception as exc:  # noqa: BLE001
        console_errors.append(f"[{label}] chromium capture error: {exc}")
    finally:
        if cdp is not None:
            cdp.close()
        _stop_proc(proc)

    shot_ok = shot.is_file() and shot.stat().st_size > 0
    if not shot_ok:
        console_errors.append(f"[{label}] screenshot missing")
    return {
        "screenshot": str(shot) if shot_ok else None,
        "console_errors": console_errors,
        "http_errors": http_errors,
        "failed_resources": failed_resources,
        "dom_errors": dom_errors,
        "taste_raw": taste_raw,
    }


def capture_screenshots(
    chrome: str,
    target_url: str,
    out_dir: Path,
    *,
    budget_ms: int = 3000,
    timeout_sec: int = 30,
    hide_scrollbars: bool = False,
    device_scale_factor: float = 1.0,
    desktop_size: tuple[int, int] = (1440, 900),
) -> dict[str, Any]:
    """Capture desktop and mobile PNGs via CDP in isolated profiles."""
    out_dir.mkdir(parents=True, exist_ok=True)
    viewports = [("desktop", desktop_size[0], desktop_size[1]), ("mobile", 390, 844)]
    screenshots: dict[str, str] = {}
    console_errors: list[str] = []
    http_errors: list[str] = []
    failed_resources: list[str] = []
    dom_errors: list[str] = []
    taste_raw: dict[str, Any] | None = None

    with tempfile.TemporaryDirectory(prefix="design-brain-chrome-", ignore_cleanup_errors=True) as tmp:
        for label, width, height in viewports:
            shot = out_dir / f"{label}-{width}x{height}.png"
            profile = Path(tmp) / label
            res = _capture_viewport(
                chrome,
                target_url,
                shot,
                profile,
                label=label,
                width=width,
                height=height,
                budget_ms=budget_ms,
                timeout_sec=timeout_sec,
                hide_scrollbars=hide_scrollbars,
                device_scale_factor=device_scale_factor,
            )
            if res["screenshot"]:
                screenshots[label] = res["screenshot"]
            if label == "desktop" and res.get("taste_raw") is not None:
                taste_raw = res["taste_raw"]
            console_errors.extend(res["console_errors"])
            http_errors.extend(res["http_errors"])
            failed_resources.extend(res["failed_resources"])
            dom_errors.extend(res["dom_errors"])

    return {
        "screenshots": screenshots,
        "console_errors": console_errors,
        "http_errors": http_errors,
        "failed_resources": failed_resources,
        "dom_errors": dom_errors,
        "_taste_raw": taste_raw,
        "ok": (
            len(screenshots) == 2
            and not console_errors
            and not http_errors
            and not failed_resources
            and not dom_errors
        ),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Run Design Brain headless Chromium screenshot, advisory taste signal, and source hygiene gate."
    )
    parser.add_argument("target", help="URL (http/https/file), local HTML file, or built dist/ directory")
    parser.add_argument("--out", default="ui-verify-out", help="Directory for desktop/mobile PNG screenshots")
    parser.add_argument("--src", help="Optional source directory to scan for em/en dashes and raw <svg>")
    parser.add_argument(
        "--allow-svg",
        action="store_true",
        help="Skip inline <svg> clipart checks during --src scan (small <=48x48 icons, simple wordmarks, and role='img' data charts are already allowed by default)",
    )
    parser.add_argument(
        "--strict-taste",
        action="store_true",
        help="Fail the gate (exit 1) when any advisory taste signal warning triggers",
    )
    parser.add_argument(
        "--hide-scrollbars",
        action="store_true",
        help="Hide browser scrollbars during Chromium capture (used by blind critic packs)",
    )
    parser.add_argument("--budget-ms", type=int, default=3000, help="Post-load settle budget in ms (capped at 1000ms)")
    parser.add_argument("--timeout", type=int, default=30, help="Per-viewport Chromium timeout in seconds")
    parser.add_argument("--json", action="store_true", help="Emit machine-readable JSON output")
    args = parser.parse_args(argv)

    chrome = find_chromium()
    if not chrome:
        print("ERROR: No Chromium/Chrome binary found on PATH or in ~/.cache/ms-playwright.", file=sys.stderr)
        return 2

    server = None
    target_url = args.target
    local_src_root: Path | None = None
    if not re.match(r"^(https?|file)://", target_url):
        local_path = Path(target_url).expanduser().resolve()
        if local_path.is_dir():
            server, port = _start_static_server(local_path)
            target_url = f"http://127.0.0.1:{port}/"
            local_src_root = local_path
        elif local_path.is_file():
            target_url = local_path.as_uri()
            local_src_root = local_path
        else:
            print(f"ERROR: Target not found: {args.target}", file=sys.stderr)
            return 2

    try:
        render_res = capture_screenshots(
            chrome,
            target_url,
            Path(args.out).expanduser().resolve(),
            budget_ms=args.budget_ms,
            timeout_sec=args.timeout,
            hide_scrollbars=args.hide_scrollbars,
        )
    finally:
        if server is not None:
            server.shutdown()
            server.server_close()

    taste_raw = render_res.pop("_taste_raw", None)
    src_path = Path(args.src).expanduser().resolve() if args.src else None

    hygiene_res = None
    if src_path is not None:
        hygiene_res = scan_source_hygiene(src_path, allow_svg=args.allow_svg)

    taste_res = evaluate_taste_signals(
        taste_raw,
        src_root=src_path or local_src_root,
        strict=args.strict_taste,
    )

    taste_ok = taste_res is None or bool(taste_res["ok"])
    overall_ok = (
        bool(render_res["ok"])
        and (hygiene_res is None or bool(hygiene_res["ok"]))
        and (not args.strict_taste or taste_ok)
    )
    report = {
        "ok": overall_ok,
        "target": args.target,
        "chrome": chrome,
        "render": render_res,
        "hygiene": hygiene_res,
        "taste_signals": taste_res,
    }

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(f"UI Verify: {'PASS' if overall_ok else 'FAIL'}")
        for label, path in render_res["screenshots"].items():
            print(f"  screenshot[{label}]: {path}")
        for key in ("console_errors", "http_errors", "failed_resources", "dom_errors"):
            if render_res[key]:
                print(f"  {key}:", render_res[key])
        if hygiene_res is not None:
            print(
                f"  hygiene: files={hygiene_res['files_scanned']} "
                f"em={len(hygiene_res['em_dash_files'])} "
                f"en={len(hygiene_res['en_dash_files'])} "
                f"raw_svg={len(hygiene_res['raw_svg_files'])}"
            )
            for key in ("em_dash_files", "en_dash_files", "raw_svg_files"):
                if hygiene_res[key]:
                    print(f"    {key}: {', '.join(hygiene_res[key])}")
        if taste_res is not None:
            mode = "strict" if args.strict_taste else "advisory"
            print(
                f"  taste_signals ({mode}, {taste_res['thresholds_label']}): "
                f"{taste_res['warning_count']} warnings"
            )
            for name, sig in taste_res["signals"].items():
                if sig["status"] == "warn":
                    drv_bits = []
                    for d in (sig.get("drivers") or [])[:3]:
                        src_bit = f" ({d['source']})" if d.get("source") else ""
                        drv_bits.append(f"{d['selector']}{src_bit}")
                    drv_txt = f" [{', '.join(drv_bits)}]" if drv_bits else ""
                    print(f"    [WARN] {name}: {sig['message']}{drv_txt}")
    return 0 if overall_ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
