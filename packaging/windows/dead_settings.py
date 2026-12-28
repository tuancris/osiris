import re,sys
from pathlib import Path
root=Path(sys.argv[1]); keys={}; code=""
for p in root.rglob("*.rs"):
    s=p.read_text("utf8")
    if p.name.startswith("spec") and p.parent.name=="settings":
        for m in re.finditer(r'(Check|Select|Num|Text|Font|Path|List|Combo|Color|Slider|\w+)\s*\{\s*key:\s*"([^"]+)"',s): keys[m[2]]=m[1]
    else: code+=s
snake=lambda k: re.sub(r'([A-Z])',lambda m:'_'+m[1].lower(),k.rsplit('.',1)[-1])
dead=sorted(k for k in keys if '"%s"'%k not in code and k.split('.',1)[-1] and '"%s"'%k.rsplit('.',1)[-1] not in code and not re.search(r'\.\s*%s\b'%snake(k),code))
print(len(keys),"keys,",len(dead),"never read"); 
from itertools import groupby
for g,v in groupby(dead,key=lambda k:'.'.join(k.split('.')[:2])): print(g,':',' '.join(x[len(g)+1:] for x in v))
