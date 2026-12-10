"""Watch real SQLite fixtures and exercise selection, live updates and failure in a PTY."""
import datetime
import errno
import fcntl
import json
import os
import pty
import select
import sqlite3
import struct
import subprocess
import tempfile
import termios
import time
from pathlib import Path
from integration import Provider, ROOT, text
from subagents import until

BIN = ROOT / 'target/release/codex-ccline'


class Monitor:
    def __init__(self, home, columns=160):
        self.master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 20, columns, 0, 0))
        self.child = subprocess.Popen(
            [str(BIN), 'watch', '--thread', 'parent', '--codex-home', str(home), '--refresh-ms', '500'],
            stdin=slave, stdout=slave, stderr=slave, env=dict(os.environ, TERM='xterm-256color'))
        os.close(slave)
        self.output = bytearray()

    def until(self, value):
        deadline = time.monotonic() + 4
        value = value.encode()
        start = len(self.output)
        while time.monotonic() < deadline:
            if select.select([self.master], [], [], .05)[0]:
                try:
                    data = os.read(self.master, 65536)
                except OSError as error:
                    if error.errno == errno.EIO and self.child.poll() is not None:
                        break
                    raise
                self.output.extend(data)
                if value in self.output[start:]:
                    return
        raise AssertionError(self.output.decode(errors='replace'))

    def send(self, keys):
        os.write(self.master, keys)

    def close(self):
        try:
            if self.child.poll() is None:
                self.send(b'q')
                self.child.wait(timeout=3)
            return self.child.returncode
        finally:
            if self.child.poll() is None:
                self.child.terminate()
                self.child.wait(timeout=3)
            os.close(self.master)


def main():
    with tempfile.TemporaryDirectory(prefix='ccline-watch-') as directory:
        home = Path(directory)
        state = sqlite3.connect(home / 'state_5.sqlite')
        state.executescript('''
            CREATE TABLE threads(id TEXT PRIMARY KEY,agent_path TEXT,agent_nickname TEXT,model TEXT,reasoning_effort TEXT,cwd TEXT,created_at INTEGER,rollout_path TEXT,history_mode TEXT);
            CREATE TABLE thread_spawn_edges(parent_thread_id TEXT,child_thread_id TEXT PRIMARY KEY,status TEXT);
        ''')
        history = sqlite3.connect(home / 'thread_history_1.sqlite')
        history.executescript('''
            CREATE TABLE thread_turns(thread_id TEXT,turn_id TEXT,rollout_ordinal INTEGER,status TEXT,started_at INTEGER,completed_at INTEGER);
            CREATE TABLE thread_items(thread_id TEXT,turn_id TEXT,rollout_ordinal INTEGER,item_type TEXT,item_json TEXT,created_at_ms INTEGER,started_at_ms INTEGER,completed_at_ms INTEGER);
            CREATE UNIQUE INDEX item_page ON thread_items(thread_id,rollout_ordinal);
            CREATE INDEX item_turn_page ON thread_items(thread_id,turn_id,rollout_ordinal);
        ''')
        now = int(time.time())
        state.execute('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?,?)',
                      ('parent', '/root', None, 'main-model', 'high', str(home), now-1000, '', 'paginated'))
        paths = {}
        for n in range(9):
            cid = f'child-{n}'
            path = home / f'{cid}.jsonl'
            paths[cid] = path
            info = {'last_token_usage': {'total_tokens': 56000}, 'model_context_window': 100000,
                    'total_token_usage': {'input_tokens': 100000, 'cached_input_tokens': 90000}}
            path.write_text(json.dumps({'type': 'session_meta', 'payload': {'id': cid}}) + '\n' +
                            json.dumps({'type': 'event_msg', 'payload': {'type': 'token_count', 'info': info}}) + '\n')
            state.execute('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?,?)',
                          (cid, '/root/' + cid, None, f'model-{n}', 'high', str(home), now-100+n, str(path), 'paginated'))
            state.execute('INSERT INTO thread_spawn_edges VALUES(?,?,?)',
                          ('parent' if n < 8 else 'foreign', cid, 'open'))
            history.execute('INSERT INTO thread_turns VALUES(?,?,?,?,?,?)',
                            (cid, 'turn-1', 1, 'completed' if n == 7 else 'inProgress', now-60, now if n == 7 else None))
            task = {'type': 'userMessage', 'content': [{'type': 'text', 'text': f'修复任务 {n}\n' + '任务详细说明\n' * 12 + '任务末尾'}]}
            activity = {'type': 'commandExecution', 'status': 'inProgress', 'command': f'cargo test task_{n}'}
            for ordinal, item in [(2, task), (3, activity)]:
                history.execute('INSERT INTO thread_items VALUES(?,?,?,?,?,?,?,?)',
                                (cid, 'turn-1', ordinal, item['type'], json.dumps(item), now*1000, None, None))
        state.commit()
        history.commit()

        def once(parent='parent', ok=True):
            result = subprocess.run([str(BIN), 'watch', '--codex-home', str(home), '--thread', parent, '--once'],
                                    capture_output=True, text=True, timeout=4)
            assert (result.returncode == 0) == ok, result.stderr
            return result.stdout if ok else result.stderr

        output = once()
        assert '子代理 8 · 运行 7 · 完成 1' in output, output
        assert '/root/child-8' not in output and '/root/child-2' in output
        assert '模型: model-2 · high' in output and '50% · 56000 tokens' in output
        assert '修复任务 2' in output and 'cargo test task_2' in output
        assert '未找到唯一主会话' in once('missing', ok=False)

        # Summary is independent of visible row limit and does not scan context logs.
        cfg = home / 'config.toml'
        cfg.write_text((ROOT/'config.toml').read_text().replace('display = "rows"', 'display = "summary"'))
        snapshot = json.loads((ROOT/'examples/snapshot.json').read_text())
        snapshot['thread']['id'] = 'parent'
        snapshot['thread']['workspace']['cwd'] = str(home)
        original = paths['child-0'].read_text()
        paths['child-0'].write_text('broken log\n')
        provider = Provider(BIN, cfg, home)
        try:
            deadline = time.monotonic() + 4
            while True:
                rendered = text(provider.read(snapshot))
                if '子代理 8 · 运行 7 · 完成 1' in rendered:
                    break
                assert time.monotonic() < deadline, rendered
                time.sleep(.05)
            assert rendered.count('\n') == 1 and '/root/child-' not in rendered
            assert '读取错误' not in rendered
        finally:
            provider.close()
        paths['child-0'].write_text(original)

        # Native compact uses the same activity reader, shows a fixed prefix,
        # and reports all remaining visible tasks instead of rotating them.
        compact = home / 'compact.toml'
        compact.write_text((ROOT/'examples/compact.toml').read_text().replace('refresh_ms = 2000','refresh_ms = 500'))
        modern = json.loads(json.dumps(snapshot))
        modern['app']['cli_version'] = '0.174.0'
        provider = Provider(BIN, compact, home)
        try:
            tree = until(provider, modern, lambda t: '另 4 个未展开' in t and '/root/child-2' in t)
            value = text(tree)
            assert '/root/child-3' not in value and '/root/child-8' not in value, value
            assert 'model-2' in value and '56.0k' in value and 'cargo test' in value, value
            assert tree['children'][0]['props']['maxLines'] == 1
            columns = tree['children'][1]['children']
            assert len(columns) == 5
            assert all(c['type'] == 'col' and len(c['children']) == 2 for c in columns)
            assert all(row['props']['maxLines'] == 1 for c in columns for row in c['children'])
            # An older host must receive an explicit version error.
            error = provider.request('resources/read', {'uri':'ui://codex-ccline/footer', '_meta':{'com.openai/codex-statusline-state':snapshot}})
            assert '0.174.0' in error['error']['message']
            broken = paths['child-0'].read_text()
            paths['child-0'].write_text('broken\n')
            until(provider, modern, lambda t: '读取错误' in t)
            paths['child-0'].write_text(broken)
            until(provider, modern, lambda t: '/root/child-2' in t and '错误' not in t)
        finally:
            assert '读取已恢复' in provider.close()

        # Every footer mode hides an empty/finished block, then observes new work.
        edges = state.execute("SELECT * FROM thread_spawn_edges WHERE parent_thread_id='parent'").fetchall()
        turns = history.execute('SELECT * FROM thread_turns').fetchall()
        for mode in ('rows', 'summary', 'compact'):
            mode_config = home / f'idle-{mode}.toml'
            mode_config.write_text((ROOT/'config.toml').read_text().replace('display = "rows"', f'display = "{mode}"').replace('refresh_ms = 2000', 'refresh_ms = 500'))
            state.execute("DELETE FROM thread_spawn_edges WHERE parent_thread_id='parent'")
            state.commit()
            provider = Provider(BIN, mode_config, home)
            def idle(value):
                return 'subagent' not in value and '子代理' not in value and '/root/' not in value and '错误' not in value and '读取中' not in value
            try:
                empty = until(provider, modern, idle)
                assert len(empty['children']) == 1 and '\n' not in text(empty), text(empty)
                assert not text(empty).startswith(' | '), text(empty)
                state.executemany('INSERT INTO thread_spawn_edges VALUES(?,?,?)', edges)
                state.commit()
                until(provider, modern, lambda t: '运行' in t)
                history.execute("UPDATE thread_turns SET status='completed',completed_at=?", (now,))
                history.commit()
                finished = until(provider, modern, idle)
                assert len(finished['children']) == 1, finished
                state.execute("UPDATE thread_spawn_edges SET status='closed' WHERE parent_thread_id='parent'")
                state.commit()
                closed = until(provider, modern, idle)
                assert len(closed['children']) == 1, closed
                # A failed turn must remain visible, even if its edge was closed.
                history.execute("UPDATE thread_turns SET status='failed' WHERE thread_id='child-0'")
                history.commit()
                until(provider, modern, lambda t: '失败' in t)
                # Reopen an existing child for its next round without restarting MCP.
                state.execute("UPDATE thread_spawn_edges SET status='open' WHERE child_thread_id='child-0'")
                state.commit()
                history.execute("UPDATE thread_turns SET status='inProgress',completed_at=NULL WHERE thread_id='child-0'")
                history.commit()
                until(provider, modern, lambda t: '运行' in t and '失败' not in t)
                # Ending status can be written before its timestamp. Do not hide the
                # missing field as completion, and do recover after the next write.
                history.execute("UPDATE thread_turns SET status='completed' WHERE thread_id='child-0'")
                history.commit()
                until(provider, modern, lambda t: '错误' in t and '定期重读' in t)
                history.execute("UPDATE thread_turns SET completed_at=? WHERE thread_id='child-0'", (now,))
                history.commit()
                until(provider, modern, idle)
            finally:
                diagnostics = provider.close()
                assert 'completed_at' in diagnostics and '读取已恢复' in diagnostics, diagnostics
                state.execute("DELETE FROM thread_spawn_edges WHERE parent_thread_id='parent'")
                state.executemany('INSERT INTO thread_spawn_edges VALUES(?,?,?)', edges)
                state.commit()
                history.execute('DELETE FROM thread_turns')
                history.executemany('INSERT INTO thread_turns VALUES(?,?,?,?,?,?)', turns)
                history.commit()

        # show_completed=true explicitly retains finished tasks in every mode.
        history.execute("UPDATE thread_turns SET status='completed',completed_at=?", (now,))
        history.commit()
        for mode in ('rows', 'summary', 'compact'):
            keep = home / f'keep-{mode}.toml'
            keep.write_text((home/f'idle-{mode}.toml').read_text().replace('show_completed = false', 'show_completed = true'))
            provider = Provider(BIN, keep, home)
            try:
                until(provider, modern, lambda t: '完成' in t and '读取中' not in t)
            finally:
                provider.close()
        history.execute('DELETE FROM thread_turns')
        history.executemany('INSERT INTO thread_turns VALUES(?,?,?,?,?,?)', turns)
        history.commit()

        monitor = Monitor(home, 80)
        try:
            monitor.until('子代理 8')
            monitor.send(b'jj')
            monitor.until('ID: child-2')
            monitor.send(b'\x1b[6~' * 5)
            monitor.until('cargo test task_2')
            monitor.send(b'\x1b[F')
            monitor.until('ID: child-7')
            assert monitor.close() == 0
        except BaseException:
            monitor.close()
            raise

        monitor = Monitor(home)
        try:
            monitor.until('cargo test task_0')
            item = {'type': 'agentMessage', 'text': '布局检查完成'}
            history.execute("UPDATE thread_items SET item_type=?,item_json=?,completed_at_ms=? WHERE thread_id='child-0' AND rollout_ordinal=3",
                            (item['type'], json.dumps(item), (now+1)*1000))
            history.commit()
            monitor.until('布局检查完成')
            history.execute("UPDATE thread_turns SET status='completed',completed_at=? WHERE thread_id='child-0'", (now,))
            history.commit()
            monitor.until('运行 6 · 完成 2')
            # Complete-looking cached data must not survive a malformed latest record.
            history.execute("UPDATE thread_items SET item_json='invalid' WHERE thread_id='child-0' AND rollout_ordinal=3")
            history.commit()
            monitor.until('child-0 的 activity 记录')
            monitor.child.wait(timeout=3)
            assert monitor.close() != 0
        except BaseException:
            monitor.close()
            raise

        # Absent data is explicit; no-turn is valid, not a fake running task.
        history.execute("DELETE FROM thread_items WHERE thread_id='child-0'")
        history.execute("DELETE FROM thread_turns WHERE thread_id='child-0'")
        history.commit()
        paths['child-0'].unlink()
        output = once()
        assert '启动中' in output and '本回合任务: 未提供' in output and '上下文: 未提供' in output

        # Legacy logs use recorded messages, not developer instructions.
        stamp = datetime.datetime.fromtimestamp(now, datetime.timezone.utc).isoformat()
        events = [
            {'type': 'session_meta', 'payload': {'id': 'legacy'}},
            {'type': 'event_msg', 'timestamp': stamp, 'payload': {'type': 'task_started'}},
            {'type': 'response_item', 'timestamp': stamp, 'payload': {'type': 'message', 'role': 'developer', 'content': [{'type': 'input_text', 'text': 'not the task'}]}},
            {'type': 'response_item', 'timestamp': stamp, 'payload': {'type': 'message', 'role': 'user', 'content': [{'type': 'input_text', 'text': '旧格式任务'}]}},
            {'type': 'response_item', 'timestamp': stamp, 'payload': {'type': 'function_call', 'name': 'exec_command'}},
        ]
        log = home/'legacy.jsonl'
        log.write_text(''.join(json.dumps(e)+'\n' for e in events))
        state.execute('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?,?)', ('legacy', '/root/legacy', None, 'model-legacy', 'high', str(home), now, str(log), 'legacy'))
        state.execute('INSERT INTO thread_spawn_edges VALUES(?,?,?)', ('parent', 'legacy', 'open'))
        state.commit()
        output = once()
        assert '旧格式任务' in output and '工具调用: exec_command' in output and 'not the task' not in output
        with log.open('a') as f:
            f.write('{"incomplete"')
        assert '末条记录尚未完整写入' in once(ok=False)
        state.close()
        history.close()
    print('Watch isolation, compact/summary/rows idle lifecycle, recovery, failed turns, narrow PTY, detail scrolling and explicit failures: passed')


if __name__ == '__main__':
    main()
