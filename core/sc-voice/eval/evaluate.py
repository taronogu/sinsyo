"""Evaluation of sc-voice on synthetic Japanese speech (macOS `say`).

Per preset: median F0 of the decoded message (own estimator and Praat),
pitch spread, Whisper character error rate, clipping and level.
Corpus and error-rate metric follow poc/voice-eval/experiment.py.

プリセットごとに、復号後の F0 の中央値（自前の推定と Praat）、抑揚の幅、
Whisper の文字誤り率、クリップと音量を測る。

Needs: ffmpeg, whisper-cli, the Whisper model in poc/whisper, and
`pip install numpy praat-parselmouth` (plus `pyworld` for --poc).
Output: build/voice/eval/.

    python3 evaluate.py [--tag NAME] [--presets original male ...]
    python3 evaluate.py --poc     the PoC's changer (pyworld) + this codec
    python3 evaluate.py --long    the same clips inside messages of about 75 s
"""
import argparse
import json
import os
import re
import statistics
import subprocess

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..', '..'))
WORK = os.path.join(ROOT, 'build', 'voice', 'eval')
TOOL = os.path.join(ROOT, 'build', 'voice', 'target', 'release', 'examples', 'voice_tool')
WHISPER_MODEL = os.path.join(ROOT, 'poc', 'whisper', 'ggml-large-v3-turbo-q5_0.bin')

VOICES = ['Eddy', 'Flo', 'Grandma', 'Grandpa', 'Kyoko', 'Reed', 'Rocko', 'Sandy', 'Shelley']
SENTENCES = [
    '明日の午後三時に駅の東口で待ち合わせましょう。',
    '会議の資料は昨日の夜にもう送ってあります。',
    '今日は雨が強いので、外出は控えたほうがいいと思います。',
    '例の件ですが、来週の月曜日までに返事をください。',
    '電話は盗聴されている可能性があるので、このアプリだけで連絡してください。',
    '子供たちは無事に学校に着いたそうです。',
    '銀行の口座番号は後で直接会ったときに伝えます。',
    '了解しました。では、また夜に連絡します。',
]
# Same clips the PoC transcribed. PoC が文字起こしした文と同じ。
TEST = range(4, 8)
PRESETS = ['original', 'male', 'female', 'machine']
TARGET_HZ = {'male': 115.0, 'female': 220.0, 'machine': 110.0}
# The PoC's presets: (target median F0, formant scale, pitch-range scale).
# PoC のプリセット: (目標の F0 の中央値, フォルマント倍率, 抑揚の幅)。
POC_PRESETS = {'male': (115.0, 0.88, 0.7), 'female': (220.0, 1.15, 0.7), 'machine': (110.0, 0.95, 0.0)}
POC_BREATH = 0.05
RING_HZ = 50.0
RING_DEPTH = 0.7
# Long test: every sentence of a voice, this many times over, with a pause
# between clips; about 75 s per voice.
# 長い試験。1 つの声の全文をこの回数だけ、間を空けて並べる。1 人あたり約 75 秒。
LONG_REPEATS = 2
LONG_PAUSE = 0.3
# The encoder's look-ahead delays the decoded audio by this much.
# 符号器の先読みで、復号した音声はこれだけ遅れる。
CODEC_DELAY = 0.0065
# Window of the line-spectrum check, in seconds. 線スペクトルの検査の窓（秒）。
LINE_WINDOW = 0.5
LINE_GAP_HZ = 25.0
SPEECH_TOP_HZ = 1000.0

CORPUS_RATE = 16000
WHISPER_RATE = 16000
FULL_SCALE = 32768
# Praat pitch range, wide enough for every preset. Praat の探索範囲。
PRAAT_FLOOR_HZ = 60.0
PRAAT_CEILING_HZ = 500.0


def run(cmd):
    return subprocess.run(cmd, check=True, capture_output=True, text=True).stdout


def make_corpus():
    os.makedirs(f'{WORK}/corpus', exist_ok=True)
    for voice in VOICES:
        for index, text in enumerate(SENTENCES):
            path = clip_path('corpus', voice, index)
            if not os.path.exists(path):
                run(['say', '-v', voice, '-o', path, f'--data-format=LEI16@{CORPUS_RATE}', text])


def clip_path(folder, voice, index):
    return f'{WORK}/{folder}/{voice}_{index}.wav'


def write_wav(path, rate, pcm):
    import wave
    with wave.open(path, 'wb') as wav:
        wav.setnchannels(1)
        wav.setsampwidth(2)
        wav.setframerate(rate)
        wav.writeframes(pcm.astype('<i2').tobytes())


def make_long_corpus():
    """One long message per voice: all its clips in a row, LONG_REPEATS
    times. Returns where each test clip sits, in seconds.
    声ごとに長いメッセージを 1 つ作る。全クリップを LONG_REPEATS 回並べる。
    試験用の各クリップの位置（秒）を返す。"""
    import numpy
    os.makedirs(f'{WORK}/long', exist_ok=True)
    pause = numpy.zeros(int(LONG_PAUSE * CORPUS_RATE))
    places = {}
    for voice in VOICES:
        parts, at = [], 0
        for part in range(LONG_REPEATS * len(SENTENCES)):
            pcm = read_pcm(clip_path('corpus', voice, part % len(SENTENCES)))
            if part % len(SENTENCES) in TEST:
                places[(voice, part)] = (at / CORPUS_RATE, (at + len(pcm)) / CORPUS_RATE)
            parts += [pcm, pause]
            at += len(pcm) + len(pause)
        write_wav(clip_path('long', voice, 0), CORPUS_RATE, numpy.concatenate(parts))
    return places


def process_long(preset, tag, places):
    """Send each long message through a preset, then cut the test clips back
    out of the decoded audio.
    長いメッセージをプリセットに通し、復号した音声から試験用のクリップを切り出す。"""
    import wave
    folder = f'{tag}_{preset}'
    os.makedirs(f'{WORK}/{folder}', exist_ok=True)
    for voice in VOICES:
        whole = f'{WORK}/{folder}/{voice}_whole.wav'
        through_codec(preset, clip_path('long', voice, 0), whole)
        with wave.open(whole) as wav:
            rate = wav.getframerate()
        pcm = read_pcm(whole)
        for (owner, part), (start, end) in places.items():
            if owner == voice:
                cut = pcm[int((start + CODEC_DELAY) * rate):int((end + CODEC_DELAY + LONG_PAUSE / 2) * rate)]
                write_wav(clip_path(folder, voice, part), rate, cut)
    return folder


def through_codec(preset, source, out):
    """Record, pack and decode one clip. 1 クリップを録音・詰め・復号する。"""
    packed = out.replace('.wav', '.bin')
    run([TOOL, 'encode', preset, source, packed])
    run([TOOL, 'decode', packed, out])


def read_pcm(path):
    import numpy
    raw = run_bytes(['ffmpeg', '-loglevel', 'error', '-i', path, '-f', 's16le', '-'])
    return numpy.frombuffer(raw, dtype=numpy.int16).astype(numpy.float64)


def poc_change(path, preset, out):
    """The PoC's voice changer (poc/voice-eval/voice_changer.py), as the
    reference this crate has to match.
    PoC の声の加工。このクレートが合わせるべき基準。"""
    import numpy
    import pyworld
    target, formant, pitch_range = POC_PRESETS[preset]
    x = read_pcm(path) / FULL_SCALE
    f0, times = pyworld.harvest(x, CORPUS_RATE)
    envelope = pyworld.cheaptrick(x, f0, times, CORPUS_RATE)
    breath = pyworld.d4c(x, f0, times, CORPUS_RATE)

    voiced = f0 > 0
    if numpy.any(voiced):
        logs = numpy.log(f0[voiced])
        f0 = f0.copy()
        f0[voiced] = numpy.exp(numpy.log(target) + (logs - numpy.median(logs)) * pitch_range)

    bins = envelope.shape[1]
    source = numpy.clip(numpy.arange(bins) / formant, 0, bins - 1)
    low = numpy.floor(source).astype(int)
    high = numpy.minimum(low + 1, bins - 1)
    share = source - low
    envelope = numpy.ascontiguousarray(envelope[:, low] * (1 - share) + envelope[:, high] * share)

    if preset == 'machine':
        breath = numpy.ascontiguousarray(numpy.minimum(breath, POC_BREATH))
    y = pyworld.synthesize(f0, envelope, breath, CORPUS_RATE)[:len(x)]
    if preset == 'machine':
        seconds = numpy.arange(len(y)) / CORPUS_RATE
        y = y * ((1 - RING_DEPTH) + RING_DEPTH * numpy.sin(2 * numpy.pi * RING_HZ * seconds))

    pcm = (numpy.clip(y, -1, 1) * (FULL_SCALE - 1)).astype('<i2')
    run_bytes(['ffmpeg', '-y', '-loglevel', 'error', '-f', 's16le', '-ar', str(CORPUS_RATE), '-ac', '1',
               '-i', '-', out], pcm.tobytes())


def process(preset, tag, clips, source_folder, changer):
    """Send every clip through one preset. With changer 'poc' the PoC changes
    the voice and this crate only encodes it.
    全クリップを 1 つのプリセットに通す。changer が 'poc' なら、声は PoC が変え、
    このクレートは符号化だけをする。"""
    folder = f'{tag}_{preset}'
    os.makedirs(f'{WORK}/{folder}', exist_ok=True)
    for voice, index in clips:
        source = clip_path(source_folder, voice, index)
        out = clip_path(folder, voice, index)
        if changer == 'poc':
            poc_change(source, preset, out.replace('.wav', '_poc.wav'))
            through_codec('original', out.replace('.wav', '_poc.wav'), out)
        else:
            through_codec(preset, source, out)
    return folder


def norm_text(text):
    text = text.translate(str.maketrans('0123456789', '〇一二三四五六七八九'))
    return re.sub(r'[\s、。,.!?！？「」]', '', text)


def cer(reference, heard):
    """Character error rate: edit distance over the reference length.
    文字誤り率。編集距離を正解の長さで割る。"""
    reference, heard = norm_text(reference), norm_text(heard)
    row = list(range(len(heard) + 1))
    for i, ref_char in enumerate(reference, 1):
        diagonal, row[0] = row[0], i
        for j, heard_char in enumerate(heard, 1):
            diagonal, row[j] = row[j], min(row[j] + 1, row[j - 1] + 1, diagonal + (ref_char != heard_char))
    return row[len(heard)] / max(1, len(reference))


def transcribe(folder, clips):
    """Whisper on every clip of a folder; the model loads once.
    フォルダーの全クリップを Whisper にかける。モデルの読み込みは 1 回。"""
    wide = []
    for voice, index in clips:
        path = clip_path(folder, voice, index).replace('.wav', '_16k.wav')
        run(['ffmpeg', '-y', '-loglevel', 'error', '-i', clip_path(folder, voice, index),
             '-ar', str(WHISPER_RATE), path])
        wide.append(path)
    run(['whisper-cli', '-m', WHISPER_MODEL, '-l', 'ja', '-nt', '-t', '6', '-otxt'] + wide)
    return {path: open(path + '.txt', encoding='utf-8').read().strip() for path in wide}


def own_pitch(path):
    """Median F0 and spread from the crate's autocorrelation estimator.
    クレートの自己相関推定による F0 の中央値と幅。"""
    found = re.search(r'median ([\d.]+) Hz, spread ±([\d.]+)', run([TOOL, 'pitch', path]))
    if not found:
        return None, None
    return float(found.group(1)), float(found.group(2))


def praat_pitch(path):
    """Median F0 from Praat, an independent estimator. Praat による F0 の中央値。"""
    try:
        import parselmouth
    except ImportError:
        return None
    track = parselmouth.Sound(path).to_pitch(pitch_floor=PRAAT_FLOOR_HZ, pitch_ceiling=PRAAT_CEILING_HZ)
    voiced = [hz for hz in track.selected_array['frequency'] if hz > 0]
    if not voiced:
        return None
    return statistics.median(voiced)


def levels(path):
    """Peak and RMS relative to full scale, and the share of samples stuck
    at the rails (clipping).
    最大振幅に対するピークと RMS、および上限に張り付いたサンプルの割合。"""
    import numpy
    pcm = read_pcm(path)
    clipped = float(numpy.mean(numpy.abs(pcm) >= FULL_SCALE - 1))
    return float(numpy.max(numpy.abs(pcm)) / FULL_SCALE), float(numpy.sqrt(numpy.mean(pcm ** 2)) / FULL_SCALE), clipped


def line_ratio(path):
    """Monotone check for the machine voice: power on the lines a steady
    110 Hz voice with 50 Hz ring modulation must have (110 k and 110 k ± 50),
    against power between them. Median over the loud windows; a moving pitch
    gives about 1.
    機械音声が一本調子かの検査。110 Hz 一定の声に 50 Hz のリング変調をかけたときに
    出る線（110 k と 110 k ± 50）上のパワーと、線の間のパワーの比。大きい窓での
    中央値。高さが動く声ではおよそ 1 になる。"""
    import numpy
    import wave
    with wave.open(path) as wav:
        rate = wav.getframerate()
    pcm = read_pcm(path)
    window = int(LINE_WINDOW * rate)
    harmonics = numpy.arange(TARGET_HZ['machine'], SPEECH_TOP_HZ, TARGET_HZ['machine'])
    lines = numpy.concatenate([harmonics - RING_HZ, harmonics, harmonics + RING_HZ])
    frames = [pcm[start:start + window] for start in range(0, len(pcm) - window, window // 2)]
    loudest = max(numpy.sum(frame ** 2) for frame in frames)

    ratios = []
    for frame in frames:
        if numpy.sum(frame ** 2) < loudest / 4:
            continue
        power = numpy.abs(numpy.fft.rfft(frame * numpy.hanning(window))) ** 2
        at = lambda hz: power[numpy.round(hz * window / rate).astype(int)].sum()
        ratios.append(at(lines) / at(lines + LINE_GAP_HZ))
    return float(numpy.median(ratios))


def run_bytes(cmd, stdin=None):
    return subprocess.run(cmd, check=True, capture_output=True, input=stdin).stdout


def evaluate(preset, tag, clips, places, changer):
    if places:
        folder = process_long(preset, tag, places)
    else:
        folder = process(preset, tag, clips, 'corpus', changer)
    heard = transcribe(folder, clips)
    rows = []
    for voice, index in clips:
        path = clip_path(folder, voice, index)
        own, spread = own_pitch(path)
        peak, rms, clipped = levels(path)
        rows.append(dict(
            voice=voice, sentence=index, own_hz=own, spread=spread, praat_hz=praat_pitch(path),
            cer=cer(SENTENCES[index % len(SENTENCES)], heard[path.replace('.wav', '_16k.wav')]),
            peak=peak, rms=rms, clipped=clipped, lines=line_ratio(path),
        ))
    return rows


def middle(rows, key):
    values = [row[key] for row in rows if row[key] is not None]
    return statistics.median(values) if values else float('nan')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--tag', default='run')
    parser.add_argument('--presets', nargs='+', default=PRESETS)
    parser.add_argument('--poc', action='store_true')
    parser.add_argument('--long', action='store_true')
    args = parser.parse_args()

    make_corpus()
    clips = [(voice, index) for voice in VOICES for index in TEST]
    places = None
    if args.long:
        places = make_long_corpus()
        clips = list(places)

    changer = 'poc' if args.poc else 'crate'
    presets = [preset for preset in args.presets if changer == 'crate' or preset in POC_PRESETS]
    tag = f'{args.tag}{"_poc" if args.poc else ""}{"_long" if args.long else ""}'

    results = {}
    for preset in presets:
        rows = evaluate(preset, tag, clips, places, changer)
        results[preset] = rows
        own = [row['own_hz'] for row in rows if row['own_hz'] is not None]
        print(f'{preset:9s} target {TARGET_HZ.get(preset, float("nan")):5.0f}  '
              f'own median {middle(rows, "own_hz"):6.1f} (clips {min(own):.0f}-{max(own):.0f})  '
              f'praat {middle(rows, "praat_hz"):6.1f}  spread ±{middle(rows, "spread"):.2f} st  '
              f'lines {middle(rows, "lines"):6.1f}  '
              f'CER {100 * statistics.mean(row["cer"] for row in rows):4.1f}%  '
              f'peak {max(row["peak"] for row in rows):.2f}  rms {middle(rows, "rms"):.3f}  '
              f'clipped {100 * max(row["clipped"] for row in rows):.3f}%', flush=True)

    with open(f'{WORK}/results_{tag}.json', 'w', encoding='utf-8') as out:
        json.dump(results, out, ensure_ascii=False, indent=1)


if __name__ == '__main__':
    main()
