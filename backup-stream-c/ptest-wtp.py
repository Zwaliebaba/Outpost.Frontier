# Runs every test program of one workspace build, a few at a time.
import json,subprocess,os,sys,time
from concurrent.futures import ThreadPoolExecutor
root=os.path.dirname(os.path.abspath(__file__))+'/wtp'; out=os.path.dirname(os.path.abspath(__file__))+'/ptest-wtp'
os.makedirs(out,exist_ok=True)
env=dict(os.environ,CARGO_INCREMENTAL='0',CARGO_TARGET_DIR=os.path.dirname(os.path.abspath(__file__))+'/target-dev',CARGO_PROFILE_DEV_DEBUG='0',CARGO_PROFILE_TEST_DEBUG='0')
b=subprocess.run(['cargo','test','--locked',*(sys.argv[1:] or ['--workspace']),'--no-run','--target','x86_64-unknown-linux-gnu','--message-format=json'],cwd=root,env=env,stdout=subprocess.PIPE,stderr=open(out+'/build.err','w'),text=True)
if b.returncode: print('BUILD FAILED'); print(open(out+'/build.err').read()[-3000:]); sys.exit(1)
ex=[]
for l in b.stdout.splitlines():
    m=json.loads(l)
    if m.get('reason')=='compiler-artifact' and m.get('executable') and m['profile']['test']:
        ex.append((m['executable'],os.path.dirname(m['manifest_path']),m['target']['name']))
print(len(ex),'test programs built',flush=True)
def run(e):
    exe,cwd,name=e; t=time.time(); log=f'{out}/{os.path.basename(exe)}.log'
    r=subprocess.run([exe,'--test-threads','2'],cwd=cwd,env=dict(env,CARGO_MANIFEST_DIR=cwd),stdout=open(log,'w'),stderr=subprocess.STDOUT)
    return name,r.returncode,time.time()-t,log
t=time.time()
slow=('client_run','port_runs','hud_flight','mission')
ex.sort(key=lambda e:0 if os.path.basename(e[1])=='outpost-frontier' else 1)
with ThreadPoolExecutor(3) as p: res=list(p.map(run,ex))
bad=[r for r in res if r[1]]
print(f'{len(res)-len(bad)} passed, {len(bad)} failed, {time.time()-t:.0f} s'); 
for r in bad: print('FAIL',r)
print('slowest',[(r[0],round(r[2])) for r in sorted(res,key=lambda r:-r[2])[:5]])
print('DONE')
