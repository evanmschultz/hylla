"""Reproducibility re-run of the selected variant with a never-used HOME/store/cache (no cached metadata or cached supply-chain verification)."""
import os, sys
sys.path.insert(0, "/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pfip")
import s4_matrix as m

iso_tag = sys.argv[3]
orig = m.isolated_env
def fresh_env():
    env = orig()
    old, new = m.ROOT + "/iso", m.ROOT + "/" + iso_tag
    for k, v in list(env.items()):
        if isinstance(v, str) and v.startswith(old + "/"):
            env[k] = new + v[len(old):]
            os.makedirs(env[k] if not v.endswith(".npmrc") else os.path.dirname(env[k]), exist_ok=True)
    open(env["npm_config_userconfig"], "a").close()
    print("ISO_ROOT", new, "store_entries_before", len(os.listdir(env["npm_config_store_dir"])), "cache_entries_before", len(os.listdir(env["npm_config_cache_dir"])))
    return env
m.isolated_env = fresh_env
m.show(m.run(sys.argv[1], sys.argv[2], "-repro-" + iso_tag))
