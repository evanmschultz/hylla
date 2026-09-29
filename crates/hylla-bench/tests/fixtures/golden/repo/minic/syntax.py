"""The abstract syntax tree the parser builds and every later pass walks."""

from dataclasses import dataclass, field


@dataclass
class Node:
    line: int
    column: int


@dataclass
class Num(Node):
    value: int


@dataclass
class Bool(Node):
    value: bool


@dataclass
class Var(Node):
    name: str


@dataclass
class BinOp(Node):
    op: str
    left: Node
    right: Node


@dataclass
class If(Node):
    cond: Node
    then: Node
    otherwise: Node


@dataclass
class Let(Node):
    """`let name = value in body`: binds `name` only inside `body`."""

    name: str
    value: Node
    body: Node


@dataclass
class Call(Node):
    callee: str
    args: list[Node] = field(default_factory=list)


@dataclass
class FuncDef(Node):
    name: str
    params: list[str]
    body: Node


@dataclass
class Program(Node):
    """A file: its function definitions, then one main expression."""

    functions: list[FuncDef]
    main: Node


def children(node: Node) -> list[Node]:
    """The direct sub-expressions of `node`, left to right."""
    if isinstance(node, BinOp):
        return [node.left, node.right]
    if isinstance(node, If):
        return [node.cond, node.then, node.otherwise]
    if isinstance(node, Let):
        return [node.value, node.body]
    if isinstance(node, Call):
        return list(node.args)
    if isinstance(node, FuncDef):
        return [node.body]
    if isinstance(node, Program):
        return [*node.functions, node.main]
    return []
