"""xfile py fixture: imports from a namespace package that has no __init__.py,
so the concrete providing directory is sys.path-dependent
(expected-AMBIGUOUS: python_namespace_package)."""
from nspkg import mod
