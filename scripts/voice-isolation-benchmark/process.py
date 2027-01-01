import json, os, subprocess, sys, concurrent.futures
import soundfile as sf
import numpy as np

REPO='/home/ubuntu/repos/submarine'
BENCH=f'{REPO}/target/release/submarine-bench'
DATA='/tmp/krisp-bench/data'
OUT='/tmp/krisp-bench/sub-out'
IN16='/tmp/krisp-bench/in16'

def resample16(audio, sr):
    if sr==16000: return audio
    # simple linear resample via numpy — adequate for model input quality comparison? NO — use proper polyphase
    import math
    g=math.gcd(sr,16000)
    up=16000//g; down=sr//g
    from scipy import signal
    return signal.resample_poly(audio, up, down)

def one(job):
    scen, fname = job
    src=f'{DATA}/{scen}/{fname}'
    dst16=f'{IN16}/{scen}-{fname}'
    out=f'{OUT}/{scen}-{fname}'
    if os.path.exists(out): return (scen,fname,'cached')
    audio,sr=sf.read(src)
    if audio.ndim>1: audio=audio.mean(axis=1)
    audio=resample16(audio.astype(np.float32),sr)
    sf.write(dst16,audio,16000)
    env=dict(os.environ)
    env['SUBMARINE_POST_DENOISE']='1'
    env['SUBMARINE_POST_ALPHA']='2.0'
    env['SUBMARINE_POST_FLOOR']='0.3'
    env['VOXLOCK_THREADS']='1'
    env['ORT_DYLIB_PATH']=f'{REPO}/target/release/libonnxruntime.so'
    env['LD_LIBRARY_PATH']=f'{REPO}/target/release'
    r=subprocess.run([BENCH,dst16,'AUTO:15',out],cwd=REPO,env=env,capture_output=True,text=True,timeout=1200)
    if r.returncode!=0:
        return (scen,fname,'FAIL: '+r.stderr[-200:])
    return (scen,fname,'ok')

jobs=[]
for scen in ['work','call_center','phone_calls']:
    rows=[json.loads(l) for l in open(f'{DATA}/{scen}/metadata.jsonl')]
    for r in rows: jobs.append((scen,r['file_name']))

print(f'{len(jobs)} files')
done=0; fails=[]
with concurrent.futures.ThreadPoolExecutor(8) as ex:
    for scen,fname,status in ex.map(one,jobs):
        done+=1
        if status!='ok' and status!='cached': fails.append((scen,fname,status))
        if done%20==0: print(f'{done}/{len(jobs)} done', flush=True)
print('COMPLETE fails:',len(fails))
for f in fails[:8]: print(f)
