#!/usr/bin/env python3
"""QuickAgent Cloud Server Node Bridge (`remote-control-v1`, node_kind='cloud').

Bridges a loopback-only QuickAgent Agent Service (`--cloud`, e.g. 127.0.0.1:41299)
to the local QuickAgent Hub Relay (`127.0.0.1:14201`) under an authorized Hub owner
account, giving mobile clients full real-time server AI control identical to
desktop Remote mode, plus server project workspace management under WORKSPACE_ROOT.

Environment variables:
  QA_AGENT_URL       Default: http://127.0.0.1:41299
  QA_HUB_URL         Default: http://127.0.0.1:14201
  QA_HUB_TOKEN_FILE  Path to file containing the Hub bearer token (chmod 600)
  QA_WORKSPACE_ROOT  Default: /yunpan/workspace
  QA_NODE_ID         Default: cloud-server
  QA_NODE_NAME       Default: 云端服务器
"""

from __future__ import annotations

import json
import os
import re
import socket
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any


AGENT_URL = os.environ.get("QA_AGENT_URL", "http://127.0.0.1:41299").rstrip("/")
HUB_URL = os.environ.get("QA_HUB_URL", "http://127.0.0.1:14201").rstrip("/")
TOKEN_FILE = os.environ.get("QA_HUB_TOKEN_FILE", "/opt/quickagent-hub/cloud-node.token")
WORKSPACE_ROOT = Path(os.environ.get("QA_WORKSPACE_ROOT", "/yunpan/workspace")).resolve()
NODE_ID = os.environ.get("QA_NODE_ID", f"cloud-{socket.gethostname()}").strip()
NODE_NAME = os.environ.get("QA_NODE_NAME", f"云端服务器 · {socket.gethostname()}").strip()

SKIP_DIRS = {
    ".git",
    "target",
    "node_modules",
    "__pycache__",
    ".dart_tool",
    "build",
    ".venv",
    "venv",
    ".idea",
}


def http_json(
    method: str,
    url: str,
    body: Any | None = None,
    token: str | None = None,
    timeout: float = 10.0,
) -> tuple[int, Any]:
    data = None
    headers = {"Accept": "application/json"}
    if body is not None:
        data = json.dumps(body, ensure_ascii=False).encode("utf-8")
        headers["Content-Type"] = "application/json"
    if token:
        headers["Authorization"] = f"Bearer {token}"
    req = urllib.request.Request(url, data=data, headers=headers, method=method)
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    try:
        with opener.open(req, timeout=timeout) as resp:
            raw = resp.read()
            if not raw:
                return resp.status, {}
            try:
                return resp.status, json.loads(raw.decode("utf-8", errors="replace"))
            except Exception:
                return resp.status, {"raw": raw.decode("utf-8", errors="replace")}
    except urllib.error.HTTPError as e:
        raw = e.read()
        try:
            parsed = json.loads(raw.decode("utf-8", errors="replace"))
        except Exception:
            parsed = {"error": raw.decode("utf-8", errors="replace") or str(e)}
        return e.code, parsed


def truncate_str(s: str, limit: int) -> str:
    if len(s) <= limit:
        return s
    return s[:limit] + "…"


def sanitize_workspace_name(name: str) -> str:
    clean = name.strip()
    if not clean or len(clean) > 64:
        raise ValueError("项目文件夹名长度需在 1–64 个字符之间")
    if clean in (".", "..") or "/" in clean or "\\" in clean or "\x00" in clean:
        raise ValueError("项目名不能包含路径分隔符或特殊符号")
    if not re.match(r"^[A-Za-z0-9_\-\.\u4e00-\u9fff ]+$", clean):
        raise ValueError("项目名仅支持中英文、数字、空格、点、下划线和连字符")
    return clean


def list_workspaces(root: Path) -> list[dict[str, Any]]:
    root.mkdir(parents=True, exist_ok=True)
    items: list[dict[str, Any]] = []
    try:
        for entry in sorted(root.iterdir(), key=lambda p: p.name.lower()):
            if not entry.is_dir() or entry.name.startswith(".") or entry.name == "logs":
                continue
            try:
                st = entry.stat()
                mtime = int(st.st_mtime * 1000)
            except OSError:
                mtime = 0
            items.append(
                {
                    "name": entry.name,
                    "path": str(entry),
                    "is_git": (entry / ".git").exists(),
                    "updated_ms": mtime,
                }
            )
    except OSError:
        pass
    if not items:
        default_dir = root / "default"
        default_dir.mkdir(parents=True, exist_ok=True)
        items.append(
            {
                "name": "default",
                "path": str(default_dir),
                "is_git": False,
                "updated_ms": int(time.time() * 1000),
            }
        )
    return items


def collect_workspace_diff(ws_path: Path) -> dict[str, Any]:
    if not (ws_path / ".git").exists():
        return {"files": []}
    try:
        res = subprocess.run(
            ["git", "status", "--porcelain=v1"],
            cwd=str(ws_path),
            capture_output=True,
            text=True,
            timeout=6,
        )
    except Exception:
        return {"files": []}
    files = []
    for line in res.stdout.splitlines():
        if len(line) < 4:
            continue
        rel = line[3:].strip().strip('"')
        if " -> " in rel:
            rel = rel.split(" -> ", 1)[1].strip()
        diff_res = subprocess.run(
            ["git", "diff", "--unified=3", "--", rel],
            cwd=str(ws_path),
            capture_output=True,
            text=True,
            timeout=6,
        )
        diff_text = diff_res.stdout
        if not diff_text and line.startswith("??"):
            p = (ws_path / rel).resolve()
            if p.is_file() and str(p).startswith(str(ws_path.resolve())):
                try:
                    raw_lines = p.read_text(encoding="utf-8", errors="replace").splitlines()[:120]
                    diff_lines = [
                        {"kind": "header", "line_no": "", "text": f"@@ 新文件 {rel} @@"}
                    ] + [
                        {"kind": "add", "line_no": str(i + 1), "text": ln}
                        for i, ln in enumerate(raw_lines)
                    ]
                    files.append(
                        {
                            "path": rel.replace("\\", "/"),
                            "additions": len(raw_lines),
                            "deletions": 0,
                            "diff_lines": diff_lines,
                        }
                    )
                except Exception:
                    pass
            continue
        adds = 0
        dels = 0
        diff_lines = []
        old_no = 0
        new_no = 0
        for dln in diff_text.splitlines():
            if dln.startswith(("diff --git", "index ", "--- ", "+++ ")):
                continue
            if dln.startswith("@@"):
                m = re.search(r"-(\d+)(?:,\d+)? \+(\d+)", dln)
                if m:
                    old_no = int(m.group(1))
                    new_no = int(m.group(2))
                diff_lines.append({"kind": "header", "line_no": "", "text": dln})
            elif dln.startswith("+"):
                adds += 1
                diff_lines.append({"kind": "add", "line_no": str(new_no), "text": dln[1:]})
                new_no += 1
            elif dln.startswith("-"):
                dels += 1
                diff_lines.append({"kind": "del", "line_no": str(old_no), "text": dln[1:]})
                old_no += 1
            else:
                diff_lines.append(
                    {"kind": "context", "line_no": str(new_no), "text": dln[1:] if dln.startswith(" ") else dln}
                )
                old_no += 1
                new_no += 1
        files.append(
            {
                "path": rel.replace("\\", "/"),
                "additions": adds,
                "deletions": dels,
                "diff_lines": diff_lines[:300],
            }
        )
    return {"files": files[:40]}


def list_workspace_files(ws_path: Path, query: str) -> dict[str, Any]:
    q = query.strip().lower()
    out: list[str] = []
    root_resolved = ws_path.resolve()
    for dirpath, dirnames, filenames in os.walk(root_resolved):
        dirnames[:] = [d for d in sorted(dirnames) if d not in SKIP_DIRS]
        for fname in sorted(filenames):
            full = Path(dirpath) / fname
            try:
                rel = full.relative_to(root_resolved).as_posix()
            except ValueError:
                continue
            if q and q not in rel.lower():
                continue
            out.append(rel)
            if len(out) >= 200:
                return {"files": out}
    return {"files": out}


def read_workspace_file(ws_path: Path, rel_path: str) -> dict[str, Any]:
    clean = rel_path.replace("\\", "/").lstrip("/")
    if not clean or ".." in clean.split("/"):
        raise ValueError("非法文件路径")
    root_resolved = ws_path.resolve()
    target = (root_resolved / clean).resolve()
    if not str(target).startswith(str(root_resolved)) or not target.is_file():
        raise ValueError("文件不存在或超出工作区边界")
    raw = target.read_bytes()[:256 * 1024]
    if b"\x00" in raw:
        raise ValueError("二进制文件不支持直接文本预览")
    lines = raw.decode("utf-8", errors="replace").splitlines()[:500]
    return {"path": clean, "lines": lines}


def extract_content_text(val: Any) -> str:
    """Extract plain/markdown text from string or structured content part list.

    Matches desktop-iced (`qa-iced-kernel::AgentEventItem::message_text`),
    ignoring `reasoning`/`thinking` parts and never stringifying raw dicts.
    """
    if isinstance(val, str):
        return val
    if isinstance(val, list):
        parts: list[str] = []
        for item in val:
            if isinstance(item, str):
                parts.append(item)
            elif isinstance(item, dict):
                ptype = str(item.get("type") or "")
                if ptype in ("reasoning", "thinking"):
                    continue
                t = item.get("text")
                if isinstance(t, str):
                    parts.append(t)
        return "".join(parts)
    if isinstance(val, dict):
        if "content" in val:
            return extract_content_text(val.get("content"))
        if isinstance(val.get("text"), str):
            return val["text"]
    return ""


def extract_message_text(data: dict[str, Any]) -> str:
    msg = data.get("message")
    if msg is not None:
        from_msg = extract_content_text(msg)
        if from_msg.strip():
            return from_msg
    for key in ("text", "prompt", "content"):
        raw = data.get(key)
        if raw is not None:
            extracted = extract_content_text(raw)
            if extracted.strip():
                return extracted
    return ""


def extract_tool_result_text(data: dict[str, Any]) -> str:
    for key in ("output", "result", "preview", "error"):
        val = data.get(key)
        if val is not None:
            if isinstance(val, str) and val.strip():
                return val
            if isinstance(val, (dict, list)) and val:
                return json.dumps(val, ensure_ascii=False)
    msg = data.get("message")
    if isinstance(msg, dict):
        txt = extract_content_text(msg.get("content"))
        if txt.strip():
            return txt
    meta = data.get("meta")
    if isinstance(meta, dict) and meta.get("result") is not None:
        res = meta["result"]
        return res if isinstance(res, str) else json.dumps(res, ensure_ascii=False)
    return ""


def normalize_permission_mode(mode: str) -> str:
    m = mode.strip().lower()
    mapping = {
        "ask": "ask",
        "auto_project": "workspace_write",
        "workspace_write": "workspace_write",
        "workspace": "workspace_write",
        "auto_review": "auto_review",
        "full_auto": "full_access",
        "full_access": "full_access",
        "full": "full_access",
        "read_only": "read_only",
    }
    return mapping.get(m, "ask")


def parse_events_to_snapshot(events: list[dict[str, Any]]) -> tuple[list[dict[str, Any]], list[dict[str, Any]], dict[str, Any] | None]:
    blocks: list[dict[str, Any]] = []
    plan_steps: list[dict[str, Any]] = []
    decided_calls: dict[str, int] = {}
    tool_index_by_call: dict[str, int] = {}
    pending_approvals: list[tuple[int, dict[str, Any]]] = []

    for ev in events:
        et = str(ev.get("event_type") or ev.get("type") or "")
        seq = int(ev.get("seq") or 0)
        data = ev.get("data") if isinstance(ev.get("data"), dict) else {}
        if et == "approval/decision":
            cid = str(data.get("call_id") or data.get("callId") or "")
            if cid:
                decided_calls[cid] = max(decided_calls.get(cid, 0), seq)

    for ev in events:
        et = str(ev.get("event_type") or ev.get("type") or "")
        seq = int(ev.get("seq") or 0)
        data = ev.get("data") if isinstance(ev.get("data"), dict) else {}

        if et in ("user", "user/message", "user/interjection"):
            txt = extract_message_text(data).strip()
            if txt:
                blocks.append(
                    {
                        "role": "user",
                        "label": "插话" if et == "user/interjection" else "用户",
                        "text": truncate_str(txt, 4000),
                        "status": "",
                        "streaming": False,
                    }
                )
            if et != "user/interjection":
                plan_steps = []
        elif et == "turn/start":
            plan_steps = []
        elif et in ("plan/updated", "task/plan"):
            raw_steps = data.get("steps")
            if raw_steps is None and isinstance(data.get("plan"), dict):
                raw_steps = data["plan"].get("steps")
            if isinstance(raw_steps, list):
                plan_steps = [
                    {
                        "title": str(s.get("title") or s.get("step") or s.get("label") or ""),
                        "status": str(s.get("status") or "pending"),
                        "note": str(s.get("note") or ""),
                    }
                    for s in raw_steps
                    if isinstance(s, dict) and str(s.get("title") or s.get("step") or s.get("label") or "").strip()
                ]
        elif et == "assistant/delta":
            if data.get("reset") is True:
                if blocks and blocks[-1]["role"] == "assistant" and blocks[-1]["streaming"]:
                    blocks.pop()
                continue
            channel_is_reasoning = data.get("channel") == "reasoning"
            explicit_text = data.get("text") if isinstance(data.get("text"), str) else ""
            raw_delta = data.get("delta") if isinstance(data.get("delta"), str) else ""
            delta = explicit_text or ("" if channel_is_reasoning else raw_delta)
            if delta:
                if blocks and blocks[-1]["role"] == "assistant" and blocks[-1]["streaming"]:
                    blocks[-1]["text"] = truncate_str(blocks[-1]["text"] + delta, 12000)
                else:
                    blocks.append(
                        {
                            "role": "assistant",
                            "label": "QuickAgent Cloud",
                            "text": truncate_str(delta, 12000),
                            "status": "streaming",
                            "streaming": True,
                        }
                    )
        elif et in ("assistant", "assistant/message"):
            txt = extract_message_text(data).strip()
            if txt:
                if blocks and blocks[-1]["role"] == "assistant" and blocks[-1]["streaming"]:
                    blocks[-1]["text"] = truncate_str(txt, 12000)
                    blocks[-1]["status"] = "done"
                    blocks[-1]["streaming"] = False
                else:
                    blocks.append(
                        {
                            "role": "assistant",
                            "label": "QuickAgent Cloud",
                            "text": truncate_str(txt, 12000),
                            "status": "done",
                            "streaming": False,
                        }
                    )
        elif et in ("tool/call", "tool_call", "call/start"):
            if blocks and blocks[-1]["role"] == "assistant" and blocks[-1]["streaming"]:
                blocks[-1]["streaming"] = False
                blocks[-1]["status"] = "done"
            call_id = str(data.get("callId") or data.get("call_id") or data.get("id") or "")
            name = str(data.get("name") or data.get("tool") or "tool")
            args = data.get("input") if data.get("input") is not None else (data.get("arguments") or data.get("args") or "")
            if isinstance(args, (dict, list)):
                args_str = json.dumps(args, ensure_ascii=False)
            else:
                args_str = str(args)
            idx = len(blocks)
            blocks.append(
                {
                    "role": "tool",
                    "label": truncate_str(name, 80),
                    "text": truncate_str(args_str, 500),
                    "status": "running",
                    "streaming": True,
                }
            )
            if call_id:
                tool_index_by_call[call_id] = idx
        elif et in ("tool/result", "tool_result", "call/end"):
            msg_obj = data.get("message") if isinstance(data.get("message"), dict) else {}
            src_obj = msg_obj.get("source") if isinstance(msg_obj.get("source"), dict) else {}
            call_id = str(
                src_obj.get("callId")
                or src_obj.get("call_id")
                or msg_obj.get("toolCallId")
                or msg_obj.get("tool_call_id")
                or data.get("callId")
                or data.get("call_id")
                or data.get("id")
                or ""
            )
            name = str(data.get("name") or data.get("tool") or msg_obj.get("toolName") or "tool")
            is_err = (
                msg_obj.get("isError") is True
                or msg_obj.get("is_error") is True
                or data.get("error") is not None
                or data.get("isError") is True
                or data.get("is_error") is True
                or data.get("ok") is False
            )
            out_str = extract_tool_result_text(data)
            updated = False
            if call_id and call_id in tool_index_by_call:
                b = blocks[tool_index_by_call[call_id]]
                b["status"] = "error" if is_err else "done"
                b["streaming"] = False
                if out_str.strip():
                    b["text"] = truncate_str(out_str, 600)
                updated = True
            if not updated:
                for b in reversed(blocks):
                    if b["role"] == "tool" and b["status"] == "running" and (not name or b["label"] == truncate_str(name, 80)):
                        b["status"] = "error" if is_err else "done"
                        b["streaming"] = False
                        if out_str.strip():
                            b["text"] = truncate_str(out_str, 600)
                        updated = True
                        break
            if not updated and out_str.strip():
                blocks.append(
                    {
                        "role": "tool",
                        "label": truncate_str(name, 80),
                        "text": truncate_str(out_str, 600),
                        "status": "error" if is_err else "done",
                        "streaming": False,
                    }
                )
        elif et in ("task/error", "error", "turn/error"):
            err_msg = str(data.get("error") or data.get("message") or data.get("detail") or "云端执行异常").strip()
            blocks.append(
                {
                    "role": "error",
                    "label": "云端执行异常",
                    "text": truncate_str(err_msg, 1500),
                    "status": "error",
                    "streaming": False,
                }
            )
        elif et in ("turn/end", "turn/done", "task/done", "task/completed"):
            for b in blocks:
                if b["streaming"]:
                    b["streaming"] = False
                    if b["status"] == "streaming":
                        b["status"] = "done"
        elif et == "approval/request":
            cid = str(data.get("call_id") or data.get("callId") or "")
            if cid and decided_calls.get(cid, -1) < seq:
                tool = str(data.get("tool") or "tool")
                raw_args = data.get("arguments") or ""
                summary = ""
                try:
                    pa = json.loads(raw_args) if isinstance(raw_args, str) else raw_args
                    if isinstance(pa, dict):
                        summary = str(
                            pa.get("cmd")
                            or pa.get("command")
                            or pa.get("program")
                            or pa.get("path")
                            or pa.get("url")
                            or ""
                        )
                except Exception:
                    pass
                if not summary:
                    summary = truncate_str(str(raw_args), 240)
                pending_approvals.append(
                    (
                        seq,
                        {
                            "call_id": cid,
                            "seq": seq,
                            "tool": tool,
                            "command": summary,
                            "reason": str(data.get("review_reason") or ""),
                            "once_only": bool(data.get("once_only", False)),
                            "allow_project": isinstance(data.get("project"), str),
                        },
                    )
                )

    if len(blocks) > 200:
        blocks = blocks[-200:]
    pending = pending_approvals[0][1] if pending_approvals else None
    return blocks, plan_steps, pending


class CloudNodeBridge:
    def __init__(self) -> None:
        self.token = Path(TOKEN_FILE).read_text(encoding="utf-8").strip()
        WORKSPACE_ROOT.mkdir(parents=True, exist_ok=True)
        ws_list = list_workspaces(WORKSPACE_ROOT)
        self.active_workspace: Path = Path(ws_list[0]["path"])
        self.active_task_id: str = ""
        self.selected_model: str = ""
        self.selected_provider: str = ""
        self.permission_mode: str = "ask"
        self.cached_models: list[dict[str, str]] = []
        self.last_models_fetch: float = 0.0

    def refresh_models_if_needed(self) -> None:
        now = time.time()
        if self.cached_models and now - self.last_models_fetch < 20.0:
            return
        code, data = http_json("GET", f"{AGENT_URL}/agent/settings/data", timeout=5.0)
        if code != 200 or not isinstance(data, dict):
            return
        self.last_models_fetch = now
        models: list[dict[str, str]] = []
        providers = data.get("providers") or []
        if isinstance(providers, list):
            for prov in providers:
                if not isinstance(prov, dict):
                    continue
                pid = str(prov.get("id") or prov.get("provider_id") or "")
                pname = str(prov.get("name") or pid)
                pmodels = prov.get("models") or []
                if isinstance(pmodels, list):
                    for m in pmodels:
                        if isinstance(m, dict):
                            mid = str(m.get("id") or m.get("model_id") or m.get("name") or "").strip()
                        else:
                            mid = str(m).strip()
                        if mid:
                            models.append(
                                {
                                    "provider_id": pid,
                                    "provider_name": pname,
                                    "model_id": mid,
                                }
                            )
        if not models and isinstance(data.get("models"), list):
            for m in data["models"]:
                if isinstance(m, dict):
                    mid = str(m.get("model_id") or m.get("id") or "").strip()
                    pid = str(m.get("provider_id") or "").strip()
                    pname = str(m.get("provider_name") or pid).strip()
                    if mid:
                        models.append({"provider_id": pid, "provider_name": pname, "model_id": mid})
        if models:
            self.cached_models = models
        if not self.selected_model:
            orch = data.get("orchestrator") if isinstance(data.get("orchestrator"), dict) else {}
            m = str(orch.get("model") or data.get("orchestrator_model") or "").strip()
            p = str(orch.get("provider") or data.get("orchestrator_provider") or "").strip()
            if not m and models:
                m = models[0]["model_id"]
                p = models[0]["provider_id"]
            self.selected_model = m
            self.selected_provider = p

    def list_tasks(self) -> list[dict[str, Any]]:
        code, data = http_json("GET", f"{AGENT_URL}/agent/tasks?limit=30", timeout=5.0)
        if code != 200 or not isinstance(data, dict):
            return []
        tasks = data.get("tasks")
        if not isinstance(tasks, list):
            return []
        out = []
        for t in tasks:
            if not isinstance(t, dict):
                continue
            tid = str(t.get("task_id") or "")
            if not tid or tid.startswith(("task_archivist_", "archivist_")):
                continue
            title = str(t.get("title") or "").strip()
            if title in ("Blueprint Archivist", "Archivist"):
                continue
            if not title:
                prompt = str(t.get("prompt") or "").strip()
                title = prompt[:60] if prompt else "未命名云端会话"
            ws_raw = str(t.get("workspace") or "")
            ws_name = Path(ws_raw).name if ws_raw else self.active_workspace.name
            out.append(
                {
                    "task_id": tid,
                    "title": title[:60],
                    "workspace": ws_name,
                    "workspace_path": ws_raw,
                    "model": str(t.get("model") or self.selected_model),
                    "status": str(t.get("status") or "idle"),
                }
            )
        return out

    def build_snapshot(self, wait_ms: int) -> dict[str, Any]:
        self.refresh_models_if_needed()
        workspaces = list_workspaces(WORKSPACE_ROOT)
        if not self.active_workspace.is_dir():
            self.active_workspace = Path(workspaces[0]["path"])
        tasks = self.list_tasks()
        running = False
        blocks: list[dict[str, Any]] = []
        plan: list[dict[str, Any]] = []
        pending_approval = None
        active_model = self.selected_model

        if self.active_task_id:
            matched = next((t for t in tasks if t["task_id"] == self.active_task_id), None)
            if matched:
                running = matched["status"] in ("running", "queued", "pending")
                if matched.get("model"):
                    active_model = matched["model"]
            code, ev_page = http_json(
                "GET",
                f"{AGENT_URL}/agent/tasks/{urllib.parse.quote(self.active_task_id)}/events?limit=240",
                timeout=6.0,
            )
            if code == 200 and isinstance(ev_page, dict):
                raw_events = ev_page.get("events")
                if isinstance(raw_events, list):
                    blocks, plan, pending_approval = parse_events_to_snapshot(raw_events)
                    if pending_approval is not None:
                        pending_approval["task_id"] = self.active_task_id

        return {
            "node_id": NODE_ID,
            "node_kind": "cloud",
            "name": NODE_NAME,
            "os": "linux",
            "workspace": self.active_workspace.name,
            "workspace_path": str(self.active_workspace),
            "workspace_root": str(WORKSPACE_ROOT),
            "workspaces": workspaces,
            "active_task_id": self.active_task_id,
            "running": running,
            "sessions": tasks,
            "blocks": blocks,
            "plan": plan,
            "model": active_model,
            "models": self.cached_models,
            "permission_mode": self.permission_mode,
            "pending_approval": pending_approval,
            "edited_files": [],
            "wait_ms": wait_ms,
        }

    def post_result(self, req_id: str, ok: bool, data: Any, error: str = "") -> None:
        if not req_id:
            return
        http_json(
            "POST",
            f"{HUB_URL}/agent/hub/v2/remote/result",
            {
                "req_id": req_id,
                "ok": ok,
                "data": data if data is not None else {},
                "error": error,
            },
            token=self.token,
            timeout=8.0,
        )

    def handle_command(self, cmd: dict[str, Any]) -> None:
        req_id = str(cmd.get("req_id") or "")
        kind = str(cmd.get("kind") or "")
        payload = cmd.get("payload") if isinstance(cmd.get("payload"), dict) else {}

        try:
            if kind == "send_prompt":
                text = str(payload.get("text") or "").strip()
                interject = bool(payload.get("interject", False))
                perm = normalize_permission_mode(str(payload.get("permission_mode") or self.permission_mode or "ask"))
                self.permission_mode = perm
                req_model = str(payload.get("model") or "").strip()
                if req_model:
                    self.selected_model = req_model
                    matched = next((m for m in self.cached_models if m["model_id"] == req_model), None)
                    if matched:
                        self.selected_provider = matched["provider_id"]
                if not text:
                    return
                if not self.active_task_id:
                    ws_str = str(self.active_workspace)
                    http_json(
                        "POST",
                        f"{AGENT_URL}/agent/workspaces",
                        {"path": ws_str, "title": self.active_workspace.name},
                        timeout=5.0,
                    )
                    code, res = http_json(
                        "POST",
                        f"{AGENT_URL}/agent/sessions",
                        {"kind": "code", "workspace": ws_str},
                        timeout=8.0,
                    )
                    if code < 200 or code >= 300 or not res.get("task_id"):
                        raise RuntimeError(res.get("error") or f"创建云端会话失败 HTTP {code}")
                    self.active_task_id = str(res["task_id"])

                tid_enc = urllib.parse.quote(self.active_task_id)
                req_uuid = f"cloud_{int(time.time() * 1000)}"
                if interject:
                    http_json(
                        "POST",
                        f"{AGENT_URL}/agent/tasks/{tid_enc}/interjections",
                        {"prompt": text, "requestId": req_uuid},
                        timeout=10.0,
                    )
                else:
                    msg_body: dict[str, Any] = {
                        "prompt": text,
                        "requestId": req_uuid,
                        "permission_mode": perm,
                    }
                    if self.selected_model:
                        msg_body["model"] = self.selected_model
                    if self.selected_provider:
                        msg_body["provider"] = self.selected_provider
                    code, res = http_json(
                        "POST",
                        f"{AGENT_URL}/agent/tasks/{tid_enc}/messages",
                        msg_body,
                        timeout=15.0,
                    )
                    if code < 200 or code >= 300:
                        raise RuntimeError(res.get("error") or f"云端发送失败 HTTP {code}")

            elif kind == "stop":
                if self.active_task_id:
                    tid_enc = urllib.parse.quote(self.active_task_id)
                    http_json("DELETE", f"{AGENT_URL}/agent/tasks/{tid_enc}", timeout=6.0)

            elif kind == "switch_session":
                tid = str(payload.get("task_id") or "").strip()
                if tid:
                    self.active_task_id = tid
                    code, tdata = http_json(
                        "GET",
                        f"{AGENT_URL}/agent/tasks/{urllib.parse.quote(tid)}",
                        timeout=5.0,
                    )
                    if code == 200 and isinstance(tdata, dict):
                        ws_raw = str(tdata.get("workspace") or "").strip()
                        if ws_raw and Path(ws_raw).is_dir():
                            self.active_workspace = Path(ws_raw).resolve()

            elif kind == "new_session":
                self.active_task_id = ""

            elif kind == "set_model":
                model = str(payload.get("model") or "").strip()
                prov = str(payload.get("provider") or "").strip()
                if model:
                    if not prov:
                        matched = next((m for m in self.cached_models if m["model_id"] == model), None)
                        if matched:
                            prov = matched["provider_id"]
                    self.selected_model = model
                    self.selected_provider = prov
                    if self.active_task_id:
                        patch: dict[str, Any] = {"model": model}
                        if prov:
                            patch["provider"] = prov
                        http_json(
                            "PATCH",
                            f"{AGENT_URL}/agent/tasks/{urllib.parse.quote(self.active_task_id)}",
                            patch,
                            timeout=5.0,
                        )

            elif kind == "set_permission":
                mode = normalize_permission_mode(str(payload.get("mode") or "ask"))
                self.permission_mode = mode
                if self.active_task_id:
                    http_json(
                        "PATCH",
                        f"{AGENT_URL}/agent/tasks/{urllib.parse.quote(self.active_task_id)}",
                        {"permission_mode": mode},
                        timeout=5.0,
                    )

            elif kind == "decide_approval":
                cid = str(payload.get("call_id") or "").strip()
                decision = str(payload.get("decision") or "deny").strip()
                if self.active_task_id and cid:
                    http_json(
                        "POST",
                        f"{AGENT_URL}/agent/tasks/{urllib.parse.quote(self.active_task_id)}/approvals",
                        {"call_id": cid, "decision": decision},
                        timeout=6.0,
                    )

            elif kind == "list_workspaces":
                self.post_result(
                    req_id,
                    True,
                    {
                        "root": str(WORKSPACE_ROOT),
                        "active": self.active_workspace.name,
                        "workspaces": list_workspaces(WORKSPACE_ROOT),
                    },
                )

            elif kind == "create_workspace":
                name = sanitize_workspace_name(str(payload.get("name") or ""))
                init_git = bool(payload.get("init_git", False))
                target = (WORKSPACE_ROOT / name).resolve()
                if not str(target).startswith(str(WORKSPACE_ROOT)):
                    raise ValueError("工作区路径越界")
                target.mkdir(parents=True, exist_ok=True)
                if init_git and not (target / ".git").exists():
                    subprocess.run(["git", "init"], cwd=str(target), capture_output=True, timeout=6)
                http_json(
                    "POST",
                    f"{AGENT_URL}/agent/workspaces",
                    {"path": str(target), "title": name},
                    timeout=5.0,
                )
                self.active_workspace = target
                self.active_task_id = ""
                self.post_result(
                    req_id,
                    True,
                    {
                        "name": name,
                        "path": str(target),
                        "workspaces": list_workspaces(WORKSPACE_ROOT),
                    },
                )

            elif kind == "switch_workspace":
                name = sanitize_workspace_name(str(payload.get("name") or ""))
                target = (WORKSPACE_ROOT / name).resolve()
                if not str(target).startswith(str(WORKSPACE_ROOT)) or not target.is_dir():
                    raise ValueError("目标云端工作区不存在")
                self.active_workspace = target
                self.active_task_id = ""
                self.post_result(
                    req_id,
                    True,
                    {
                        "name": name,
                        "path": str(target),
                        "workspaces": list_workspaces(WORKSPACE_ROOT),
                    },
                )

            elif kind == "get_diff":
                self.post_result(req_id, True, collect_workspace_diff(self.active_workspace))

            elif kind == "list_files":
                query = str(payload.get("query") or "")
                self.post_result(req_id, True, list_workspace_files(self.active_workspace, query))

            elif kind == "read_file":
                rel = str(payload.get("path") or "")
                self.post_result(req_id, True, read_workspace_file(self.active_workspace, rel))

        except Exception as e:
            print(f"[cloud-bridge] command {kind} error: {e}", file=sys.stderr, flush=True)
            if req_id:
                self.post_result(req_id, False, {}, str(e))

    def run_forever(self) -> None:
        print(
            f"[cloud-bridge] starting node_id={NODE_ID} agent={AGENT_URL} hub={HUB_URL} ws_root={WORKSPACE_ROOT}",
            flush=True,
        )
        while True:
            try:
                snap = self.build_snapshot(wait_ms=2500)
                if snap.get("running"):
                    snap["wait_ms"] = 600
                code, res = http_json(
                    "POST",
                    f"{HUB_URL}/agent/hub/v2/remote/register",
                    snap,
                    token=self.token,
                    timeout=8.0,
                )
                if code == 200 and isinstance(res, dict):
                    cmds = res.get("commands") or []
                    for cmd in cmds:
                        if isinstance(cmd, dict):
                            self.handle_command(cmd)
                    if cmds:
                        # Immediately push fresh state after handling commands
                        time.sleep(0.15)
                        fresh = self.build_snapshot(wait_ms=0)
                        http_json(
                            "POST",
                            f"{HUB_URL}/agent/hub/v2/remote/register",
                            fresh,
                            token=self.token,
                            timeout=6.0,
                        )
                else:
                    print(f"[cloud-bridge] register HTTP {code}: {res}", file=sys.stderr, flush=True)
                    time.sleep(2.0)
            except Exception as e:
                print(f"[cloud-bridge] loop error: {e}", file=sys.stderr, flush=True)
                time.sleep(2.0)


if __name__ == "__main__":
    CloudNodeBridge().run_forever()
