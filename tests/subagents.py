"""V2 native footer, parent binding, lifecycle and incremental telemetry tests."""
import copy, json, sqlite3, tempfile, time
from pathlib import Path
from integration import Provider, ROOT, text, command


def until(provider,snapshot,predicate):
    deadline=time.monotonic()+5
    while True:
        tree=provider.read(snapshot); value=text(tree)
        if predicate(value):return tree
        if time.monotonic()>deadline:raise AssertionError(value)
        time.sleep(.05)


def main():
    binary=ROOT/'target/release/codex-ccline'
    with tempfile.TemporaryDirectory(prefix='ccline-v2-') as directory:
        base=Path(directory);home=base/'home';home.mkdir();repo=base/'repo';repo.mkdir();command('git','init','-b','main',repo)
        config=base/'config.toml';config.write_text((ROOT/'config.toml').read_text().replace('refresh_ms = 2000','refresh_ms = 500'))
        state=sqlite3.connect(home/'state_5.sqlite')
        state.executescript('CREATE TABLE threads(id TEXT PRIMARY KEY,agent_path TEXT,agent_nickname TEXT,model TEXT,reasoning_effort TEXT,cwd TEXT,created_at INTEGER,rollout_path TEXT,history_mode TEXT); CREATE TABLE thread_spawn_edges(parent_thread_id TEXT,child_thread_id TEXT PRIMARY KEY,status TEXT);')
        history=sqlite3.connect(home/'thread_history_1.sqlite')
        history.execute('CREATE TABLE thread_turns(thread_id TEXT,rollout_ordinal INTEGER,status TEXT,started_at INTEGER,completed_at INTEGER)')
        snapshot=json.loads((ROOT/'examples/snapshot.json').read_text());parent=snapshot['thread']['id'];snapshot['thread']['workspace']['cwd']=str(repo)
        now=int(time.time())
        state.execute('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?,?)',(parent,'/root',None,'test-model','high',str(repo),now-900,'','paginated'))
        paths={}
        for name,status,owner in [('layout','inProgress',parent),('git_field','inProgress',parent),('duration','inProgress',parent),('finished','completed',parent),('foreign','inProgress','other-parent')]:
            cid='child-'+name;path=home/f'{cid}.jsonl';paths[cid]=path
            info={'last_token_usage':{'total_tokens':56000},'model_context_window':100000,'total_token_usage':{'input_tokens':100000,'cached_input_tokens':90000}}
            path.write_text(json.dumps({'type':'session_meta','payload':{'id':cid}})+'\n'+json.dumps({'type':'event_msg','payload':{'type':'token_count','info':info}})+'\n')
            state.execute('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?,?)',(cid,'/root/'+name,None,'child-model','medium',str(repo),now-90,str(path),'paginated'))
            state.execute('INSERT INTO thread_spawn_edges VALUES(?,?,?)',(owner,cid,'open'))
            history.execute('INSERT INTO thread_turns VALUES(?,?,?,?,?)',(cid,1,status,now-60,now-1 if status=='completed' else None))
        state.commit();history.commit()
        provider=Provider(binary,config,home)
        try:
            first=text(until(provider,snapshot,lambda t:'另 2 个子代理' in t and '读取中' not in t))
            assert '/root/foreign' not in first and '/root/finished' not in first,first
            assert '50% · 56.0k tokens' in first,first
            assert first.count('\n')==2,first
            history.execute("UPDATE thread_turns SET status='completed',completed_at=? WHERE thread_id='child-duration'",(now,));history.commit()
            second=text(until(provider,snapshot,lambda t:'/root/layout' in t and '/root/git_field' in t and '另 2' not in t))
            assert '/root/duration' not in second and '运行中' in second,second
            info={'last_token_usage':{'total_tokens':78000},'model_context_window':100000,'total_token_usage':{'input_tokens':200000,'cached_input_tokens':180000}}
            with paths['child-layout'].open('a') as f:f.write(json.dumps({'type':'event_msg','payload':{'type':'token_count','info':info}})+'\n')
            until(provider,snapshot,lambda t:'75% · 78.0k tokens' in t)
            history.execute("UPDATE thread_turns SET status='interrupted',completed_at=? WHERE thread_id='child-layout'",(now,));history.commit()
            until(provider,snapshot,lambda t:'/root/layout' not in t and '/root/git_field' in t)
            other=copy.deepcopy(snapshot);other['thread']['id']='other-parent'
            switched=text(until(provider,other,lambda t:'/root/foreign' in t))
            assert '/root/git_field' not in switched,switched
            intact=paths['child-foreign'].read_text()
            paths['child-foreign'].write_text('broken\n')
            until(provider,other,lambda t:'task.status: 错误' in t and '定期重读' in t)
            # Repairing a file must clear the reader's error without restarting MCP.
            paths['child-foreign'].write_text(intact)
            until(provider,other,lambda t:'/root/foreign' in t and '错误' not in t and '50%' in t)
            state.execute('DROP TABLE thread_spawn_edges');state.commit()
            until(provider,snapshot,lambda t:'subagent: 错误' in t and '定期重读' in t)
            # A repaired, genuinely empty relation is the only reason to hide.
            state.execute('CREATE TABLE thread_spawn_edges(parent_thread_id TEXT,child_thread_id TEXT PRIMARY KEY,status TEXT)');state.commit()
            until(provider,snapshot,lambda t:'subagent' not in t and '/root/' not in t)
            state.execute('INSERT INTO thread_spawn_edges VALUES(?,?,?)',(parent,'child-git_field','open'));state.commit()
            until(provider,snapshot,lambda t:'/root/git_field' in t and '错误' not in t)
            # A legacy completion record may be observed before its final newline.
            # Report that incomplete write, then read it again rather than latching
            # the error or skipping the incomplete bytes.
            legacy_parent=copy.deepcopy(snapshot);legacy_parent['thread']['id']='legacy-parent'
            legacy_path=home/'legacy-child.jsonl'
            legacy_path.write_text(json.dumps({'type':'session_meta','payload':{'id':'legacy-child'}})+'\n'+json.dumps({'type':'event_msg','timestamp':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime(now-10)),'payload':{'type':'task_started'}})+'\n')
            state.execute('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?,?)',('legacy-child','/root/legacy',None,'child-model','medium',str(repo),now-10,str(legacy_path),'legacy'))
            state.execute('INSERT INTO thread_spawn_edges VALUES(?,?,?)',('legacy-parent','legacy-child','open'));state.commit()
            until(provider,legacy_parent,lambda t:'/root/legacy' in t and '运行中' in t)
            ending=json.dumps({'type':'event_msg','timestamp':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime(now)),'payload':{'type':'task_complete'}})
            with legacy_path.open('a') as f:f.write(ending)
            until(provider,legacy_parent,lambda t:'读取错误' in t and '定期重读' in t)
            with legacy_path.open('a') as f:f.write('\n')
            until(provider,legacy_parent,lambda t:'/root/legacy' not in t and 'subagent' not in t)
        finally:
            diagnostics=provider.close();assert 'thread_spawn_edges' in diagnostics and '读取已恢复' in diagnostics,diagnostics
        state.close();history.close()

        # V1 config, right alignment on modern hosts, strict failure on older hosts.
        old=(ROOT/'examples/config-v1.toml').read_text()
        oldfile=base/'v1.toml';oldfile.write_text(old)
        command(binary,'check','--config',oldfile)
        right=base/'right.toml';right.write_text(old.replace('right = []','right = ["model"]')+'\n[[line]]\nleft=["context"]\nright=[]\n')
        provider=Provider(binary,right,home)
        try:
            modern=copy.deepcopy(snapshot);modern['app']['cli_version']='0.174.0'
            tree=provider.read(modern);assert tree['type']=='col' and tree['children'][0]['props']['justify']=='between'
            error=provider.request('resources/read',{'uri':'ui://codex-ccline/footer','_meta':{'com.openai/codex-statusline-state':snapshot}})
            assert '0.174.0' in error['error']['message']
        finally:provider.close()

        # A successful cached release and a corrupt cache must be distinguished.
        update_config=base/'update.toml'
        update_config.write_text(old.replace('check = false','check = true').replace('"cache",','"cache", "update",'))
        cache=home/'codex-ccline/update-cache.json';cache.parent.mkdir(exist_ok=True)
        cache.write_text(json.dumps({'checked_at':int(time.time()),'latest':'0.5.0'}))
        provider=Provider(binary,update_config,home)
        try:
            assert '更新 0.5.0' in text(provider.read(snapshot))
        finally:provider.close()
        cache.write_text('invalid json')
        provider=Provider(binary,update_config,home)
        try:
            assert 'update: 错误' in text(provider.read(snapshot))
        finally:assert '更新缓存错误' in provider.close()

        for skin in ('plain','bracket','pill','powerline'):
            candidate=old.replace('skin = "plain"',f'skin = "{skin}"').replace('glyphs = "unicode"','glyphs = "nerd"')
            p=base/f'{skin}.toml';p.write_text(candidate)
            result=command(binary,'preview','--config',p,'--json')
            tree=json.loads(result.stdout);assert tree['type']=='col'
        print('V2 parent isolation, turn lifecycle, overflow, incremental context, errors, v1 config, skins and right alignment: passed')

if __name__=='__main__':main()
