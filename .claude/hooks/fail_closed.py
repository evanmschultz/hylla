"""Does nothing, on purpose.

The guard hooks are gone. A session started before they went still runs this file before each
tool call, and a missing file would refuse every call. Delete this file when no such session is
left.
"""
