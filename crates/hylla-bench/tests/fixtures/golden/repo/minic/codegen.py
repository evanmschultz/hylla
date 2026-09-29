"""Code generation: the syntax tree becomes stack-machine instructions."""

from dataclasses import dataclass

from .syntax import BinOp, Bool, Call, If, Let, Node, Num, Program, Var

OPCODES = {"+": "ADD", "-": "SUB", "*": "MUL", "/": "DIV",
           "<": "LT", ">": "GT", "<=": "LE", ">=": "GE", "==": "EQ"}


@dataclass(frozen=True)
class Instr:
    op: str
    arg: int | str | None = None


class Emitter:
    def __init__(self) -> None:
        self.code: list[Instr] = []
        self.labels = 0

    def emit(self, op: str, arg: int | str | None = None) -> int:
        self.code.append(Instr(op, arg))
        return len(self.code) - 1

    def fresh_label(self) -> str:
        self.labels += 1
        return f"L{self.labels}"

    def expr(self, node: Node) -> None:
        """Pushes the value of `node` onto the operand stack."""
        if isinstance(node, Num):
            self.emit("PUSH", node.value)
        elif isinstance(node, Bool):
            self.emit("PUSH", 1 if node.value else 0)
        elif isinstance(node, Var):
            self.emit("LOAD", node.name)
        elif isinstance(node, BinOp):
            self.expr(node.left)
            self.expr(node.right)
            self.emit(OPCODES[node.op])
        elif isinstance(node, If):
            otherwise, end = self.fresh_label(), self.fresh_label()
            self.expr(node.cond)
            self.emit("JUMP_IF_FALSE", otherwise)
            self.expr(node.then)
            self.emit("JUMP", end)
            self.emit("LABEL", otherwise)
            self.expr(node.otherwise)
            self.emit("LABEL", end)
        elif isinstance(node, Let):
            self.expr(node.value)
            self.emit("STORE", node.name)
            self.expr(node.body)
        elif isinstance(node, Call):
            for arg in node.args:
                self.expr(arg)
            self.emit("CALL", node.callee)


def generate(program: Program) -> dict[str, list[Instr]]:
    """One instruction list per function, plus `__main__` for the main expression."""
    out: dict[str, list[Instr]] = {}
    for func in program.functions:
        emitter = Emitter()
        for param in reversed(func.params):
            emitter.emit("STORE", param)
        emitter.expr(func.body)
        emitter.emit("RETURN")
        out[func.name] = emitter.code
    main = Emitter()
    main.expr(program.main)
    main.emit("HALT")
    out["__main__"] = main.code
    return out
