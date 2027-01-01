"""Assemble the final validation report section from results2.json +
dnsmos-results.json — prints markdown tables ready for docs/validation-report.md
"""
import json, os

r2=json.load(open('/tmp/krisp-bench/results2.json'))
dm=json.load(open('/tmp/krisp-bench/dnsmos-results.json')) if os.path.exists('/tmp/krisp-bench/dnsmos-results.json') else {}

print('## Results — Krisp Voice Isolation Benchmark head-to-head')
print()
print('Corpus WER (lower better) and background words leaked per minute during')
print('secondary-only segments (lower better). Same recordings, same ASR')
print('(Parakeet TDT 0.6B v2), same scoring for every column.')
print()
scens=['work','call_center','phone_calls']
conds=['raw','vi_2_5_default','sub']
labels={'raw':'no processing','vi_2_5_default':'Krisp VI 2.5 Default','sub':'Submarine (zero-setup, as shipped)'}
print('| scenario | metric | ' + ' | '.join(labels[c] for c in conds) + ' |')
print('|---|---|' + '---|'*len(conds))
for scen in scens:
    for metric,key,fmt in [('WER %','wer',lambda v:f'{v*100:.1f}'),('leaked words/min','leak_per_min',lambda v:f'{v:.2f}')]:
        cells=[]
        for c in conds:
            v=r2.get(c,{}).get(scen,{}).get(key)
            cells.append(fmt(v) if v is not None else '—')
        print(f'| {scen} | {metric} | ' + ' | '.join(cells) + ' |')
print()
# improvement summary
for scen in scens:
    raw=r2.get('raw',{}).get(scen,{}).get('wer')
    sub=r2.get('sub',{}).get(scen,{}).get('wer')
    kri=r2.get('vi_2_5_default',{}).get(scen,{}).get('wer')
    if raw and sub:
        print(f'- {scen}: raw {raw*100:.1f}% → submarine {sub*100:.1f}% ({100*(1-sub/raw):.0f}% reduction)' + (f' vs krisp {kri*100:.1f}%' if kri else ''))
if dm:
    print()
    print('DNSMOS P.835 on primary segments (higher better):')
    print()
    print('| scenario | cond | OVRL | SIG | BAK |')
    print('|---|---|---|---|---|')
    for k,v in sorted(dm.items()):
        cond,scen=k.split('|')
        print(f'| {scen} | {labels.get(cond,cond)} | {v["ovrl"]:.2f} | {v["sig"]:.2f} | {v["bak"]:.2f} |')
