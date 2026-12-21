# Writes the reach test's upstream probe frames (same generator as the reach run) to DIR as NAME.bin
import importlib.util, sys, os
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("payload", os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../../../experiments/operation-model/reach/payload.py"))
p = importlib.util.module_from_spec(spec); spec.loader.exec_module(p)
d = sys.argv[1]; os.makedirs(d, exist_ok=True)
for k in ("apc", "dcs", "osc"):
    for s in (64, 4096, 65536):
        open(f"{d}/{k}-{s}.bin", "wb").write(p.frame(k, p.body(s, f"up-{k}-{s}")))
open(f"{d}/uservar.bin", "wb").write(b"\x1b]1337;SetUserVar=reach=" + p.label_value("reach-k3-r1x") + b"\x1b\\")
open(f"{d}/title.bin", "wb").write(b"\x1b]2;: reach-title-1\x1b\\")
