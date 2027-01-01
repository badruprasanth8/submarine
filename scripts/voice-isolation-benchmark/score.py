"""Score full-file transcripts against segment metadata.
- Corpus WER: reference = concatenated primary+mix segment text; hypothesis =
  words whose start time falls inside primary+mix spans (order preserved)
- Leak: words landing in secondary-only spans per minute of those spans
"""
import json, os, glob, sys
import jiwer

CACHE='/tmp/krisp-bench/transcripts2'
DATA='/tmp/krisp-bench/data'

transform=jiwer.Compose([
    jiwer.ToLowerCase(),
    jiwer.RemovePunctuation(),
    jiwer.RemoveMultipleSpaces(),
    jiwer.Strip(),
    jiwer.ReduceToListOfListOfWords(),
])

def load_meta():
    meta={}
    for scen in ['work','call_center','phone_calls']:
        for l in open(f'{DATA}/{scen}/metadata.jsonl'):
            r=json.loads(l)
            meta[(scen,r['file_name'])]={'segments':r['segments'],'full_transcript':r.get('full_transcript','')}
    return meta

def score_cond(cond, meta):
    files=sorted(glob.glob(f'{CACHE}/{cond}-*.json'))
    by_scen={}
    for f in files:
        base=os.path.basename(f)[len(cond)+1:-5]
        scen,fname=base.rsplit('-',1)
        fname=fname+'.wav'
        m=meta.get((scen,fname))
        if not m: continue
        segs=m['segments']
        full_ref=m['full_transcript'] or ' '.join(x.get('text') or '' for x in segs if x['label'] in ('primary','mix'))
        tr=json.load(open(f))
        words=tr['words']
        spans_primary=[(s['start'] or 0,s['end'] or 0) for s in segs if s['label'] in ('primary','mix')]
        spans_secondary=[(s['start'] or 0,s['end'] or 0) for s in segs if s['label']=='secondary']
        ref_text=' '.join(s.get('text') or '' for s in segs if s['label'] in ('primary','mix'))
        # full-file WER per the published method: the hypothesis is the
        # ENTIRE transcription (background words become insertion errors —
        # exactly what breaks voice agents), the reference is only what the
        # primary speaker said.
        leak_words=[w['w'] for w in words if any(a<=w['t']<b for a,b in spans_secondary)]
        leak_sec=sum(b-a for a,b in spans_secondary)
        d=by_scen.setdefault(scen,{'ref':[],'hyp':[],'leak_words':0,'leak_sec':0.0,'n':0})
        d['n']+=1
        d['ref'].append(full_ref)
        d['hyp'].append(tr['text'])
        d['leak_words']+=len(leak_words)
        d['leak_sec']+=leak_sec
    out={}
    for scen,d in by_scen.items():
        ref=' '.join(d['ref']); hyp=' '.join(d['hyp'])
        try:
            wer=jiwer.wer(ref,hyp,reference_transform=transform,hypothesis_transform=transform)
        except Exception:
            wer=None
        leak=d['leak_words']/(d['leak_sec']/60) if d['leak_sec']>0 else None
        out[scen]={'wer':wer,'leak_per_min':leak,'files':d['n']}
    return out

if __name__=='__main__':
    conds=sys.argv[1].split(',') if len(sys.argv)>1 else ['raw']
    meta=load_meta()
    results={}
    for c in conds:
        results[c]=score_cond(c,meta)
    print(f"{'cond':22} {'scen':12} {'WER%':>7} {'leak/min':>9} {'files':>5}")
    for c,sc in results.items():
        for scen,r in sorted(sc.items()):
            wer=f"{r['wer']*100:.2f}" if r['wer'] is not None else '-'
            leak=f"{r['leak_per_min']:.2f}" if r['leak_per_min'] is not None else '-'
            print(f"{c:22} {scen:12} {wer:>7} {leak:>9} {r['files']:>5}")
    json.dump(results,open('/tmp/krisp-bench/results2.json','w'),indent=1)
