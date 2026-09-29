"""The stack virtual machine that executes generated instructions."""

from .codegen import Instr

BINARY = {
    "ADD": lambda a, b: a + b,
    "SUB": lambda a, b: a - b,
    "MUL": lambda a, b: a * b,
    "DIV": lambda a, b: a // b,
    "LT": lambda a, b: int(a < b),
    "GT": lambda a, b: int(a > b),
    "LE": lambda a, b: int(a <= b),
    "GE": lambda a, b: int(a >= b),
    "EQ": lambda a, b: int(a == b),
}


class Frame:
    """One activation record: its instructions, program counter and locals."""

    def __init__(self, code: list[Instr]) -> None:
        self.code = code
        self.pc = 0
        self.locals: dict[str, int] = {}
        self.labels = {ins.arg: i for i, ins in enumerate(code) if ins.op == "LABEL"}


class Machine:
    def __init__(self, functions: dict[str, list[Instr]], max_depth: int) -> None:
        self.functions = functions
        self.max_depth = max_depth
        self.stack: list[int] = []

    def run(self) -> int:
        """Executes `__main__` and returns the value left on top of the stack."""
        frames = [Frame(self.functions["__main__"])]
        while frames:
            frame = frames[-1]
            ins = frame.code[frame.pc]
            frame.pc += 1
            if ins.op == "PUSH":
                self.stack.append(int(ins.arg))
            elif ins.op == "LOAD":
                self.stack.append(frame.locals[str(ins.arg)])
            elif ins.op == "STORE":
                frame.locals[str(ins.arg)] = self.stack.pop()
            elif ins.op in BINARY:
                b, a = self.stack.pop(), self.stack.pop()
                self.stack.append(BINARY[ins.op](a, b))
            elif ins.op == "JUMP":
                frame.pc = frame.labels[ins.arg]
            elif ins.op == "JUMP_IF_FALSE":
                if self.stack.pop() == 0:
                    frame.pc = frame.labels[ins.arg]
            elif ins.op == "CALL":
                if len(frames) >= self.max_depth:
                    raise RecursionError(f"call depth exceeded {self.max_depth}")
                frames.append(Frame(self.functions[str(ins.arg)]))
            elif ins.op == "RETURN":
                frames.pop()
            elif ins.op == "HALT":
                break
        return self.stack[-1]


def execute(functions: dict[str, list[Instr]], max_depth: int) -> int:
    """Runs a compiled program to completion and returns its result."""
    return Machine(functions, max_depth).run()
