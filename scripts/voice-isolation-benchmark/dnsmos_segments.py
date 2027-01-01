"""DNSMOS P.835 on primary-speech segments only — matches the published
perceptual methodology: measures residual noise around the target voice,
not silence quality. Scores raw / krisp vi_2_5_default / submarine.
"""
import json, os, sys, glob
import numpy as np
import soundfile as sf
import math
from scipy import signal

sys.path.insert(0,'/tmp/dnsmos')
os.chdir('/tmp/dnsmos')
from dnsmos_local import ComputeScore, SAMPLING_RATE

DATA='/tmp/krisp-bench/data'
PROC='/tmp/krisp-bench/processed'
SUB='/tmp/krisp-bench/sub-out'

compute=ComputeScore('DNSMOS/sig_bak_ovr.onnx','DNSMOS/model_v8.onnx')

def load16(path):
    audio,sr=sf.read(path)
    if audio.ndim>1: audio=audio.mean(axis=1)
    if sr!=16000:
        g=math.gcd(sr,16000)
        audio=signal.resample_poly(audio.astype(np.float32),16000//g,sr//g)
    return audio.astype(np.float32)

def audio_for(cond,scen,fname):
    if cond=='raw': p=f'{DATA}/{scen}/{fname}'
    elif cond=='sub': p=f'{SUB}/{scen}-{fname}'
    else: p=f'{PROC}/{scen}/{cond}/{fname}'
    if not os.path.exists(p): return None
    return load16(p)

def score_file(cond,scen,fname,segments,outdir):
    audio=audio_for(cond,scen,fname)
    if audio is None: return None
    rows=[]
    for i,s in enumerate(segments):
        if s['label'] not in ('primary','mix'): continue
        a=int((s['start'] or 0)*16000); b=min(int((s['end'] or 0)*16000),len(audio))
        if b-a < 16000*2: continue  # skip tiny segments
        clip=audio[a:b]
        tmp=f'/tmp/dnsmos/seg-{os.getpid()}.wav'
        sf.write(tmp,clip,16000)
        try:
            r=compute(tmp,16000,False)
            rows.append({'ovrl':float(r['OVRL']),'sig':float(r['SIG']),'bak':float(r['BAK'])})
        except Exception:
            pass
    return rows

def one_job(j):
    cond,scen,fname,segs=j
    rows=score_file(cond,scen,fname,segs,None)
    return (cond,scen,rows)

def run(conds, limit=None):
    import concurrent.futures
    jobs=[]
    for scen in ['work','call_center','phone_calls']:
        for l in open(f'{DATA}/{scen}/metadata.jsonl'):
            r=json.loads(l)
            for cond in conds:
                jobs.append((cond,scen,r['file_name'],r['segments']))
    if limit: jobs=jobs[:limit]
    results={}
    with concurrent.futures.ProcessPoolExecutor(3) as ex:
        for cond,scen,rows in ex.map(one_job,jobs,chunksize=1):
            if not rows: continue
            d=results.setdefault((cond,scen),{'ovrl':[],'sig':[],'bak':[]})
            for r in rows:
                d['ovrl'].append(r['ovrl']); d['sig'].append(r['sig']); d['bak'].append(r['bak'])
    print(f"{'cond':20} {'scen':12} {'OVRL':>6} {'SIG':>6} {'BAK':>6} {'nseg':>5}")
    out={}
    for (cond,scen),d in sorted(results.items()):
        mo=np.mean(d['ovrl']); ms=np.mean(d['sig']); mb=np.mean(d['bak'])
        print(f"{cond:20} {scen:12} {mo:6.2f} {ms:6.2f} {mb:6.2f} {len(d['ovrl']):>5}")
        out[f'{cond}|{scen}']={'ovrl':mo,'sig':ms,'bak':mb,'n':len(d['ovrl'])}
    json.dump(out,open('/tmp/krisp-bench/dnsmos-results.json','w'),indent=1)

if __name__=='__main__':
    conds=sys.argv[1].split(',')
    limit=int(sys.argv[2]) if len(sys.argv)>2 else None
    run(conds,limit)
