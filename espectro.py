"""Visualizador en vivo: analiza el sonido que sale por los altavoces (no usa el micrófono).
El audio solo se procesa en memoria; no se guarda ni se envía.

Autor: Bryan Magos
"""
import threading
import time

import numpy as np
from PySide6.QtCore import QObject, Signal

BANDS, SIZE, FPS = 48, 2048, 25


class Spectrum(QObject):
    levels = Signal(object)  # BANDS valores de 0 a 1, de graves a agudos

    def __init__(self):
        super().__init__()
        self._on = threading.Event()
        self._thread = None

    def set_active(self, on):
        if on and not self._thread:
            self._thread = threading.Thread(target=self._run, daemon=True)
            self._thread.start()
        self._on.set() if on else self._on.clear()

    def _run(self):
        import pyaudiowpatch as pa
        while True:
            self._on.wait()
            try:
                audio = pa.PyAudio()  # se recrea para detectar si cambió la salida de sonido
                try:
                    self._listen(audio, pa)
                finally:
                    audio.terminate()
            except Exception:
                time.sleep(3)
            if not self._on.is_set():
                self.levels.emit(np.zeros(BANDS))

    def _listen(self, audio, pa):
        dev = audio.get_default_wasapi_loopback()
        rate, ch = int(dev["defaultSampleRate"]), dev["maxInputChannels"]
        stream = audio.open(format=pa.paFloat32, channels=ch, rate=rate, input=True,
                            input_device_index=dev["index"], frames_per_buffer=512)
        try:
            buf, smooth = np.zeros(SIZE, np.float32), np.zeros(BANDS)
            window = np.hanning(SIZE)
            edges = np.geomspace(45, 14000, BANDS + 1) * SIZE / rate
            lo = edges[:-1].astype(int)
            hi = np.maximum(lo + 1, edges[1:].astype(int))
            tilt = np.linspace(0, 16, BANDS)  # los agudos suenan más bajo: se compensan un poco
            last = time.monotonic()
            while self._on.is_set():
                n = stream.get_read_available()
                if n:
                    last = time.monotonic()
                    data = np.frombuffer(stream.read(n, exception_on_overflow=False), np.float32)
                    mono = data.reshape(-1, ch).mean(axis=1)[-SIZE:]
                    buf = np.concatenate((buf[len(mono):], mono))
                    mag = np.abs(np.fft.rfft(buf * window)) / (SIZE / 4)
                    db = 20 * np.log10(np.array([mag[a:b].max() for a, b in zip(lo, hi)]) + 1e-6) + tilt
                    target = np.clip((db + 58) / 52, 0, 1)
                else:
                    target = np.zeros(BANDS)
                    if time.monotonic() - last > 3:
                        return  # sin sonido: quizá se cambió a otros altavoces o auriculares
                smooth = np.maximum(target, smooth * 0.82)
                self.levels.emit(smooth.copy())
                time.sleep(1 / FPS)
        finally:
            stream.close()
