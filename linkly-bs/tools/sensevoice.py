#!/usr/bin/env python3
import argparse
import json
import os
import sys
import wave


def main():
    p = argparse.ArgumentParser()
    p.add_argument('--model', required=True)
    p.add_argument('--tokens', required=True)
    p.add_argument('--audio')
    p.add_argument('--check', action='store_true')
    a = p.parse_args()
    if not os.path.isfile(a.model) or not os.path.isfile(a.tokens):
        print('MODEL_MISSING', file=sys.stderr)
        return 2
    try:
        import sherpa_onnx
        import numpy as np
    except ImportError:
        print("ENGINE_MISSING", file=sys.stderr)
        return 20
    try:
        recognizer = sherpa_onnx.OfflineRecognizer.from_sense_voice(
            model=a.model, tokens=a.tokens, num_threads=2, use_itn=True,
            language="auto", provider="cpu", debug=False)
    except Exception as e:
        print("MODEL_LOAD_FAILED: " + str(e)[:300], file=sys.stderr)
        return 21
    if a.check:
        print(json.dumps({"status": "ready"}))
        return 0
    if not a.audio:
        p.error("--audio is required without --check")
    try:
        with wave.open(a.audio, 'rb') as f:
            if f.getnchannels() != 1 or f.getsampwidth() != 2 or f.getframerate() != 16000:
                raise ValueError('expected 16 kHz mono PCM16')
            samples = np.frombuffer(f.readframes(f.getnframes()), dtype='<i2').astype(np.float32) / 32768.0
        stream = recognizer.create_stream()
        stream.accept_waveform(16000, samples)
        recognizer.decode_stream(stream)
        print(json.dumps({'text': stream.result.text}, ensure_ascii=False))
        return 0
    except Exception as e:
        print('ASR_FAILED: ' + str(e)[:300], file=sys.stderr)
        return 1


if __name__ == '__main__':
    sys.exit(main())
