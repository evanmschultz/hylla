"""A small keyed store with a file-backed log."""

import threading
from dataclasses import dataclass
from functools import lru_cache


class StoreError(Exception):
    """Raised when a key is missing or invalid."""


@dataclass
class Entry:
    key: str
    value: bytes


class Store:
    limit = 1024

    def __init__(self):
        self._entries = {}
        self._lock = threading.Lock()

    def get(self, key):
        if not key:
            raise StoreError("empty key")
        entry = self._entries.get(key)
        if entry is None:
            return None
        return entry.value

    def put(self, key, value):
        self._lock.acquire()
        try:
            self._entries[key] = Entry(key, value)
        finally:
            self._lock.release()

    @staticmethod
    def open_log(path):
        with open(path) as handle, open(path + ".bak") as backup:
            return handle.read() + backup.read()

    def describe(self, entry):
        match entry:
            case Entry(key=k, value=v):
                return f"{k}={len(v)}"
            case _:
                return "unknown"


@lru_cache(maxsize=32)
def checksum(data):
    total = 0
    for byte in data:
        total = (total + byte) % 65521
    return total


def start_worker(store):
    worker = threading.Thread(target=store.get, args=("warm",))
    worker.start()
    return worker
