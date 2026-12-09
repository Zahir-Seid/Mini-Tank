#!/usr/bin/env python3
"""Generate MiniTank Arena's original sound effects and music loop.

Pure synthesis (sine/square/noise + envelopes), mono 22050 Hz 16-bit WAV.
Deterministic: the same script always produces the same assets.

Usage: python3 scripts/generate_audio.py
"""

import math
import os
import random
import struct
import wave

RATE = 22050
OUT = os.path.join(os.path.dirname(__file__), "..", "client", "assets", "audio")


def envelope(i, n, attack=0.01, release=0.3):
    a = int(n * attack) or 1
    r = int(n * release) or 1
    if i < a:
        return i / a
    if i > n - r:
        return max(0.0, (n - i) / r)
    return 1.0


def tone(freq_from, freq_to, seconds, volume=0.5, shape="sine", decay=2.0):
    n = int(RATE * seconds)
    out = []
    phase = 0.0
    for i in range(n):
        t = i / n
        freq = freq_from + (freq_to - freq_from) * t
        phase += 2 * math.pi * freq / RATE
        if shape == "sine":
            sample = math.sin(phase)
        elif shape == "square":
            sample = 1.0 if math.sin(phase) >= 0 else -1.0
        else:  # saw
            sample = 2.0 * ((phase / (2 * math.pi)) % 1.0) - 1.0
        gain = (1.0 - t) ** decay
        out.append(volume * gain * envelope(i, n) * sample)
    return out


def noise(seconds, volume=0.5, decay=3.0, seed=7):
    rng = random.Random(seed)
    n = int(RATE * seconds)
    out = []
    smooth = 0.0
    for i in range(n):
        t = i / n
        # A little smoothing turns white noise into a low rumble.
        smooth = 0.7 * smooth + 0.3 * rng.uniform(-1.0, 1.0)
        out.append(volume * (1.0 - t) ** decay * envelope(i, n) * smooth)
    return out


def mix(*tracks):
    length = max(len(track) for track in tracks)
    out = [0.0] * length
    for track in tracks:
        for i, sample in enumerate(track):
            out[i] += sample
    return out


def write(name, samples):
    os.makedirs(OUT, exist_ok=True)
    path = os.path.join(OUT, name)
    with wave.open(path, "wb") as wav:
        wav.setnchannels(1)
        wav.setsampwidth(2)
        wav.setframerate(RATE)
        frames = bytearray()
        for sample in samples:
            value = int(max(-1.0, min(1.0, sample)) * 32767)
            frames += struct.pack("<h", value)
        wav.writeframes(bytes(frames))
    print(f"{path}: {len(samples) / RATE:.2f}s")


def music():
    """An 8 second, 4 bar loop: bass line + arpeggio + soft pad."""
    bpm = 120
    beat = 60.0 / bpm
    bars = 4
    total = int(RATE * beat * 4 * bars)
    out = [0.0] * total
    bass_notes = [55.0, 55.0, 65.4, 49.0]
    arp = [220.0, 261.6, 329.6, 261.6, 220.0, 293.7, 349.2, 293.7]
    for bar in range(bars):
        base = int(bar * 4 * beat * RATE)
        note = bass_notes[bar % len(bass_notes)]
        for step in range(16):
            start = base + int(step * beat / 4 * RATE)
            freq = arp[step % len(arp)] * (1.0 if bar % 2 == 0 else 1.5)
            length = int(beat / 4 * RATE)
            phase = 0.0
            for i in range(length):
                if start + i >= total:
                    break
                t = i / length
                phase += 2 * math.pi * freq / RATE
                out[start + i] += 0.06 * math.sin(phase) * (1.0 - t) ** 2
        # Bass.
        for i in range(int(4 * beat * RATE)):
            if base + i >= total:
                break
            t = i / (4 * beat * RATE)
            out[base + i] += 0.12 * math.sin(2 * math.pi * note * (i / RATE)) * (1.0 - t)
    # Fade the loop edges so the seam is inaudible.
    edge = int(0.1 * RATE)
    for i in range(edge):
        out[i] *= i / edge
        out[total - 1 - i] *= i / edge
    return out


def main():
    write("shot.wav", tone(620, 240, 0.09, volume=0.35, shape="square", decay=3.0))
    write("explosion.wav", mix(noise(0.45, volume=0.6), tone(90, 40, 0.45, volume=0.4, decay=4.0)))
    write("hit.wav", noise(0.06, volume=0.4, decay=5.0, seed=3))
    write("pickup.wav", mix(tone(660, 660, 0.12, volume=0.3), tone(990, 990, 0.12, volume=0.25)))
    write("flag.wav", mix(tone(520, 780, 0.18, volume=0.3), tone(780, 1040, 0.18, volume=0.2)))
    write("round.wav", mix(tone(440, 550, 0.35, volume=0.3), tone(660, 880, 0.35, volume=0.2)))
    write("match.wav", mix(tone(330, 660, 0.6, volume=0.3), tone(440, 880, 0.6, volume=0.2), noise(0.6, volume=0.15)))
    write("click.wav", tone(1000, 1000, 0.035, volume=0.2, decay=4.0))
    write("music.wav", music())


if __name__ == "__main__":
    main()
