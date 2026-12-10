"""Real subprocess tests; all Codex config and Git changes stay in a temporary directory."""
import argparse
import copy
import datetime
import json
from pathlib import Path
import selectors
import statistics
import sqlite3
import subprocess
import tempfile
import time
import tomllib

ROOT = Path(__file__).resolve().parents[1]
URI = "ui://codex-ccline/footer"
KEY = "com.openai/codex-statusline-state"


class Provider:
    def __init__(self, binary, config, home):
        self.child = subprocess.Popen(
            [str(binary), "serve", "--config", str(config), "--codex-home", str(home)],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            text=True, encoding="utf-8", bufsize=1,
        )
        self.next_id = 0
        self.poll = selectors.DefaultSelector()
        self.poll.register(self.child.stdout, selectors.EVENT_READ)

    def request(self, method, params):
        self.next_id += 1
        self.child.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.next_id,
                                          "method": method, "params": params}) + "\n")
        self.child.stdin.flush()
        if not self.poll.select(timeout=3):
            raise AssertionError(f"MCP {method} response timeout")
        raw = self.child.stdout.readline()
        if not raw:
            raise AssertionError(f"MCP exited: {self.child.stderr.read()}")
        response = json.loads(raw)
        assert response["id"] == self.next_id, response
        return response

    def read(self, snapshot):
        response = self.request("resources/read", {"uri": URI, "_meta": {KEY: snapshot}})
        assert "error" not in response, response
        item, = response["result"]["contents"]
        assert item["uri"] == URI and item["mimeType"] == "application/json"
        return json.loads(item["text"])

    def close(self):
        self.child.stdin.close()
        self.child.wait(timeout=3)
        stderr = self.child.stderr.read()
        self.poll.close()
        assert self.child.returncode == 0, stderr
        return stderr


def text(tree):
    if isinstance(tree, str):
        return tree
    return "".join(text(child) for child in tree.get("children", []))


def wait_ready(provider, snapshot):
    deadline = time.monotonic() + 3
    while True:
        value = text(provider.read(snapshot))
        if "读取中" not in value and "刷新中" not in value:
            return value
        if time.monotonic() > deadline:
            raise AssertionError(value)
        time.sleep(.01)


def command(*args):
    return subprocess.run(list(map(str, args)), capture_output=True, text=True,
                          encoding="utf-8", check=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/codex-ccline")
    parser.add_argument("--benchmark", action="store_true")
    args = parser.parse_args()
    binary = args.binary.resolve()
    with tempfile.TemporaryDirectory(prefix="codex-ccline-test-") as directory:
        base = Path(directory)
        home = base / "codex"
        home.mkdir()
        repo = base / "project"
        repo.mkdir()
        command("git", "init", "-b", "main", repo)
        (repo / "example.txt").write_text("sample\n")
        original = '# preserved user comment\nmodel="test"\n[mcp_servers.other]\ncommand="echo"\n[tui]\nstatus_line=["model"]\n'
        (home / "config.toml").write_text(original)
        main_config=base / "main-config.toml"
        defaults = (ROOT / "config.toml").read_text().replace("enabled = true", "enabled = false")
        # Optional legacy fields remain supported, but are no longer in defaults.
        main_config.write_text(defaults.replace('"weekly",', '"weekly", "fast", "git", "cache",'))
        command(binary, "install", "--codex-home", home, "--config", main_config, "--activate")
        installed = home / "codex-ccline/codex-ccline"
        config = home / "codex-ccline/config.toml"
        state = tomllib.loads((home / "config.toml").read_text())
        assert state["mcp_servers"]["other"]["command"] == "echo"
        assert state["tui"]["status_line"] == ["model"]
        assert state["features"]["tui_extensions_statusline"] is True
        assert '# preserved user comment' in (home / "config.toml").read_text()

        snapshot = json.loads((ROOT / "examples/snapshot.json").read_text())
        snapshot["thread"]["workspace"]["cwd"] = str(repo)
        second = copy.deepcopy(snapshot)
        second["thread"]["id"] = "019af75b-a000-7000-8000-000000000002"
        second["thread"]["name"] = "第二会话"
        second["thread"]["usage"]["context"].update(used_tokens=20000, used_percentage=10)
        second["thread"]["model"].update(service_tier="normal", service_tier_display_name="Standard")
        for s, seconds in [(snapshot, 900), (second, 120)]:
            stamp = datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(seconds=seconds)
            path = home / "sessions/2026/12/09" / f"rollout-2026-12-09T00-00-00-{s['thread']['id']}.jsonl"
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(json.dumps({"type": "session_meta", "payload": {
                "id": s["thread"]["id"], "timestamp": stamp.isoformat()}}) + "\n")

        default_config = base / "default-display.toml"
        default_config.write_text(defaults)
        default_provider = Provider(installed, default_config, home)
        try:
            for tier, suffix in [("fast", " fast"), ("priority", " fast"), ("normal", ""), (None, " fast?"), ("acme-priority", " fast?")]:
                sample = copy.deepcopy(snapshot)
                sample['thread']['model']['service_tier'] = tier
                value = wait_ready(default_provider, sample)
                assert value.split(' | ')[0] == f'◆ gpt-5.3-codex high{suffix}', value
                assert 'Fast ' not in value and '累计命中' not in value and 'main *' not in value, value
                assert '15m' in value and '状态栏移植' in value and 'Weekly 剩余 62%' in value, value
        finally:
            diagnostics = default_provider.close()
            expected_loading = f"codex-ccline [{snapshot['thread']['id']}]: duration: 会话时长读取中"
            assert all(line == expected_loading for line in diagnostics.splitlines()), diagnostics

        provider = Provider(installed, config, home)
        try:
            init = provider.request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                                  "clientInfo": {"name": "integration", "version": "1"}})
            assert init["result"]["protocolVersion"] == "2025-06-18"
            tools = provider.request("tools/list", {})["result"]["tools"]
            assert tools[0]["_meta"]["openai/ui"]["entrypoints"][0]["resourceUri"] == URI
            one = wait_ready(provider, snapshot)
            two = wait_ready(provider, second)
            assert "15m" in one and "42% · 84.0k tokens" in one and "88% 累计命中" in one, one
            assert "2m" in two and "10% · 20.0k tokens" in two and "第二会话" in two, two
            assert "main *" in one, one
            assert "15m" in text(provider.read(snapshot))

            # Service tier is from this refresh's thread, not the model name or another session.
            assert "Fast 开" in one and "Fast 关" in two, (one, two)
            assert "Fast 开" in text(provider.read(snapshot))
            fast_toggle = copy.deepcopy(snapshot)
            for tier, label, expected in [
                ("normal", "Standard", "Fast 关"),
                ("fast", "Fast", "Fast 开"),
                (None, "Fast", "Fast 未提供"),
                ("acme-priority", "Turbo", "Fast 未知（Turbo / acme-priority）"),
            ]:
                fast_toggle["thread"]["model"].update(service_tier=tier, service_tier_display_name=label)
                assert expected in text(provider.read(fast_toggle))
            fast_toggle["thread"]["model"].pop("service_tier")
            fast_toggle["thread"]["model"].pop("service_tier_display_name")
            assert "Fast 未提供" in text(provider.read(fast_toggle))
            fast_toggle["thread"]["model"]["service_tier"] = True
            malformed = provider.request("resources/read", {"uri": URI, "_meta": {KEY: fast_toggle}})
            assert "Codex 快照格式错误" in malformed["error"]["message"], malformed
            assert "Fast 开" in text(provider.read(snapshot))

            # Weekly is account-wide and comes from each new snapshot, not cached logs.
            assert "Weekly 剩余 62%" in one, one
            changed_quota = copy.deepcopy(snapshot)
            changed_quota["account"]["rate_limits"][0]["secondary_limit"]["used_percent"] = 70
            assert "Weekly 剩余 30%" in text(provider.read(changed_quota))
            unknown_quota = copy.deepcopy(snapshot)
            unknown_quota["account"]["rate_limits"] = []
            absent = text(provider.read(unknown_quota))
            assert "weekly: 未提供" in absent and "Weekly 剩余 62%" not in absent, absent
            expired_quota = copy.deepcopy(snapshot)
            expired_quota["account"]["rate_limits"][0]["secondary_limit"]["resets_at"] = int(time.time())-1
            assert "Weekly 待更新" in text(provider.read(expired_quota))
            ambiguous_quota = copy.deepcopy(snapshot)
            ambiguous_quota["account"]["rate_limits"][0]["primary_limit"] = copy.deepcopy(
                ambiguous_quota["account"]["rate_limits"][0]["secondary_limit"])
            assert "weekly: 错误" in text(provider.read(ambiguous_quota))
            assert "Weekly 剩余 62%" in text(provider.read(snapshot))

            newborn = copy.deepcopy(snapshot)
            newborn["thread"]["id"] = "019af75b-a000-7000-8000-000000000003"
            newborn["thread"]["agent"]["state"] = "ready"
            assert "duration: 未记录" in wait_ready(provider, newborn)
            born = home / "sessions/2026/12/09" / f"rollout-2026-12-09T00-00-00-{newborn['thread']['id']}.jsonl"
            born.write_text(json.dumps({"type":"session_meta","payload":{
                "id":newborn["thread"]["id"],
                "timestamp":(datetime.datetime.now(datetime.timezone.utc)-datetime.timedelta(seconds=240)).isoformat()
            }})+"\n")
            newborn["thread"]["agent"]["state"] = "working"
            provider.read(newborn)
            time.sleep(.05)
            assert "4m" in text(provider.read(newborn))

            missing = copy.deepcopy(snapshot)
            missing["thread"]["usage"]["total"] = None
            missing["thread"]["usage"]["context"] = {}
            unknown = text(provider.read(missing))
            assert "cache: 未提供" in unknown and "context: 未提供" in unknown, unknown
            assert "88%" not in unknown and "0%" not in unknown
            broken = copy.deepcopy(snapshot)
            broken["thread"]["usage"]["total"]["cache_read_input_tokens"] = 999999999
            response = provider.request("resources/read", {"uri": URI, "_meta": {KEY: broken}})
            assert "超过" in response["error"]["message"]
            assert "88% 累计命中" in text(provider.read(snapshot))

            # Delete the session file after caching: another refresh must not scan/read it again.
            session_path = next((home / "sessions").rglob(f"*-{snapshot['thread']['id']}.jsonl"))
            session_path.unlink()
            assert "15m" in text(provider.read(snapshot))

            if args.benchmark:
                timings = []
                for n in range(500):
                    sample = snapshot if n % 2 == 0 else second
                    start = time.perf_counter()
                    provider.read(sample)
                    timings.append((time.perf_counter() - start) * 1000)
                pid = str(provider.child.pid)
                rss = int(command("ps", "-o", "rss=", "-p", pid).stdout.strip()) / 1024
                before = command("ps", "-o", "time=", "-p", pid).stdout.strip()
                time.sleep(3)
                after = command("ps", "-o", "time=", "-p", pid).stdout.strip()
                print(json.dumps({"requests":500, "median_roundtrip_ms":round(statistics.median(timings),3),
                    "p95_roundtrip_ms":round(sorted(timings)[474],3), "provider_rss_mib":round(rss,2),
                    "idle_3s_cpu_before":before, "idle_3s_cpu_after":after}, ensure_ascii=False))
            print("MCP lifecycle, field accuracy, session isolation, Git, missing data and cached duration: passed")
        finally:
            stderr = provider.close()
            assert "超过" in stderr, stderr

        invalid = base / "invalid.toml"
        invalid.write_text(config.read_text().replace("cache_ms = 2000", "cache_ms = 0"))
        check = subprocess.run([str(installed), "check", "--config", str(invalid)], capture_output=True, text=True)
        assert check.returncode != 0 and "cache_ms" in check.stderr
        bad_provider = Provider(installed, invalid, home)
        try:
            assert "result" in bad_provider.request("tools/list", {})
            result = bad_provider.request("resources/read", {"uri": URI, "_meta": {KEY: snapshot}})
            assert "cache_ms" in result["error"]["message"]
        finally:
            bad_provider.close()

        # Paginated Codex history uses the exact-ID database row, not rollout contents.
        db = sqlite3.connect(home / "state_5.sqlite")
        db.execute("CREATE TABLE threads(id TEXT PRIMARY KEY, created_at INTEGER NOT NULL)")
        db.execute("INSERT INTO threads VALUES (?, ?)", (snapshot["thread"]["id"], int(time.time())-180))
        db.commit()
        db.close()
        indexed = Provider(installed, config, home)
        try:
            assert "3m" in wait_ready(indexed, snapshot)
        finally:
            indexed.close()

        # Broken database schemas must remain errors; do not substitute rollout timing.
        db = sqlite3.connect(home / "state_5.sqlite")
        db.execute("DROP TABLE threads")
        db.commit()
        db.close()
        broken_index = Provider(installed, config, home)
        try:
            assert "duration: 错误" in wait_ready(broken_index, second)
        finally:
            assert "会话索引读取失败" in broken_index.close()

        # A corrupt repository cannot be presented as a clean working tree.
        corrupt_repo = base / "corrupt-repository"
        corrupt_repo.mkdir()
        (corrupt_repo / ".git").write_text("not a gitdir pointer")
        corrupt = copy.deepcopy(snapshot)
        corrupt["thread"]["workspace"]["cwd"] = str(corrupt_repo)
        corrupt_provider = Provider(installed, config, home)
        try:
            assert "git: 错误" in wait_ready(corrupt_provider, corrupt)
        finally:
            assert "git status 失败" in corrupt_provider.close()

        command(installed, "uninstall", "--codex-home", home)
        state = tomllib.loads((home / "config.toml").read_text())
        assert "codex-ccline" not in state["mcp_servers"]
        assert state["mcp_servers"]["other"]["command"] == "echo"
        assert state["tui"]["status_line_provider"] == "default"
        assert config.exists()
        print("Install/uninstall and invalid-config diagnostics: passed")


if __name__ == "__main__":
    main()
