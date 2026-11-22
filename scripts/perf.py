# Perf probe (U5): isolated PixTray instance, idle RAM/CPU, capture timings.
# Usage: python scripts/perf.py <path to pixtray.exe>
import json, os, subprocess, sys, tempfile, time, statistics
exe = sys.argv[1]
data = tempfile.mkdtemp()
open(os.path.join(data, "config.toml"), "w").write(
    "version = 1\n[mcp]\nenabled = true\n[security]\nnotify_agent_captures = false\n[security.confirm]\nnew_client = false\n")
env = dict(os.environ, PIXTRAY_DATA_DIR=data, PIXTRAY_INSTANCE="perf1")
app = subprocess.Popen([exe], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
h = None
try:
    time.sleep(6)
    def mem(pid):
        out = subprocess.run(["powershell", "-NoProfile", "-Command",
            f"$p=Get-Process -Id {pid}; '{{0}} {{1}}' -f $p.WorkingSet64,$p.PrivateMemorySize64; $c1=$p.TotalProcessorTime.TotalMilliseconds; Start-Sleep 5; $p.Refresh(); $p.TotalProcessorTime.TotalMilliseconds-$c1"],
            capture_output=True, text=True).stdout.split()
        return int(out[0]) / 1048576, int(out[1]) / 1048576, float(out[2])
    ws, priv, cpu_ms = mem(app.pid)
    print(f"idle: working set {ws:.1f} MB, private {priv:.1f} MB, CPU {cpu_ms:.0f} ms over 5 s ({cpu_ms/50:.2f} %)")
    # CLI display capture -> file (includes process start)
    ts = []
    for _ in range(5):
        t = time.time()
        subprocess.run([exe, "capture", "--kind", "display", "--out", os.path.join(data, "c.png")], env=env, capture_output=True)
        ts.append((time.time() - t) * 1000)
    print(f"cli display capture -> png (process start incl.): median {statistics.median(ts):.0f} ms")
    h = subprocess.Popen([exe, "mcp"], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    n = 0
    def req(method, params):
        global n; n += 1
        h.stdin.write((json.dumps({"jsonrpc": "2.0", "id": n, "method": method, "params": params}) + "\n").encode()); h.stdin.flush()
        while True:
            m = json.loads(h.stdout.readline())
            if m.get("id") == n: return m
    req("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "perf", "version": "1"}})
    h.stdin.write(b'{"jsonrpc":"2.0","method":"notifications/initialized"}\n'); h.stdin.flush()
    for redact in (True,):
        ts = []; size = 0
        for _ in range(4):
            t = time.time()
            r = req("tools/call", {"name": "capture", "arguments": {"target": {"type": "screen"}}})["result"]
            ts.append((time.time() - t) * 1000)
            size = sum(len(b.get("data", "")) for b in r["content"] if b["type"] == "image")
        print(f"mcp capture screen (OCR masking on): median {statistics.median(ts):.0f} ms, image {size/1024:.0f} KB base64")
    ws, priv, _ = mem(app.pid)
    print(f"after agent captures: working set {ws:.1f} MB, private {priv:.1f} MB")
finally:
    if h: h.kill()
    app.kill()
