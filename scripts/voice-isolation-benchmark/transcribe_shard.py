"""Sequential transcription of one shard — no process pools, no fork issues.
Usage: transcribe_shard.py <shard_index> <num_shards> <conds>"""
import json, os, sys
import numpy as np
import soundfile as sf
import math
from scipy import signal

DATA='/tmp/krisp-bench/data'
PROC='/tmp/krisp-bench/processed'
SUB='/tmp/krisp-bench/sub-out'
CACHE='/tmp/krisp-bench/transcripts2'
os.makedirs(CACHE, exist_ok=True)

def resample16(audio, sr):
    if sr==16000: return audio.astype(np.float32)
    g=math.gcd(sr,16000)
    return signal.resample_poly(audio.astype(np.float32),16000//g,sr//g)

def audio_for(cond, scen, fname):
    if cond=='raw': p=f'{DATA}/{scen}/{fname}'
    elif cond=='sub': p=f'{SUB}/{scen}-{fname}'
    else: p=f'{PROC}/{scen}/{cond}/{fname}'
    if not os.path.exists(p): return None, None
    audio,sr=sf.read(p)
    if audio.ndim>1: audio=audio.mean(axis=1)
    return audio.astype(np.float32), sr

def words_from(tokens, timestamps):
    words=[]; cur=''; cur_start=None
    for tok,ts in zip(tokens,timestamps):
        if tok.startswith(' '):
            if cur.strip(): words.append({'w':cur.strip(),'t':cur_start})
            cur=tok; cur_start=ts
        else: cur+=tok
    if cur.strip(): words.append({'w':cur.strip(),'t':cur_start})
    return words

def main():
    shard=int(sys.argv[1]); nshards=int(sys.argv[2])
    conds=sys.argv[3].split(',')
    import onnx_asr
    m=onnx_asr.load_model('nemo-parakeet-tdt-0.6b-v2').with_timestamps()
    jobs=[]
    for scen in ['work','call_center','phone_calls']:
        rows=[json.loads(l) for l in open(f'{DATA}/{scen}/metadata.jsonl')]
        for r in rows:
            for cond in conds:
                jobs.append((cond,scen,r['file_name']))
    jobs=[j for i,j in enumerate(jobs) if i%nshards==shard]
    done=0; skip=0
    for cond,scen,fname in jobs:
        key=f'{cond}-{scen}-{fname}'.replace('.wav','.json')
        out=os.path.join(CACHE,key)
        if os.path.exists(out): skip+=1; continue
        audio,sr=audio_for(cond,scen,fname)
        if audio is None: continue
        try:
            res=m.recognize(audio,sample_rate=sr)
            words=words_from(res.tokens,res.timestamps)
            json.dump({'text':res.text,'words':words},open(out,'w'))
        except Exception as e:
            print('err',key,str(e)[:60],flush=True)
        done+=1
        if done%10==0: print(f'shard{shard}: {done} done {skip} cached',flush=True)
    print(f'shard{shard} COMPLETE done={done}',flush=True)

main()
