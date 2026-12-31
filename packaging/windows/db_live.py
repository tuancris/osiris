"""db_live.py <test exe> [regex]: the ignored database tests against the scratch server, plus the new schema tests; six at a time, dump tests one after another.

Needs a scratch PostgreSQL on 127.0.0.1:55439 (user `qa`, trust) with the empty databases qa_table, qa_dump, qa_grid and qa_schema.
"""
import os,re,subprocess,sys,pathlib,time
from concurrent.futures import ThreadPoolExecutor
R=pathlib.Path(__file__).resolve().parents[2]; H=0x08000000
exe=str(pathlib.Path(sys.argv[1]).resolve())
ls=lambda *x:[l[:-6] for l in subprocess.run([exe,"--list","--format=terse",*x],capture_output=True,text=True,encoding="utf8",creationflags=H,cwd=R/"app").stdout.splitlines() if l.endswith(": test")]
f=sys.argv[2] if len(sys.argv)>2 else "^(?!.*form::)"
ign=[t for t in ls("--ignored") if "database::" in t]
new=[t for t in ls() if "database::tests::" in t and "::schema" in t]
todo=[t for t in dict.fromkeys(ign+new) if re.search(f,t)]
S=pathlib.Path.home()/".cache/osiris-qa/shots-db"
def one(t):
    n=t.split("::")[-1]
    e=dict(os.environ,OSIRIS_PG_PORT="55439",OSIRIS_SNAPSHOT_DIR=str(S/n),OSIRIS_QA_HOME=str(R/"target"/("live-"+n[:24])),RUST_MIN_STACK=str(64<<20))
    t0=time.time(); p=subprocess.run([sys.executable,str(R/"app/tools/hidden_tests.py"),exe,"--exact",t,"--include-ignored"],env=e,capture_output=True,text=True,encoding="utf8",creationflags=H)
    log=pathlib.Path(p.stdout.splitlines()[0]).read_text(encoding="utf8",errors="replace") if p.stdout else p.stderr
    i=log.find("panicked"); print(("ok   " if p.returncode==0 else "FAIL ")+t.replace("win::panels::database::",""),f"{time.time()-t0:.0f}s",flush=True)
    if p.returncode: print(log[max(i-80,0):i+1800] if i>=0 else log[-1200:],flush=True)
dump=[t for t in todo if "::dump::" in t]; rest=[t for t in todo if t not in dump]
with ThreadPoolExecutor(6) as x:
    x.submit(lambda:[one(t) for t in dump]); list(x.map(one,rest))
