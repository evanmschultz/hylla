"""xfile py fixture: try/except fallback import — the bound module depends on
runtime availability (expected-AMBIGUOUS: conditional_import)."""
try:
    from fast import speed
except ImportError:
    from slow import speed
