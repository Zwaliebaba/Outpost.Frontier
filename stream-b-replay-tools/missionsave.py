import sys,re
base,out,mission,num=sys.argv[1:]
drop=re.compile(r'^(MissionState|TriggerSave|MObjective|MsnShipSave|MsnWingSave|MsnSolarSave|MsnVibeInfo|NNObjective|Mission\w*Save|BStoryMissionDone|StoryInfo)$',re.I)
sec='';o=[]
for l in open(base,'rb').read().decode('latin1').splitlines():
    m=re.match(r'\s*\[(.+)\]',l)
    if m:sec=m[1]
    if drop.match(sec): continue
    if sec.lower()=='player' and re.match(r'\s*(ship_archetype|equip|cargo)\s*=',l,re.I): continue
    o.append(l)
o+=['[StoryInfo]','ship_bought = false','Mission = '+mission,'MissionNum = '+num,'delta_worth = -1.000000','debug = 0','']
open(out,'wb').write('\r\n'.join(o).encode('latin1'))
