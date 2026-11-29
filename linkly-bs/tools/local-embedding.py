#!/usr/bin/env python3
"""Start an isolated offline Ollama instance and optionally import a local GGUF."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import time
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
DATA = Path(os.environ.get("LINKLY_DATA_DIR", ROOT / "data")).resolve()
ENDPOINT = "http://127.0.0.1:11439"
MODEL = "linkly-qwen3-embedding:q8"
STATE = DATA / "ollama-runtime"


def request(path):
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(ENDPOINT + path, timeout=3) as response:
        return json.load(response)


def occupied():
    with socket.socket() as sock:
        return sock.connect_ex(("127.0.0.1", 11439)) == 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["start", "status"])
    parser.add_argument("--import-gguf", type=Path)
    args = parser.parse_args()
    if args.action == "status":
        print(json.dumps({"endpoint": ENDPOINT, "models": request("/api/tags")["models"]}, ensure_ascii=False, indent=2))
        return
    if occupied():
        raise SystemExit("端口 11439 已有服务。请先检查进程归属，工具不会接管或停止已有进程。")
    binary = shutil.which("ollama")
    if binary is None:
        raise SystemExit("未找到已安装的 ollama；本工具不会下载或安装引擎。")
    if args.import_gguf and not args.import_gguf.is_file():
        raise SystemExit("指定的本地 GGUF 不存在。")
    STATE.mkdir(parents=True, exist_ok=True)
    (DATA / "ollama-models").mkdir(exist_ok=True)
    env = os.environ.copy()
    env.update(OLLAMA_HOST="127.0.0.1:11439", OLLAMA_MODELS=str(DATA / "ollama-models"), OLLAMA_NO_CLOUD="1", OLLAMA_NOHISTORY="1", OLLAMA_KEEP_ALIVE="5m")
    with (STATE / "server.log").open("ab") as log:
        process = subprocess.Popen([binary, "serve"], stdin=subprocess.DEVNULL, stdout=log, stderr=log, env=env, start_new_session=True)
    (STATE / "process.json").write_text(json.dumps({"pid": process.pid, "binary": binary, "endpoint": ENDPOINT, "models": str(DATA / "ollama-models")}, indent=2))
    for _ in range(50):
        if process.poll() is not None:
            raise SystemExit("本地服务启动失败，请查看工程数据目录 ollama-runtime/server.log。")
        try:
            request("/api/version")
            break
        except (OSError, ValueError):
            time.sleep(0.1)
    else:
        process.terminate()
        raise SystemExit("本地服务启动超时，已终止本工具创建的进程。")
    if args.import_gguf:
        path = args.import_gguf.resolve()
        if any(c in str(path) for c in ['"', '\n', '\r']):
            raise SystemExit("模型路径包含不支持的字符。")
        modelfile = STATE / "Modelfile"
        modelfile.write_text(f'FROM "{path}"\nPARAMETER num_ctx 2048\n')
        subprocess.run([binary, "create", MODEL, "-f", str(modelfile)], env=env, check=True)
        checksum = hashlib.file_digest(path.open("rb"), "sha256").hexdigest()
        (STATE / "import.json").write_text(json.dumps({"source": str(path), "sha256": checksum, "model": MODEL}, ensure_ascii=False, indent=2))
    print(json.dumps({"pid": process.pid, "endpoint": ENDPOINT, "model": MODEL, "registered": request("/api/tags")["models"]}, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f"本地模型操作未完成，错误类型 {type(error).__name__}。", file=sys.stderr)
        raise SystemExit(1)
