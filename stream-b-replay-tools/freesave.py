# freesave.py base.fl newplayer.fl out.fl system pos cargo  (the workflow's FreeSave)
import sys,re
base,newp,out,system,pos,cargo=sys.argv[1:]
rd=lambda p:open(p,'rb').read().decode('latin1').splitlines()
ship=[];t=''
for l in rd(newp):
    m=re.match(r'\s*\[(.+)\]',l)
    if m:t=m[1]
    if t.lower()=='player' and re.match(r'\s*(ship_archetype|equip|cargo)\s*=',l,re.I): ship.append(l.strip())
ship.append('cargo = '+cargo)
drop=re.compile(r'^(MissionState|TriggerSave|MObjective|MsnShipSave|MsnWingSave|MsnSolarSave|MsnVibeInfo|NNObjective|Mission\w*Save|BStoryMissionDone|StoryInfo)$',re.I)
sec='';o=[]
for l in rd(base):
    m=re.match(r'\s*\[(.+)\]',l)
    if m:sec=m[1]
    if drop.match(sec): continue
    if sec.lower()!='player': o.append(l);continue
    if re.match(r'\s*(base|last_base|location|pos|rotate|ship_archetype|equip|cargo)\s*=',l,re.I): continue
    if re.match(r'\s*system\s*=',l,re.I): o+=['system = '+system,'pos = '+pos,'rotate = 0,0,0',*ship];continue
    o.append(l)
o+=['[StoryInfo]','ship_bought = false','Mission = No_Mission','MissionNum = 4','delta_worth = 100000000.000000','debug = 0','']
open(out,'wb').write('\r\n'.join(o).encode('latin1'))
