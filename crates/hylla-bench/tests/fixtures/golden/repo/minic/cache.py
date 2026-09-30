"""Memoized compilation: identical source is compiled once."""

import hashlib
from collections import OrderedDict

from .codegen import Instr


def source_key(source: str, level: int) -> str:
    """A digest of the source text and optimisation level: the cache lookup key."""
    return hashlib.sha256(f"{level}\0{source}".encode()).hexdigest()


class CompileCache:
    """Bounded map from source key to compiled output; the least recently used goes first."""

    def __init__(self, capacity: int) -> None:
        if capacity <= 0:
            raise ValueError("capacity must be positive")
        self.capacity = capacity
        self.entries: OrderedDict[str, dict[str, list[Instr]]] = OrderedDict()
        self.hits = 0
        self.misses = 0

    def get(self, key: str) -> dict[str, list[Instr]] | None:
        found = self.entries.get(key)
        if found is None:
            self.misses += 1
            return None
        self.entries.move_to_end(key)
        self.hits += 1
        return found

    def put(self, key: str, compiled: dict[str, list[Instr]]) -> None:
        self.entries[key] = compiled
        self.entries.move_to_end(key)
        while len(self.entries) > self.capacity:
            self.entries.popitem(last=False)

    def invalidate(self) -> None:
        """Forgets every entry, e.g. after the compiler itself changes."""
        self.entries.clear()
