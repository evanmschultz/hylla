"""Lexical scoping: which declaration a name refers to at each point."""


class Scope:
    """One level of bindings; lookups fall back to the enclosing level."""

    def __init__(self, parent: "Scope | None" = None) -> None:
        self.parent = parent
        self.bindings: dict[str, str] = {}

    def define(self, name: str, kind: str) -> None:
        """Binds `name` here. An inner binding shadows an outer one of the same name."""
        self.bindings[name] = kind

    def lookup(self, name: str) -> str | None:
        scope: Scope | None = self
        while scope is not None:
            if name in scope.bindings:
                return scope.bindings[name]
            scope = scope.parent
        return None

    def child(self) -> "Scope":
        """A new nested level whose parent is this one."""
        return Scope(self)


class SymbolTable:
    """Function signatures, global to the program, plus the current variable scope."""

    def __init__(self) -> None:
        self.functions: dict[str, int] = {}
        self.current = Scope()

    def declare_function(self, name: str, arity: int) -> bool:
        """Records a function; False when the name is already taken."""
        if name in self.functions:
            return False
        self.functions[name] = arity
        return True

    def arity(self, name: str) -> int | None:
        return self.functions.get(name)

    def enter(self) -> None:
        self.current = self.current.child()

    def leave(self) -> None:
        parent = self.current.parent
        if parent is None:
            raise RuntimeError("left the outermost scope")
        self.current = parent
