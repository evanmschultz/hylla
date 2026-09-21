"""Declaration constructs a Python module can carry."""

import asyncio
import threading

MAX_ITEMS = 16


class Shape:
    """A named shape."""

    def __init__(self, name: str) -> None:
        self.name = name

    def area(self) -> float:
        raise NotImplementedError


class Square(Shape):
    def __init__(self, name: str, side: float) -> None:
        super().__init__(name)
        self.side = side

    @property
    def area_value(self) -> float:
        return self.side * self.side

    def area(self) -> float:
        return self.area_value


def total(shapes: list[Shape]) -> float:
    lock = threading.Lock()
    sum_ = 0.0
    for shape in shapes:
        lock.acquire()
        sum_ += shape.area()
        lock.release()
    return sum_


def dump(path: str) -> str:
    with open(path) as handle:
        data = handle.read()
    handle.close()
    if not data:
        raise ValueError("empty")
    return data


async def run(shapes: list[Shape]) -> float:
    task = asyncio.create_task(asyncio.sleep(0))
    await task
    return total(shapes)


def classify(value: object) -> str:
    match value:
        case Square(name=name):
            return name
        case _:
            return "other"
