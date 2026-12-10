"""Exercise save, cancel, field editing and old-config migration through a real PTY."""
import errno,fcntl,os,pty,select,struct,subprocess,tempfile,termios,time,tomllib
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
BIN=ROOT/'target/release/codex-ccline'

def run(path,keys):
    master,slave=pty.openpty();fcntl.ioctl(slave,termios.TIOCSWINSZ,struct.pack('HHHH',40,180,0,0))
    env=dict(os.environ,TERM='xterm-256color')
    child=subprocess.Popen([str(BIN),'edit','--config',str(path)],stdin=slave,stdout=slave,stderr=slave,env=env)
    os.close(slave)
    output=bytearray()
    def drain(seconds):
        end=time.monotonic()+seconds
        while time.monotonic()<end:
            if select.select([master],[],[],.05)[0]:
                try: data=os.read(master,65536)
                except OSError as error:
                    if error.errno==errno.EIO and child.poll() is not None:break
                    raise
                if not data:break
                output.extend(data)
    try:
        deadline=time.monotonic()+3
        while 'Ctrl+S 才会写入文件'.encode() not in output:
            drain(.05)
            if time.monotonic()>deadline:
                raise AssertionError('Editor did not become ready: '+output.decode(errors='replace'))
        for key in keys:os.write(master,key);drain(.08)
        child.wait(timeout=3);drain(.1)
        assert child.returncode==0,output.decode(errors='replace')
        return output.decode(errors='replace')
    finally:
        if child.poll() is None:child.terminate();child.wait(timeout=3)
        os.close(master)

with tempfile.TemporaryDirectory(prefix='ccline-editor-') as d:
    path=Path(d)/'config.toml';source=(ROOT/'config.toml').read_text();path.write_text(source)
    run(path,[b'\r',b'q']);assert path.read_text()==source
    run(path,[b'\r',b'\x13']);assert tomllib.loads(path.read_text())['skin']=='bracket'
    path.write_text(source)
    # Tab selects first main row's right group; Enter adds a field through a text prompt.
    run(path,[b'\t',b'\r',b'\x7f'*5+b'model\r',b'\x13'])
    assert tomllib.loads(path.read_text())['line'][0]['right']==['model']
    path.write_text(source);run(path,[b'm',b'\x13'])
    assert tomllib.loads(path.read_text())['subagent']['display']=='summary'
    path.write_text(source);run(path,[b'm',b'm',b'c',b'c',b'\x13'])
    assert tomllib.loads(path.read_text())['subagent']['display']=='compact'
    assert tomllib.loads(path.read_text())['subagent']['compact_columns']==2
    old=(ROOT/'examples/config-v1.toml').read_text()
    path.write_text(old);run(path,[b'\x13']);v=tomllib.loads(path.read_text());assert v['subagent']['enabled'] is False
    assert v['git']['timeout_ms']==2000
print('Editor PTY cancel, save, right-field editing and v1-config migration: passed')
