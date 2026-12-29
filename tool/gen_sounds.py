#!/usr/bin/env python3
"""Генерация звуков Meshcall (рингтон/уведомления).

Пишет одинаковые WAV в assets/sounds/ (внутри приложения) и
android/app/src/main/res/raw/ (звук Android-уведомлений).

Чистый stdlib: wave, struct, math, random. Детерминировано (seed=42).

Звуки:
  ringtone — тёплая маримба/лимба-мелодия (Karplus–Strong), бесшовный луп;
  bell     — мягкий колокол «динь-дон» (аддитивные негармоничные обертоны);
  chime    — перелив ветряных колокольчиков (пентатоника);
  soft     — тихий короткий поп для сообщений.

Запуск: python3 tool/gen_sounds.py
"""
import math
import os
import random
import struct
import wave

SR = 44100
random.seed(42)

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ASSETS_DIR = os.path.join(ROOT, 'assets', 'sounds')
RAW_DIR = os.path.join(ROOT, 'android', 'app', 'src', 'main', 'res', 'raw')


def write_wav(path, samples, peak_target):
    """Нормализует до peak_target и пишет 16-bit PCM mono WAV."""
    peak = max((abs(s) for s in samples), default=1.0) or 1.0
    scale = peak_target / peak
    frames = b''.join(
        struct.pack('<h', int(max(-32767, min(32767, round(s * scale * 32767)))))
        for s in samples
    )
    with wave.open(path, 'wb') as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(SR)
        w.writeframes(frames)


def fade_edges(sig, fade_in_ms=8, fade_out_ms=120):
    """Мягкие края: без щелчков на старте и на стыке лупа."""
    n_in = min(int(SR * fade_in_ms / 1000), len(sig))
    for i in range(n_in):
        sig[i] *= i / n_in
    n_out = min(int(SR * fade_out_ms / 1000), len(sig))
    for i in range(n_out):
        sig[len(sig) - 1 - i] *= i / n_out


def add_room(sig, taps):
    """Простые ранние отражения (комбы с затуханием) — теплота/объём."""
    out = list(sig)
    for delay_s, gain in taps:
        d = int(SR * delay_s)
        for i in range(len(out) - 1, d - 1, -1):
            out[i] += sig[i - d] * gain
    return out


def pluck(freq, dur_s, damp=0.9965, attack_ms=4):
    """Щипковая струна (Karplus–Strong): тёплый маримба/лимба-тон."""
    n_period = max(2, int(SR / freq))
    buf = [random.uniform(-1.0, 1.0) for _ in range(n_period)]
    total = int(SR * dur_s)
    out = [0.0] * total
    idx = 0
    atk = max(1, int(SR * attack_ms / 1000))
    for i in range(total):
        cur = buf[idx]
        nxt = buf[(idx + 1) % n_period]
        buf[idx] = damp * 0.5 * (cur + nxt)
        out[i] = cur
        idx = (idx + 1) % n_period
    for i in range(atk):
        out[i] *= i / atk
    return out


def mix_notes(buffer, notes):
    """notes: [(freq, start_s, gain, dur_s), ...] — маримба-мелодия."""
    for freq, t0, gain, dur in notes:
        tone = pluck(freq, dur)
        start = int(SR * t0)
        for i, v in enumerate(tone):
            j = start + i
            if j < len(buffer):
                buffer[j] += v * gain


def gen_ringtone():
    """Тёплая мелодия: восходящее арпеджио C-E-G-A с мягким разрешением G-E.

    Длительность 2.25 c: последняя нота затухает до тишины, хвост — реверб,
    финальный фейд 120 мс → бесшовный луп (плеер зациклен).
    """
    total = int(SR * 2.25)
    buf = [0.0] * total
    melody = [
        (261.63, 0.00, 1.00, 0.55),   # C4
        (329.63, 0.20, 0.92, 0.50),   # E4
        (392.00, 0.40, 1.00, 0.60),   # G4
        (440.00, 0.72, 0.95, 0.80),   # A4 — пик фразы
        (392.00, 1.20, 0.62, 0.50),   # G4
        (329.63, 1.40, 0.55, 0.70),   # E4 — разрешение
    ]
    # Лёгкая «живая» динамика: микроджиттер тайминга и громкости.
    humanized = [
        (f, t0 + random.uniform(-0.008, 0.008), g * random.uniform(0.94, 1.0), d)
        for f, t0, g, d in melody
    ]
    mix_notes(buf, humanized)
    buf = add_room(buf, ((0.031, 0.20), (0.057, 0.13), (0.083, 0.09), (0.113, 0.06)))
    fade_edges(buf)
    return buf


def bell_strike(f0, dur_s):
    """Мягкий табучи-колокол: гармоника + негармоничные частичные с быстрым
    спадом верхних; лёгкая расстройка даёт живые биения."""
    partials = [
        (1.000, 1.00, 0.75),
        (1.005, 0.20, 0.60),   # биение с основной
        (2.000, 0.50, 0.45),
        (2.980, 0.28, 0.30),
        (4.200, 0.15, 0.20),
    ]
    total = int(SR * dur_s)
    out = [0.0] * total
    atk = max(1, int(SR * 0.003))
    for ratio, amp, tau in partials:
        w = 2 * math.pi * f0 * ratio / SR
        phase = random.uniform(0, 2 * math.pi)
        for i in range(total):
            env = math.exp(-i / (SR * tau))
            if i < atk:
                env *= i / atk
            out[i] += amp * env * math.sin(w * i + phase)
    return out


def gen_bell():
    """Мягкое «динь-дон»: G4 → E4 (нисходящая терция), тёплый спад."""
    total = int(SR * 1.75)
    buf = [0.0] * total
    for f0, t0 in ((392.00, 0.00), (329.63, 0.50)):
        strike = bell_strike(f0, 1.20)
        start = int(SR * t0)
        for i, v in enumerate(strike):
            j = start + i
            if j < len(buf):
                buf[j] += v
    buf = add_room(buf, ((0.037, 0.16), (0.061, 0.10), (0.089, 0.06)))
    fade_edges(buf)
    return buf


def chime_tone(freq, dur_s):
    """Нота ветряного колокольчика: основной тон + мягкая октава."""
    total = int(SR * dur_s)
    out = [0.0] * total
    atk = max(1, int(SR * 0.002))
    w1 = 2 * math.pi * freq / SR
    w2 = 2 * w1
    p1 = random.uniform(0, 2 * math.pi)
    p2 = random.uniform(0, 2 * math.pi)
    tau = 0.45
    for i in range(total):
        env = math.exp(-i / (SR * tau))
        if i < atk:
            env *= i / atk
        out[i] = env * (math.sin(w1 * i + p1) + 0.18 * math.sin(w2 * i + p2))
    return out


def gen_chime():
    """Перелив ветряных колокольчиков: пентатоника C-D-E-G-A-C, сбивчиво."""
    notes = [
        (523.25, 0.00, 0.90),
        (587.33, 0.10, 0.70),
        (659.25, 0.24, 0.80),
        (783.99, 0.38, 0.75),
        (880.00, 0.55, 0.65),
        (1046.50, 0.75, 0.60),
    ]
    total = int(SR * 1.80)
    buf = [0.0] * total
    for freq, t0, gain in notes:
        tone = chime_tone(freq, 1.00)
        start = int(SR * (t0 + random.uniform(-0.02, 0.02)))
        g = gain * random.uniform(0.92, 1.0)
        for i, v in enumerate(tone):
            j = start + i
            if j < len(buf):
                buf[j] += v * g
    buf = add_room(buf, ((0.043, 0.18), (0.071, 0.11), (0.097, 0.07)))
    fade_edges(buf)
    return buf


def gen_soft():
    """Тихий короткий поп: мягкий глиссандо-синус с быстрым спадом."""
    total = int(SR * 0.32)
    out = [0.0] * total
    atk = max(1, int(SR * 0.008))
    tau = 0.07
    f_start, f_end = 680.0, 520.0
    phase = 0.0
    for i in range(total):
        t = i / SR
        # экспоненциальный глиссандо частоты
        k = min(1.0, t / 0.16)
        freq = f_start * (f_end / f_start) ** k
        phase += 2 * math.pi * freq / SR
        env = math.exp(-i / (SR * tau))
        if i < atk:
            env *= i / atk
        out[i] = env * (math.sin(phase) + 0.12 * math.sin(2 * phase))
    buf = add_room(out, ((0.040, 0.12),))
    fade_edges(buf, fade_in_ms=8, fade_out_ms=60)
    return buf


def main():
    os.makedirs(ASSETS_DIR, exist_ok=True)
    os.makedirs(RAW_DIR, exist_ok=True)
    sounds = {
        'ringtone': (gen_ringtone(), 0.60),
        'bell': (gen_bell(), 0.55),
        'chime': (gen_chime(), 0.55),
        'soft': (gen_soft(), 0.40),
    }
    for name, (samples, target) in sounds.items():
        for d in (ASSETS_DIR, RAW_DIR):
            write_wav(os.path.join(d, f'{name}.wav'), samples, target)
        print(f'{name}.wav: {len(samples) / SR:.2f} c -> assets/sounds + res/raw')


if __name__ == '__main__':
    main()