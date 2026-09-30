"""Static checking: every expression is int or bool, and operands must agree."""

from .errors import Diagnostic, TypeCheckError
from .symbols import SymbolTable
from .syntax import BinOp, Bool, Call, FuncDef, If, Let, Node, Num, Program, Var

ARITHMETIC = {"+", "-", "*", "/"}
COMPARISON = {"<", ">", "<=", ">=", "=="}


class Checker:
    def __init__(self) -> None:
        self.symbols = SymbolTable()
        self.diagnostics: list[Diagnostic] = []

    def error(self, node: Node, message: str) -> str:
        self.diagnostics.append(Diagnostic(message, node.line, node.column))
        return "error"

    def infer(self, node: Node) -> str:
        """The type of `node`: "int", "bool", or "error" after reporting a mismatch."""
        if isinstance(node, Num):
            return "int"
        if isinstance(node, Bool):
            return "bool"
        if isinstance(node, Var):
            found = self.symbols.current.lookup(node.name)
            return found if found is not None else self.error(node, f"undefined variable {node.name}")
        if isinstance(node, BinOp):
            left, right = self.infer(node.left), self.infer(node.right)
            if "error" in (left, right):
                return "error"
            if node.op in ARITHMETIC:
                if left != "int" or right != "int":
                    return self.error(node, f"{node.op} needs int operands, got {left} and {right}")
                return "int"
            if left != right:
                return self.error(node, f"cannot compare {left} with {right}")
            return "bool"
        if isinstance(node, If):
            if self.infer(node.cond) not in ("bool", "error"):
                self.error(node.cond, "condition must be bool")
            then, otherwise = self.infer(node.then), self.infer(node.otherwise)
            if "error" not in (then, otherwise) and then != otherwise:
                return self.error(node, f"branches disagree: {then} and {otherwise}")
            return then
        if isinstance(node, Let):
            bound = self.infer(node.value)
            self.symbols.enter()
            self.symbols.current.define(node.name, bound)
            body = self.infer(node.body)
            self.symbols.leave()
            return body
        if isinstance(node, Call):
            arity = self.symbols.arity(node.callee)
            if arity is None:
                return self.error(node, f"unknown function {node.callee}")
            if arity != len(node.args):
                return self.error(node, f"{node.callee} takes {arity} arguments")
            for arg in node.args:
                self.infer(arg)
            return "int"
        return self.error(node, "unsupported expression")

    def function(self, func: FuncDef) -> None:
        self.symbols.enter()
        for param in func.params:
            self.symbols.current.define(param, "int")
        if self.infer(func.body) not in ("int", "error"):
            self.error(func, f"function {func.name} must return int")
        self.symbols.leave()


def check(program: Program) -> None:
    """Raises TypeCheckError listing every type mismatch in `program`."""
    checker = Checker()
    for func in program.functions:
        if not checker.symbols.declare_function(func.name, len(func.params)):
            checker.error(func, f"function {func.name} defined twice")
    for func in program.functions:
        checker.function(func)
    checker.infer(program.main)
    if checker.diagnostics:
        raise TypeCheckError(checker.diagnostics)
