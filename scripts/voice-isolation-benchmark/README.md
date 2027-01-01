# Voice Isolation Benchmark harness

Reproduces docs/validation-report.md numbers end-to-end.

## Setup

```bash
pip install huggingface_hub onnx-asr jiwer soundfile scipy numpy
python3 -c "from huggingface_hub import snapshot_download; snapshot_download('Krisp-AI/VoiceIsolation-Benchmark-Dataset', repo_type='dataset', local_dir='/tmp/krisp-bench/data')"
python3 -c "from huggingface_hub import snapshot_download; snapshot_download('Krisp-AI/VoiceIsolation-Benchmark-Dataset-Processed', repo_type='dataset', local_dir='/tmp/krisp-bench/processed')"
```

Dataset license: cc-by-nc-4.0 — non-commercial validation use.

## Pipeline

1. `process.py` — resamples recordings to 16kHz, runs the shipping chain
   (bench binary, AUTO:15 zero-setup enrollment, postfilter 2.0/0.3) over
   all 265 files in parallel. Requires the compiled `submarine-bench`.
2. `transcribe_shard.py <i> <n> <conds>` — transcribes raw / Krisp-processed /
   submarine audio with parakeet-tdt-0.6b-v2 (onnx-asr), word timestamps.
   Run n shards in parallel; cache-aware, safe to restart.
3. `score.py raw,vi_2_5_default,sub` — corpus WER (jiwer, full-file
   transcription vs primary-only reference) + leaked words/minute in
   secondary-only segments.
4. `finalize.py` — emits the markdown tables for docs/validation-report.md.
5. `dnsmos_segments.py` — DNSMOS P.835 on primary segments (needs the
   DNSMOS models from microsoft/DNS-Challenge).

Hard-coded paths are `/tmp/krisp-bench/...` — edit the constants at the top
of each script to relocate.
